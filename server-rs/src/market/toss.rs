use chrono::{DateTime, TimeZone, Utc};
use dashmap::DashMap;
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex as AsyncMutex;

use super::aggregate::{resample_intraday, resample_weekly};
use super::models::{Candle, Instrument, Interval, Market, Quote};
use crate::errors::{ApiError, ApiResult};
use crate::integrations::broker::BrokerClient;
use crate::state::AppState;

const PAGE_SIZE: usize = 200;
const MAX_PAGES: usize = 10;
const HISTORY_MAX_PAGES: usize = 40;
const HISTORY_TTL: f64 = 300.0;
const STOCK_LIST_TTL: f64 = 12.0 * 3600.0;
const SEARCH_LIMIT: usize = 30;
const STOCK_DETAIL_BATCH: usize = 200;
const STOCK_DETAIL_SYNC_LIMIT: usize = 400;
const STOCK_DETAIL_PACE_MS: u64 = 250;
const MAX_CANDLE_CACHE: usize = 512;
const MAX_QUOTE_CACHE: usize = 4096;
const OHLC_CACHE_TTL: f64 = 300.0;
const OHLC_NEG_TTL: f64 = 60.0;
const QUOTE_CACHE_TTL: f64 = 3.0;
const PRICE_BATCH_SIZE: usize = 20;
const TOSS_QUOTE_BUILD_CONCURRENCY: usize = 6;

fn is_fatal_quote_batch_err(e: &ApiError) -> bool {
    matches!(e.status.as_u16(), 401 | 403 | 409 | 429)
        || matches!(
            e.code.as_str(),
            "toss_credentials_required" | "kiwoom_credentials_required" | "toss_rate_limited"
        )
}

#[derive(Clone, Copy)]
struct DailyOhlc {
    prev_close: Option<f64>,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn parse_ts(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

fn to_candle(raw: &Value, base: &str) -> Option<Candle> {
    let ts_str = raw.get("timestamp")?.as_str()?;
    let dt = DateTime::parse_from_rfc3339(ts_str).ok()?;
    let t = if base == "1d" {
        let d = dt.date_naive();
        Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
            .timestamp()
    } else {
        dt.timestamp()
    };
    let f = |k: &str| -> Option<f64> {
        let v = raw.get(k)?;
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
            .filter(|n| n.is_finite())
    };
    let bar = Candle {
        time: t,
        open: f("openPrice")?,
        high: f("highPrice")?,
        low: f("lowPrice")?,
        close: f("closePrice")?,
        volume: if raw["volume"].is_null() { 0.0 } else { f("volume")? },
    };
    bar.valid().then_some(bar)
}

fn price_mismatch() -> ApiError {
    ApiError::bad_gateway("invalid_broker_quote", "증권사 시세의 종목, 시장, 통화 또는 기준 시각이 일치하지 않습니다.")
}

fn read_candle_page(page: &Value, market: Market, symbol: &str, base: &str) -> ApiResult<Vec<Candle>> {
    let invalid = || ApiError::bad_gateway("invalid_broker_candles", "종목과 차트 가격 정보를 확인할 수 없습니다.");
    if !market.accepts_record(page, symbol) {
        return Err(invalid());
    }
    let rows = page["candles"].as_array().ok_or_else(invalid)?;
    rows.iter().map(|r| {
        if !market.accepts_record(r, symbol) {
            return Err(invalid());
        }
        to_candle(r, base).ok_or_else(invalid)
    }).collect()
}

fn trim_cache<K: Eq + std::hash::Hash + Clone, V>(map: &DashMap<K, (f64, V)>, limit: usize, now: f64) {
    if map.len() < limit {
        return;
    }
    map.retain(|_, v| v.0 > now);
    if map.len() >= limit {
        let oldest = map.iter().min_by(|a, b| a.value().0.total_cmp(&b.value().0)).map(|e| e.key().clone());
        if let Some(key) = oldest {
            map.remove(&key);
        }
    }
}

// Both exchanges accept some of the same six-character symbols.
type InstrumentKey = (String, Market, String);
type ChartKey = (InstrumentKey, String, usize);

pub struct TossMarketProvider {
    candle_cache: DashMap<ChartKey, (f64, Vec<Candle>)>,
    ohlc_cache: DashMap<(InstrumentKey, chrono::NaiveDate), (f64, Option<DailyOhlc>)>,
    quote_cache: DashMap<InstrumentKey, (f64, Quote)>,
    name_cache: DashMap<(Market, String), String>,
    stocks: DashMap<(String, Market), (f64, Vec<Instrument>)>,
    stock_locks: DashMap<(String, Market), Arc<AsyncMutex<()>>>,
}

impl Default for TossMarketProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TossMarketProvider {
    pub fn new() -> Self {
        Self {
            candle_cache: DashMap::new(),
            ohlc_cache: DashMap::new(),
            quote_cache: DashMap::new(),
            name_cache: DashMap::new(),
            stocks: DashMap::new(),
            stock_locks: DashMap::new(),
        }
    }

    pub fn cached_name(&self, market: Market, symbol: &str) -> Option<String> {
        let up = symbol.trim().to_uppercase();
        if up.is_empty() {
            return None;
        }
        if let Some(hit) = self.name_cache.get(&(market, up.clone())) {
            return Some(hit.value().clone());
        }
        crate::quant::screener::lookup_known_name(market, &up)
    }

    fn remember_name(&self, market: Market, symbol: &str, name: &str) {
        let sym = symbol.trim().to_uppercase();
        let nm = name.trim();
        if !sym.is_empty() && !nm.is_empty() && !nm.eq_ignore_ascii_case(&sym) {
            self.name_cache.insert((market, sym), nm.to_string());
        }
    }

    fn watchlist_names(state: &AppState, user_id: &str, market: Market) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let Some(rec) = state.store.get("watchlists", user_id) else {
            return out;
        };
        let Some(items) = rec.get("items").and_then(|v| v.as_array()) else {
            return out;
        };
        let m = market.as_str();
        for it in items {
            if it.get("market").and_then(|v| v.as_str()) != Some(m) {
                continue;
            }
            let sym = it
                .get("symbol")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_uppercase();
            let nm = it
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if !sym.is_empty() && !nm.is_empty() && !nm.eq_ignore_ascii_case(&sym) {
                out.insert(sym, nm.to_string());
            }
        }
        out
    }

    pub async fn resolve_symbol_names(
        &self,
        state: &AppState,
        user_id: &str,
        market: Market,
        symbols: &[String],
    ) -> HashMap<String, String> {
        let mut out = HashMap::new();
        if symbols.is_empty() {
            return out;
        }
        let wl = Self::watchlist_names(state, user_id, market);
        let mut missing: Vec<String> = Vec::new();
        for raw in symbols {
            let sym = raw.trim().to_uppercase();
            if sym.is_empty() || out.contains_key(&sym) {
                continue;
            }
            if let Some(nm) = wl.get(&sym) {
                // Watchlist labels are user input. Never publish them to the shared name cache.
                out.insert(sym, nm.clone());
            } else if let Some(hit) = self.name_cache.get(&(market, sym.clone())) {
                out.insert(sym, hit.value().clone());
            } else if let Some(nm) = crate::quant::screener::lookup_known_name(market, &sym) {
                out.insert(sym, nm);
            } else if !missing.contains(&sym) {
                missing.push(sym);
            }
        }

        if !missing.is_empty() {
            // Check already-loaded broker stock master lists in memory (zero network cost)
            for entry in self.stocks.iter() {
                if entry.key().1 != market {
                    continue;
                }
                for inst in &entry.value().1 {
                    let sym = inst.symbol.trim().to_uppercase();
                    if missing.contains(&sym) {
                        let nm = if !inst.name.trim().is_empty() && !inst.name.eq_ignore_ascii_case(&sym) {
                            inst.name.trim()
                        } else {
                            inst.english_name.trim()
                        };
                        if !nm.is_empty() && !nm.eq_ignore_ascii_case(&sym) {
                            self.remember_name(market, &sym, nm);
                            out.insert(sym, nm.to_string());
                        }
                    }
                }
            }
            missing.retain(|s| !out.contains_key(s));
        }

        // Batch-query Toss /api/v1/stocks?symbols=... (returns Korean names for both KR & US in 1 call)
        if !missing.is_empty() {
            if let Ok(client) = state.get_broker_client(user_id) {
                if !client.is_kiwoom() {
                    for chunk in missing.chunks(50) {
                        let mut params = HashMap::new();
                        params.insert("symbols".to_string(), chunk.join(","));
                        if let Ok(Some(Value::Array(rows))) = client
                            .request("GET", "/api/v1/stocks", Some(&params), None, None)
                            .await
                        {
                            for r in rows {
                                let sym = r
                                    .get("symbol")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim()
                                    .to_uppercase();
                                if !chunk.contains(&sym) { continue; }
                                let nm = r
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&sym))
                                    .or_else(|| {
                                        r.get("englishName")
                                            .and_then(|v| v.as_str())
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&sym))
                                    });
                                if let Some(name) = nm {
                                    self.remember_name(market, &sym, name);
                                    out.insert(sym, name.to_string());
                                }
                            }
                        }
                    }
                    missing.retain(|s| !out.contains_key(s));
                }
            }
        }

        // Public fallback (Naver for KR / Yahoo for US) for live production only (skipped in mock/override tests)
        if !missing.is_empty() && state.toss_override.is_none() && state.kiwoom_override.is_none() {
            let pub_names =
                crate::quant::screener_data::fetch_public_stock_names(market.as_str(), &missing)
                    .await;
            for (sym, nm) in pub_names {
                self.remember_name(market, &sym, &nm);
                out.insert(sym, nm);
            }
        }
        out
    }

    fn check(market: Market, symbol: &str) -> ApiResult<()> {
        if !market.validate_symbol(symbol) {
            return Err(ApiError::bad_request(
                "symbol_market_mismatch",
                format!("{symbol} is not a {} symbol", market.as_str()),
            ));
        }
        Ok(())
    }

    async fn fetch_base(
        &self,
        state: &AppState,
        user_id: &str,
        market: Market,
        symbol: &str,
        base: &str,
        needed: usize,
    ) -> ApiResult<Vec<Candle>> {
        let client = state.get_broker_client(user_id)?;
        let scoped_uid = format!("{user_id}:{}", client.kind().as_str());
        let key = (
            (scoped_uid, market, symbol.to_string()),
            base.to_string(),
            needed,
        );
        let now = now_secs();
        if let Some(hit) = self.candle_cache.get(&key) {
            if hit.0 > now {
                return Ok(hit.1.clone());
            }
        }

        let mut by_time: BTreeMap<i64, Candle> = BTreeMap::new();
        let mut before: Option<String> = None;
        let mut cursors = HashSet::new();

        for _ in 0..MAX_PAGES {
            let remaining = needed.saturating_sub(by_time.len()).max(1);
            let mut params = HashMap::new();
            params.insert("symbol".to_string(), symbol.to_string());
            params.insert("interval".to_string(), base.to_string());
            params.insert("count".to_string(), PAGE_SIZE.min(remaining).to_string());
            if let Some(ref b) = before {
                params.insert("before".to_string(), b.clone());
            }
            let result = client
                .market_data(market, "/api/v1/candles", params)
                .await?
                .unwrap_or(Value::Null);
            for candle in read_candle_page(&result, market, symbol, base)? {
                by_time.entry(candle.time).or_insert(candle);
            }
            before = result
                .get("nextBefore")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if !before.as_ref().is_some_and(|c| !c.is_empty() && cursors.insert(c.clone())) || by_time.len() >= needed {
                break;
            }
        }

        let candles: Vec<Candle> = by_time.into_values().collect();
        let ttl = if base == "1m" { 10.0 } else { 60.0 };
        trim_cache(&self.candle_cache, MAX_CANDLE_CACHE, now);
        self.candle_cache.insert(key, (now + ttl, candles.clone()));
        Ok(candles)
    }

    pub async fn get_candles(
        &self,
        state: &AppState,
        user_id: &str,
        market: Market,
        symbol: &str,
        interval: Interval,
        limit: usize,
    ) -> ApiResult<Vec<Candle>> {
        Self::check(market, symbol)?;
        let out = match interval {
            Interval::M1 | Interval::D1 => {
                self.fetch_base(state, user_id, market, symbol, interval.as_str(), limit)
                    .await?
            }
            Interval::W1 => {
                let needed = ((limit + 1) * 5).min(PAGE_SIZE * MAX_PAGES);
                let daily = self.fetch_base(state, user_id, market, symbol, "1d", needed).await?;
                resample_weekly(&daily)
            }
            _ => {
                let factor = (interval.seconds() / 60) as usize;
                let needed = ((limit + 1) * factor).min(PAGE_SIZE * MAX_PAGES);
                let minutes = self.fetch_base(state, user_id, market, symbol, "1m", needed).await?;
                resample_intraday(&minutes, interval.seconds())
            }
        };
        let skip = out.len().saturating_sub(limit);
        Ok(out[skip..].to_vec())
    }

    pub async fn get_history(
        &self,
        state: &AppState,
        user_id: &str,
        market: Market,
        symbol: &str,
        interval: Interval,
        start_ts: i64,
    ) -> ApiResult<Vec<Candle>> {
        Self::check(market, symbol)?;
        if interval != Interval::D1 {
            return Err(ApiError::bad_request(
                "unsupported_interval",
                "백테스트는 현재 일봉만 지원합니다",
            ));
        }
        let client = state.get_broker_client(user_id)?;
        let day_key = (start_ts.max(0) / 86400) as usize;
        let key = (
            (format!("{user_id}:{}", client.kind().as_str()), market, symbol.to_string()),
            "1d-history".to_string(),
            day_key,
        );
        let now = now_secs();
        if let Some(hit) = self.candle_cache.get(&key) {
            if hit.0 > now {
                return Ok(hit.1.clone());
            }
        }

        let mut by_time: BTreeMap<i64, Candle> = BTreeMap::new();
        let mut before: Option<String> = None;
        let mut cursors = HashSet::new();

        for _ in 0..HISTORY_MAX_PAGES {
            let mut params = HashMap::new();
            params.insert("symbol".to_string(), symbol.to_string());
            params.insert("interval".to_string(), "1d".to_string());
            params.insert("count".to_string(), PAGE_SIZE.to_string());
            if let Some(ref b) = before {
                params.insert("before".to_string(), b.clone());
            }
            let result = client
                .market_data(market, "/api/v1/candles", params)
                .await?
                .unwrap_or(Value::Null);
            let mut page_min: Option<i64> = None;
            for candle in read_candle_page(&result, market, symbol, "1d")? {
                page_min = Some(page_min.map_or(candle.time, |m| m.min(candle.time)));
                by_time.entry(candle.time).or_insert(candle);
            }
            before = result
                .get("nextBefore")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if !before.as_ref().is_some_and(|c| !c.is_empty() && cursors.insert(c.clone())) || page_min.is_none_or(|t| t <= start_ts) {
                break;
            }
        }

        let candles: Vec<Candle> = by_time.into_values().collect();
        trim_cache(&self.candle_cache, MAX_CANDLE_CACHE, now);
        self.candle_cache
            .insert(key, (now + HISTORY_TTL, candles.clone()));
        Ok(candles)
    }

    async fn build_quote(
        &self,
        state: &AppState,
        user_id: &str,
        broker_kind: &str,
        market: Market,
        symbol: &str,
        p: &Value,
    ) -> ApiResult<Quote> {
        if p["symbol"].is_null() || !market.accepts_record(p, symbol) {
            return Err(price_mismatch());
        }
        let when = match &p["timestamp"] {
            Value::Null => Utc::now(),
            Value::String(s) => parse_ts(s).ok_or_else(price_mismatch)?,
            _ => return Err(price_mismatch()),
        };
        if when.timestamp() <= 0 || when > Utc::now() + chrono::Duration::minutes(1) {
            return Err(price_mismatch());
        }
        let price = p
            .get("lastPrice")
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or_else(|| ApiError::not_found("stock_not_found", symbol))?;
        let pos_f = |k: &str| -> Option<f64> {
            p.get(k)
                .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .filter(|x| x.is_finite() && *x > 0.0)
        };
        let mut prev_opt = pos_f("prevClose");
        let mut open = pos_f("openPrice");
        let mut high = pos_f("highPrice");
        let mut low = pos_f("lowPrice");

        let instrument = (format!("{user_id}:{broker_kind}"), market, symbol.to_string());
        let cache_key = (instrument.clone(), market.local_date(when));
        let now = now_secs();
        if let Some(hit) = self.quote_cache.get(&instrument) {
            if hit.0 > now && hit.1.time > when.timestamp() {
                return Ok(hit.1.clone());
            }
        }
        trim_cache(&self.ohlc_cache, MAX_QUOTE_CACHE, now);
        let all_from_price =
            prev_opt.is_some() && open.is_some() && high.is_some() && low.is_some();

        if !all_from_price {
            let cached = self
                .ohlc_cache
                .get(&cache_key)
                .and_then(|e| if e.0 > now { Some(e.1) } else { None });
            if let Some(hit_opt) = cached {
                if let Some(ohlc) = hit_opt {
                    if prev_opt.is_none() {
                        prev_opt = ohlc.prev_close;
                    }
                    if open.is_none() {
                        open = ohlc.open;
                    }
                    if high.is_none() {
                        high = ohlc.high;
                    }
                    if low.is_none() {
                        low = ohlc.low;
                    }
                }
            } else {
                // Only hit 1d candle endpoint once per 5 minutes (60s negative cache on failure)
                // so frequent watchlist quote polling never triggers broker 429 storms.
                match self.fetch_base(state, user_id, market, symbol, "1d", 2).await {
                    Ok(daily) => {
                        let d_prev = if daily.len() >= 2 {
                            Some(daily[daily.len() - 2].close).filter(|x| *x > 0.0)
                        } else {
                            None
                        };
                        let last_bar = daily.last();
                        let d_open = last_bar.map(|b| b.open).filter(|x| *x > 0.0);
                        let d_high = last_bar.map(|b| b.high).filter(|x| *x > 0.0);
                        let d_low = last_bar.map(|b| b.low).filter(|x| *x > 0.0);
                        if prev_opt.is_none() {
                            prev_opt = d_prev;
                        }
                        if open.is_none() {
                            open = d_open;
                        }
                        if high.is_none() {
                            high = d_high;
                        }
                        if low.is_none() {
                            low = d_low;
                        }
                        self.ohlc_cache.insert(
                            cache_key.clone(),
                            (
                                now + OHLC_CACHE_TTL,
                                Some(DailyOhlc {
                                    prev_close: prev_opt,
                                    open,
                                    high: high.map(|h| h.max(price)),
                                    low: low.map(|l| l.min(price)),
                                }),
                            ),
                        );
                    }
                    Err(_) => {
                        self.ohlc_cache
                            .insert(cache_key.clone(), (now + OHLC_NEG_TTL, None));
                    }
                }
            }
        }

        let prev = prev_opt.unwrap_or(price);
        // Keep intraday high/low consistent with the latest real-time price & refresh cache in-memory
        let eff_open = open.unwrap_or(price);
        let high = high.map(|h| h.max(price).max(eff_open));
        let low = low.map(|l| l.min(price).min(eff_open));
        if open.is_some() || high.is_some() || low.is_some() {
            if let Some(mut entry) = self.ohlc_cache.get_mut(&cache_key) {
                if let Some(ref mut ohlc) = entry.1 {
                    if let Some(h) = high {
                        ohlc.high = Some(ohlc.high.map_or(h, |old| old.max(h)));
                    }
                    if let Some(l) = low {
                        ohlc.low = Some(ohlc.low.map_or(l, |old| old.min(l)));
                    }
                }
            } else if all_from_price {
                self.ohlc_cache.insert(
                    cache_key.clone(),
                    (
                        now + OHLC_CACHE_TTL,
                        Some(DailyOhlc {
                            prev_close: Some(prev),
                            open,
                            high,
                            low,
                        }),
                    ),
                );
            }
        }

        let change = price - prev;
        let ts = when.timestamp();
        let currency = market.currency().to_string();

        let row_name = p
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(symbol))
            .map(|s| s.to_string());
        if let Some(ref nm) = row_name {
            self.remember_name(market, symbol, nm);
        }
        let resolved_name = row_name.or_else(|| self.cached_name(market, symbol));

        let quote = Quote {
            market: market.as_str().to_string(),
            symbol: symbol.to_string(),
            name: resolved_name,
            price,
            change: (change * 10000.0).round() / 10000.0,
            change_pct: if prev != 0.0 {
                (change / prev * 100.0 * 100.0).round() / 100.0
            } else {
                0.0
            },
            currency,
            time: ts,
            reported_time: (broker_kind == "toss" && !p["timestamp"].is_null()).then_some(ts),
            open,
            high,
            low,
            prev_close: prev_opt,
        };
        trim_cache(&self.quote_cache, MAX_QUOTE_CACHE, now);
        let mut slot = self.quote_cache.entry(instrument).or_insert_with(|| (now + QUOTE_CACHE_TTL, quote.clone()));
        // A newer request may have finished while this one fetched daily candles.
        if slot.0 > now && slot.1.time > quote.time {
            return Ok(slot.1.clone());
        }
        *slot = (now + QUOTE_CACHE_TTL, quote.clone());
        Ok(quote)
    }

    pub async fn get_quote(
        &self,
        state: &AppState,
        user_id: &str,
        market: Market,
        symbol: &str,
    ) -> ApiResult<Quote> {
        Self::check(market, symbol)?;
        let client = state.get_broker_client(user_id)?;
        let bkind = client.kind().as_str();
        let mut params = HashMap::new();
        params.insert("symbols".to_string(), symbol.to_string());
        let rows = client
            .market_data(market, "/api/v1/prices", params)
            .await?
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let first = match rows.as_slice() {
            [] => return Err(ApiError::not_found("stock_not_found", symbol)),
            [row] => row,
            _ => return Err(price_mismatch()),
        };
        let mut q = self
            .build_quote(state, user_id, bkind, market, symbol, first)
            .await?;
        if q.name.is_none() {
            let names = self
                .resolve_symbol_names(state, user_id, market, &[symbol.to_string()])
                .await;
            if let Some(nm) = names.get(&symbol.to_uppercase()) {
                q.name = Some(nm.clone());
            }
        }
        Ok(q)
    }

    pub async fn get_quotes(
        &self,
        state: &AppState,
        user_id: &str,
        market: Market,
        symbols: &[String],
    ) -> ApiResult<HashMap<String, Result<Quote, ApiError>>> {
        let mut out: HashMap<String, Result<Quote, ApiError>> = HashMap::new();
        let client = state.get_broker_client(user_id)?;
        let bkind = client.kind().as_str();
        let scoped_uid = format!("{user_id}:{bkind}");
        let now = now_secs();

        let mut to_fetch = Vec::new();
        for sym in symbols {
            match Self::check(market, sym) {
                Ok(()) => {
                    if let Some(hit) = self.quote_cache.get(&(scoped_uid.clone(), market, sym.clone())) {
                        if hit.0 > now {
                            out.insert(sym.clone(), Ok(hit.1.clone()));
                            continue;
                        }
                    }
                    to_fetch.push(sym.clone());
                }
                Err(e) => {
                    out.insert(sym.clone(), Err(e));
                }
            }
        }
        if !to_fetch.is_empty() {
            let mut by_sym: HashMap<String, Value> = HashMap::new();
            let mut fatal_err: Option<ApiError> = None;
            let mut collect = |rows: Option<Value>, expected: &[String]| {
                let Some(Value::Array(rows)) = rows else { return };
                for row in rows {
                    let Some(symbol) = row["symbol"].as_str() else { continue };
                    let up = symbol.trim().to_uppercase();
                    if expected.contains(&up) {
                        // Keep duplicates unusable. A last-row-wins policy can select a different venue.
                        by_sym.entry(up).and_modify(|old| *old = Value::Null).or_insert(row);
                    }
                }
            };

            for chunk in to_fetch.chunks(PRICE_BATCH_SIZE) {
                let mut params = HashMap::new();
                params.insert("symbols".to_string(), chunk.join(","));
                match client
                    .market_data(market, "/api/v1/prices", params)
                    .await
                {
                    Ok(val) => collect(val, chunk),
                    Err(e) if is_fatal_quote_batch_err(&e) => {
                        fatal_err = Some(e);
                        break;
                    }
                    Err(e) => {
                        // A single bad/delisted symbol can reject an entire batch on broker APIs:
                        // fall back per-symbol so every valid symbol in the list still gets its quote.
                        if chunk.len() > 1 {
                            for sym in chunk {
                                let mut sp = HashMap::new();
                                sp.insert("symbols".to_string(), sym.clone());
                                match client
                                    .market_data(market, "/api/v1/prices", sp)
                                    .await
                                {
                                    Ok(val) => collect(val, std::slice::from_ref(sym)),
                                    Err(se) if is_fatal_quote_batch_err(&se) => {
                                        fatal_err = Some(se);
                                        break;
                                    }
                                    Err(_) => {}
                                }
                            }
                            if fatal_err.is_some() {
                                break;
                            }
                        } else if out.is_empty() {
                            fatal_err = Some(e);
                        }
                    }
                }
            }

            if by_sym.is_empty() && out.is_empty() {
                if let Some(err) = fatal_err {
                    return Err(err);
                }
            }

            if client.is_kiwoom() {
                for sym in to_fetch {
                    match by_sym.get(&sym) {
                        Some(row) if !row.get("lastPrice").unwrap_or(&Value::Null).is_null() => {
                            out.insert(
                                sym.clone(),
                                self.build_quote(state, user_id, bkind, market, &sym, row)
                                    .await,
                            );
                        }
                        _ => {
                            out.insert(sym.clone(), Err(ApiError::not_found("stock_not_found", &sym)));
                        }
                    }
                }
            } else {
                let pairs: Vec<(String, Option<Value>)> = to_fetch
                    .into_iter()
                    .map(|sym| {
                        let row = by_sym
                            .get(&sym)
                            .filter(|r| !r.get("lastPrice").unwrap_or(&Value::Null).is_null())
                            .cloned();
                        (sym, row)
                    })
                    .collect();
                let built: Vec<(String, Result<Quote, ApiError>)> = stream::iter(pairs)
                    .map(|(sym, row_opt)| async move {
                        match row_opt {
                            Some(row) => {
                                let res = self
                                    .build_quote(state, user_id, bkind, market, &sym, &row)
                                    .await;
                                (sym, res)
                            }
                            None => (sym.clone(), Err(ApiError::not_found("stock_not_found", &sym))),
                        }
                    })
                    .buffer_unordered(TOSS_QUOTE_BUILD_CONCURRENCY)
                    .collect()
                    .await;
                for (sym, res) in built {
                    out.insert(sym, res);
                }
            }
        }

        // Batch-fill missing stock names so watchlist & bot live price rows always show readable names
        let missing_names: Vec<String> = out
            .iter()
            .filter_map(|(sym, res)| match res {
                Ok(q) if q.name.is_none() => Some(sym.clone()),
                _ => None,
            })
            .collect();
        if !missing_names.is_empty() {
            let resolved = self
                .resolve_symbol_names(state, user_id, market, &missing_names)
                .await;
            for sym in missing_names {
                if let Some(nm) = resolved.get(&sym.to_uppercase()) {
                    if let Some(Ok(q)) = out.get_mut(&sym) {
                        q.name = Some(nm.clone());
                        if let Some(mut slot) = self.quote_cache.get_mut(&(scoped_uid.clone(), market, sym.clone())) {
                            if slot.1.time == q.time && slot.1.price == q.price {
                                slot.1.name = q.name.clone();
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    async fn enrich_chunk(client: &BrokerClient, syms: &[String]) -> HashMap<String, String> {
        let mut out = HashMap::new();
        if syms.is_empty() || client.is_kiwoom() {
            return out;
        }
        let mut params = HashMap::new();
        params.insert("symbols".to_string(), syms.join(","));
        if let Ok(Some(Value::Array(rows))) = client
            .request("GET", "/api/v1/stocks", Some(&params), None, None)
            .await
        {
            for r in rows {
                let sym = r.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                let eng = r
                    .get("englishName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if !sym.is_empty() && !eng.is_empty() {
                    out.insert(sym.to_string(), eng.to_string());
                }
            }
        }
        out
    }

    async fn stock_list(
        self: &Arc<Self>,
        state: &AppState,
        user_id: &str,
        market: Market,
    ) -> ApiResult<Vec<Instrument>> {
        let client = state.get_broker_client(user_id)?;
        let key = (format!("{user_id}:{}", client.kind().as_str()), market);
        let now = now_secs();
        if let Some(hit) = self.stocks.get(&key) {
            if hit.0 > now {
                return Ok(hit.1.clone());
            }
        }

        let lock = self
            .stock_locks
            .entry(key.clone())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone();
        let _guard = lock.lock().await;

        let now = now_secs();
        if let Some(hit) = self.stocks.get(&key) {
            if hit.0 > now {
                return Ok(hit.1.clone());
            }
        }

        let markets: &[&str] = match market {
            Market::KR => &["KOSPI", "KOSDAQ", "KR_ETC"],
            Market::US => &["NASDAQ", "NYSE", "AMEX", "US_ETC"],
        };
        let mut items: Vec<Instrument> = Vec::new();
        for (i, m) in markets.iter().enumerate() {
            if i > 0 && !client.is_kiwoom() {
                tokio::time::sleep(Duration::from_millis(1050)).await;
            }
            let mut params = HashMap::new();
            params.insert("market".to_string(), (*m).to_string());
            params.insert("status".to_string(), "ACTIVE".to_string());
            let rows = client
                .request("GET", "/api/v1/stocks/all", Some(&params), None, None)
                .await?
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            for s in rows {
                let sym = s.get("symbol").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let eng = s
                    .get("englishName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let name = s
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|x| !x.is_empty())
                    .map(|x| x.to_string())
                    .unwrap_or_else(|| eng.clone());
                let exch = s
                    .get("market")
                    .and_then(|v| v.as_str())
                    .unwrap_or(m)
                    .to_string();
                items.push(Instrument {
                    market: market.as_str().to_string(),
                    symbol: sym,
                    name,
                    exchange: exch,
                    english_name: eng,
                });
            }
        }

        if market == Market::US {
            let missing: Vec<String> = items
                .iter()
                .filter(|it| it.english_name.is_empty())
                .map(|it| it.symbol.clone())
                .collect();
            let sync_end = missing.len().min(STOCK_DETAIL_SYNC_LIMIT);
            for chunk in missing[..sync_end].chunks(STOCK_DETAIL_BATCH) {
                let enriched = Self::enrich_chunk(&client, chunk).await;
                for it in &mut items {
                    if let Some(eng) = enriched.get(&it.symbol) {
                        it.english_name = eng.clone();
                    }
                }
            }
            if missing.len() > sync_end {
                let bg_syms = missing[sync_end..].to_vec();
                let me = Arc::clone(self);
                let client_bg = client.clone();
                let bg_key = key.clone();
                tokio::spawn(async move {
                    for chunk in bg_syms.chunks(STOCK_DETAIL_BATCH) {
                        tokio::time::sleep(Duration::from_millis(STOCK_DETAIL_PACE_MS)).await;
                        let enriched = Self::enrich_chunk(&client_bg, chunk).await;
                        if let Some(mut entry) = me.stocks.get_mut(&bg_key) {
                            for it in &mut entry.1 {
                                if let Some(eng) = enriched.get(&it.symbol) {
                                    it.english_name = eng.clone();
                                }
                            }
                        }
                    }
                });
            }
        }

        let done = now_secs();
        for it in &items {
            let nm = if !it.name.trim().is_empty() && !it.name.eq_ignore_ascii_case(&it.symbol) {
                it.name.as_str()
            } else {
                it.english_name.as_str()
            };
            self.remember_name(market, &it.symbol, nm);
        }
        self.stocks.retain(|_, v| v.0 > done);
        self.stocks.insert(key, (done + STOCK_LIST_TTL, items.clone()));
        Ok(items)
    }

    pub async fn search(
        self: &Arc<Self>,
        state: &AppState,
        user_id: &str,
        market: Market,
        query: &str,
    ) -> ApiResult<Vec<Instrument>> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let list = self.stock_list(state, user_id, market).await?;
        let mut scored: Vec<(u8, usize, Instrument)> = Vec::new();
        for inst in list {
            let sym = inst.symbol.to_lowercase();
            let name = inst.name.to_lowercase();
            let eng = inst.english_name.to_lowercase();
            let rank = if sym == q {
                0
            } else if sym.starts_with(&q) {
                1
            } else if name.starts_with(&q) || eng.starts_with(&q) {
                2
            } else if name.contains(&q) || eng.contains(&q) {
                3
            } else {
                continue;
            };
            scored.push((rank, inst.name.chars().count(), inst));
        }
        scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        Ok(scored.into_iter().take(SEARCH_LIMIT).map(|x| x.2).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::integrations::toss::TossHttpOverride;
    use crate::users::credentials;
    use async_trait::async_trait;
    use serde_json::json;

    struct PartialFailToss;

    #[async_trait]
    impl TossHttpOverride for PartialFailToss {
        async fn request(
            &self,
            _method: &str,
            path: &str,
            params: Option<&HashMap<String, String>>,
            _json_body: Option<&Value>,
            _account_seq: Option<i64>,
        ) -> ApiResult<Option<Value>> {
            if path == "/api/v1/prices" {
                let syms = params
                    .and_then(|p| p.get("symbols"))
                    .map(|s| s.as_str())
                    .unwrap_or("");
                if syms.contains("BADSYM") {
                    return Err(ApiError::bad_request("toss_invalid_symbol", "unknown symbol BADSYM"));
                }
                let rows: Vec<Value> = syms
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        json!({
                            "symbol": s,
                            "lastPrice": if s == "NVDA" { 132.5 } else { 120.0 },
                            "prevClose": 130.0,
                            "openPrice": 131.0,
                            "highPrice": 133.0,
                            "lowPrice": 129.0,
                            "currency": "USD",
                        })
                    })
                    .collect();
                return Ok(Some(Value::Array(rows)));
            }
            if path == "/api/v1/stocks" {
                return Ok(Some(json!([])));
            }
            Ok(Some(json!({ "candles": [] })))
        }
    }

    #[tokio::test]
    async fn rejects_invalid_prices_and_preserves_an_absent_previous_close() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = AppState::new(Config::test_default(dir.path().to_owned())).unwrap();
        state.toss_override = Some(Arc::new(PartialFailToss));
        credentials::save_toss(&state, "u1", "cid", "csec", Some(1));
        let provider = TossMarketProvider::new();
        let no_previous = provider.build_quote(&state, "u1", "toss", Market::US, "XYZ", &json!({"symbol":"XYZ","lastPrice": 35.0})).await.unwrap();
        assert_eq!(no_previous.prev_close, None);
        for price in [json!(0), json!(-1.0), json!("NaN"), json!("inf")] {
            assert!(provider.build_quote(&state, "u1", "toss", Market::US, "ZZZ", &json!({"symbol":"ZZZ","lastPrice": price})).await.is_err());
        }
    }

    #[tokio::test]
    async fn get_quotes_falls_back_per_symbol_when_batch_contains_bad_symbol() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.data_dir = dir.path().to_path_buf();
        let mut state = AppState::new(cfg).unwrap();
        state.toss_override = Some(Arc::new(PartialFailToss));
        credentials::save_toss(&state, "u1", "cid", "csec", Some(1));

        let provider = TossMarketProvider::new();
        let syms = vec!["NVDA".to_string(), "BADSYM".to_string(), "ANT".to_string()];
        let out = provider.get_quotes(&state, "u1", Market::US, &syms).await.unwrap();

        assert_eq!(out.get("NVDA").unwrap().as_ref().unwrap().price, 132.5);
        assert_eq!(out.get("ANT").unwrap().as_ref().unwrap().price, 120.0);
        assert!(out.get("BADSYM").unwrap().is_err());
    }
}
#[cfg(test)]
mod identity_tests;
