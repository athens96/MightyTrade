//! Integrated Market Research Hub: Macro indicators (VIX, USD/KRW, US10Y, DXY),
//! Corporate Events (Earnings Calendar, Ex-Dividend, Revenue and earnings growth), and News snapshots (MT-37).

mod calendar;
mod macro_data;
mod news;

use super::{is_live_provider, provider_name, public_http};
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use dashmap::DashMap;
pub use macro_data::{classify_macro_temperature, get_macro_snapshot};
pub use news::check_public_news;
use once_cell::sync::Lazy;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::market::models::Market;
use crate::quant::fundamentals;
use crate::state::AppState;

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";
const RESEARCH_TTL_SECS: f64 = 1800.0;
const MAX_RESEARCH_CACHE: usize = 512;

static HTTP: Lazy<Client> = Lazy::new(|| {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(6))
        .build()
        .expect("research http client")
});

// Fixed-size locks collapse simultaneous requests for the same public data.
// No DashMap borrow is held over a network await.
static FETCH_LOCKS: Lazy<[tokio::sync::Mutex<()>; 16]> =
    Lazy::new(|| std::array::from_fn(|_| tokio::sync::Mutex::new(())));
static RESEARCH_CACHE: Lazy<DashMap<String, (f64, Value)>> = Lazy::new(DashMap::new);

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Only allows `http://` or `https://` URLs; rejects `javascript:`, `data:`, `vbscript:`, etc.
pub fn sanitize_http_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match reqwest::Url::parse(trimmed) {
        Ok(u)
            if matches!(u.scheme(), "https" | "http")
                && u.host_str().is_some()
                && u.username().is_empty()
                && u.password().is_none() =>
        {
            trimmed.to_string()
        }
        _ => String::new(),
    }
}

fn is_safe_symbol_segment(sym: &str) -> bool {
    !sym.is_empty()
        && sym.len() <= 24
        && sym
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'^' | b'='))
        && !sym.contains("..")
}

fn lock_for(key: &str) -> &'static tokio::sync::Mutex<()> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    &FETCH_LOCKS[hasher.finish() as usize % FETCH_LOCKS.len()]
}

fn days_until(today: NaiveDate, date: Option<&str>) -> Option<i64> {
    let target = NaiveDate::parse_from_str(date?, "%Y-%m-%d").ok()?;
    Some((target - today).num_days())
}

fn saved_date(state: &AppState, market: Market, symbol: &str) -> Option<(String, String, i64)> {
    state
        .ohlcv_cache
        .get_earnings_date(market.as_str(), symbol)
        .filter(|(date, _, _)| NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok())
}

fn fresh_date(state: &AppState, market: Market, symbol: &str) -> Option<String> {
    saved_date(state, market, symbol)
        .filter(|(_, src, updated)| {
            src == "manual" || (0..=86400).contains(&(Utc::now().timestamp() - updated))
        })
        .map(|(date, _, _)| date)
}

/// The trading guard never receives the demonstration dates used on the research screen.
pub async fn next_earnings_date(state: &AppState, market: Market, symbol: &str) -> Option<String> {
    let symbol = symbol.trim().to_uppercase();
    if let Some(date) = fresh_date(state, market, &symbol) {
        return Some(date);
    }
    if !is_live_provider(&provider_name(state, market)) {
        return None;
    }
    let key = format!("{}:{symbol}", market.as_str());
    let _guard = lock_for(&key).lock().await;
    if let Some(date) = fresh_date(state, market, &symbol) {
        return Some(date);
    }
    let date = calendar::fetch(market, &symbol).await.earnings?;
    state
        .ohlcv_cache
        .set_earnings_date(market.as_str(), &symbol, &date, "yahoo");
    fresh_date(state, market, &symbol).or(Some(date))
}

fn with_dates(
    state: &AppState,
    market: Market,
    symbol: &str,
    mut data: Value,
    mock: bool,
) -> Value {
    let now = Utc::now();
    let today = market.local_date(now);
    let reported = data["earnings"]["next_earnings_date"]
        .as_str()
        .map(str::to_owned);
    let (date, source, updated) = match saved_date(state, market, symbol) {
        Some((date, source, updated)) if source == "manual" || !mock => {
            let updated = DateTime::<Utc>::from_timestamp(updated, 0);
            let source = if source == "manual" {
                "manual"
            } else if reported.as_deref() == Some(&date) {
                "yahoo"
            } else {
                "cached"
            };
            (Some(date), source, updated)
        }
        _ if mock => (
            Some((today + ChronoDuration::days(12)).to_string()),
            "mock",
            Some(now),
        ),
        _ if reported.is_some() => (reported, "yahoo", None),
        _ => (None, "unavailable", None),
    };
    let days = days_until(today, date.as_deref());
    let earnings = &mut data["earnings"];
    earnings["next_earnings_date"] = json!(date);
    earnings["days_until_earnings"] = json!(days);
    earnings["date_source"] = json!(source);
    earnings["date_updated_at"] = json!(updated.map(|ts| ts.to_rfc3339()));
    earnings["date_stale"] = json!(
        source == "cached"
            && updated.is_none_or(|ts| !(0..=86400).contains(&(now - ts).num_seconds()))
    );
    data["market_date"] = json!(today);
    data["cache"] = state.ohlcv_cache.symbol_summary(market.as_str(), symbol);
    data
}

async fn public_research(state: &AppState, market: Market, sym: &str) -> Value {
    let key = format!("{}:{sym}", market.as_str());
    let _guard = lock_for(&key).lock().await;
    let now = now_secs();
    if let Some(hit) = RESEARCH_CACHE.get(&key) {
        if hit.0 > now {
            return hit.1.clone();
        }
    }

    let symbols = [sym.to_owned()];
    let (cal, fund_map) = tokio::join!(
        calendar::fetch(market, sym),
        tokio::time::timeout(
            Duration::from_secs(8),
            fundamentals::get_fundamentals(market.as_str(), &symbols, false)
        ),
    );
    if let Some(date) = &cal.earnings {
        // A failed fetch must not make an old date appear freshly confirmed.
        state
            .ohlcv_cache
            .set_earnings_date(market.as_str(), sym, date, "yahoo");
    }
    let f = fund_map
        .unwrap_or_default()
        .remove(sym)
        .unwrap_or(Value::Null);
    let fundamentals_source = f["source"].as_str().unwrap_or("unavailable");
    let calendar_source = if cal.symbol.is_some() {
        "yahoo"
    } else {
        "unavailable"
    };
    let available = [fundamentals_source, calendar_source]
        .iter()
        .filter(|&&s| s != "unavailable")
        .count();
    let out = json!({
        "market": market, "symbol": sym,
        "source": if available == 0 { "unavailable" } else if market == Market::KR { "naver+yahoo" } else { "yahoo" },
        "sources": { "fundamentals": fundamentals_source, "calendar": calendar_source },
        "updated_at": Utc::now().to_rfc3339(),
        "fundamentals_at": f["updated_at"],
        "earnings": {
            "next_earnings_date": cal.earnings, "ex_dividend_date": cal.ex_dividend,
            "revenue_growth_pct": cal.revenue_growth, "eps_growth_pct": cal.earnings_growth,
            "per": f["per"], "pbr": f["pbr"], "roe": cal.roe.or_else(|| f["roe"].as_f64()),
            "roe_estimated": cal.roe.is_none() && f["roe"].is_number(),
            "dividend_yield_pct": f["dividend_yield"], "market_cap": f["market_cap"],
            "year_high": f["year_high"], "year_low": f["year_low"],
            "target_mean": cal.target.or_else(|| f["target_mean"].as_f64()),
            "analyst_count": cal.analysts,
            "target_date": if cal.target.is_some() { Value::Null } else { f["target_date"].clone() },
        },
    });
    let ttl = match available {
        0 => 90.0,
        1 => 300.0,
        _ => RESEARCH_TTL_SECS,
    };
    cache_research_entry(key, now + ttl, now, out.clone());
    out
}

pub async fn get_news(state: &AppState, market: Market, symbol: Option<&str>) -> Value {
    if !is_live_provider(&provider_name(state, market)) {
        let now = Utc::now();
        let subject = symbol.unwrap_or(if market == Market::KR { "국내 시장" } else { "미국 시장" });
        return json!({
            "market": market, "symbol": symbol, "source": "mock", "stale": false, "updated_at": now.to_rfc3339(),
            "news": [
                { "title": format!("[예시] {subject} 분기 실적과 업황 점검"), "publisher": "모의 뉴스",
                    "link": "", "published_at": now.to_rfc3339() },
                { "title": format!("[예시] {subject} 최근 매매 동향 요약"), "publisher": "모의 뉴스",
                    "link": "", "published_at": (now - ChronoDuration::hours(1)).to_rfc3339() }
            ]
        });
    }
    let feed = news::latest(market, symbol).await;
    json!({
        "market": market, "symbol": symbol, "source": feed.source, "updated_at": feed.updated_at,
        "news": feed.news, "stale": feed.stale,
    })
}

pub async fn get_stock_research(state: &AppState, market: Market, symbol: &str) -> Value {
    let symbol = symbol.trim().to_uppercase();
    if !is_live_provider(&provider_name(state, market)) {
        let now = Utc::now();
        let sample = json!({
            "market": market, "symbol": symbol, "source": "mock", "updated_at": now.to_rfc3339(),
            "sources": { "fundamentals": "mock", "calendar": "mock", "news": "mock" },
            "earnings": {
                "ex_dividend_date": (market.local_date(now) + ChronoDuration::days(28)).to_string(),
                "revenue_growth_pct": 14.8, "eps_growth_pct": 21.3, "per": 15.2,
                "pbr": 1.65, "roe": 12.4, "roe_estimated": false, "dividend_yield_pct": 2.1,
                "market_cap": if market == Market::KR { 420_000_000_000_000.0 } else { 2_800_000_000_000.0 },
            },
            "news": get_news(state, market, Some(&symbol)).await["news"],
            "macro": macro_data::mock_macro_snapshot(),
        });
        return with_dates(state, market, &symbol, sample, true);
    }
    let (mut data, macro_data, headlines) = tokio::join!(
        public_research(state, market, &symbol),
        get_macro_snapshot(state),
        news::latest(market, Some(&symbol)),
    );
    if data["source"] == "unavailable" && headlines.source != "unavailable" {
        data["source"] = json!(headlines.source);
    }
    data["sources"]["news"] = json!(headlines.source);
    data["news_updated_at"] = json!(headlines.updated_at);
    data["news_stale"] = json!(headlines.stale);
    data["news"] = Value::Array(headlines.news);
    data["macro"] = macro_data;
    with_dates(state, market, &symbol, data, false)
}

fn cache_research_entry(key: String, expires_at: f64, now: f64, val: Value) {
    if RESEARCH_CACHE.len() >= MAX_RESEARCH_CACHE {
        RESEARCH_CACHE.retain(|_, (exp, _)| *exp > now);
        if RESEARCH_CACHE.len() >= MAX_RESEARCH_CACHE {
            // Evict soonest-expiring half to cap memory without dropping the entire working set
            let mut entries: Vec<(String, f64)> = RESEARCH_CACHE
                .iter()
                .map(|r| (r.key().clone(), r.value().0))
                .collect();
            entries.sort_by(|a, b| a.1.total_cmp(&b.1));
            let drop_count = (entries.len() / 2).max(1);
            for (k, _) in entries.into_iter().take(drop_count) {
                RESEARCH_CACHE.remove(&k);
            }
        }
    }
    RESEARCH_CACHE.insert(key, (expires_at, val));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_dates_follow_seoul_and_new_york_even_on_dst_boundaries() {
        for (utc, kr, us) in [
            ("2026-01-01T04:30:00Z", "2026-01-01", "2025-12-31"),
            ("2026-07-01T04:30:00Z", "2026-07-01", "2026-07-01"),
            ("2026-03-08T16:00:00Z", "2026-03-09", "2026-03-08"),
        ] {
            let utc = utc.parse::<DateTime<Utc>>().unwrap();
            assert_eq!(days_until(Market::KR.local_date(utc), Some(kr)), Some(0));
            assert_eq!(days_until(Market::US.local_date(utc), Some(us)), Some(0));
        }
    }

    #[test]
    fn failed_calendar_refresh_preserves_the_last_success_time() {
        let dir = tempfile::tempdir().unwrap();
        let state =
            AppState::new(crate::config::Config::test_default(dir.path().to_owned())).unwrap();
        state
            .ohlcv_cache
            .set_earnings_date("KR", "005930", "2026-01-03", "yahoo");
        let db = rusqlite::Connection::open(dir.path().join("ohlcv_cache.db")).unwrap();
        db.execute("UPDATE earnings_events SET updated_ts = 100", [])
            .unwrap();
        let data = with_dates(&state, Market::KR, "005930", json!({"earnings":{}}), false);
        assert_eq!(data["earnings"]["date_source"], "cached");
        assert_eq!(data["earnings"]["date_stale"], true);
        assert_eq!(saved_date(&state, Market::KR, "005930").unwrap().2, 100);
        assert!(fresh_date(&state, Market::KR, "005930").is_none());
    }

    #[tokio::test]
    async fn mock_screen_dates_never_feed_the_trading_guard() {
        let dir = tempfile::tempdir().unwrap();
        let state =
            AppState::new(crate::config::Config::test_default(dir.path().to_owned())).unwrap();
        let res = get_stock_research(&state, Market::US, "AAPL").await;
        assert_eq!(res["earnings"]["days_until_earnings"], 12);
        assert_eq!(res["earnings"]["date_source"], "mock");
        assert_eq!(next_earnings_date(&state, Market::US, "AAPL").await, None);
    }

    #[test]
    fn research_cache_prunes_expired_and_caps_memory_growth() {
        RESEARCH_CACHE.clear();
        let now = 10_000.0;
        // Fill past MAX_RESEARCH_CACHE with half expired and half active
        for i in 0..(MAX_RESEARCH_CACHE + 120) {
            let exp = if i < 200 {
                now - 10.0 // already expired
            } else {
                now + 100.0 + i as f64 // active, monotonically newer expiry
            };
            cache_research_entry(format!("TEST:{i}"), exp, now, json!({ "i": i }));
            assert!(
                RESEARCH_CACHE.len() <= MAX_RESEARCH_CACHE,
                "RESEARCH_CACHE exceeded cap: {} > {}",
                RESEARCH_CACHE.len(),
                MAX_RESEARCH_CACHE
            );
        }
        // Expired entries must have been pruned and freshest entries retained
        assert!(RESEARCH_CACHE.get("TEST:0").is_none());
        let newest_key = format!("TEST:{}", MAX_RESEARCH_CACHE + 119);
        assert!(RESEARCH_CACHE.get(&newest_key).is_some());
        RESEARCH_CACHE.clear();
    }
}
