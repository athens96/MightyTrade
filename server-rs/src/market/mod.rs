pub mod aggregate;
pub(crate) mod depth;
pub mod extras;
pub mod mock;
pub mod models;
pub mod official;
pub mod ohlcv_cache;
mod public_http;
pub mod research;
pub mod routes;
pub mod toss;

use std::collections::HashMap;

use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;
use models::{Candle, Instrument, Interval, Market, Quote};

pub fn provider_name(state: &AppState, market: Market) -> String {
    state
        .config
        .market_providers
        .get(market.as_str())
        .cloned()
        .unwrap_or_else(|| "mock".to_string())
}

pub(crate) fn is_live_provider(name: &str) -> bool {
    matches!(name, "toss" | "kiwoom" | "broker")
}

pub async fn get_candles(
    state: &AppState,
    user_id: &str,
    market: Market,
    symbol: &str,
    interval: Interval,
    limit: usize,
) -> ApiResult<(String, Vec<Candle>)> {
    let name = provider_name(state, market);
    if is_live_provider(&name) {
        let broker = crate::users::credentials::active_broker(state, user_id);
        let data = state
            .market_toss
            .get_candles(state, user_id, market, symbol, interval, limit)
            .await?;
        Ok((broker.as_str().to_string(), data))
    } else {
        Ok(("mock".to_string(), mock::get_candles(market, symbol, interval, limit)))
    }
}

pub async fn get_history(
    state: &AppState,
    user_id: &str,
    market: Market,
    symbol: &str,
    interval: Interval,
    start_ts: i64,
) -> ApiResult<Vec<Candle>> {
    if is_live_provider(&provider_name(state, market)) {
        let iv = interval.as_str();
        let ttl = if interval == Interval::D1 { 4 * 3600 } else { 300 };
        let early = state.ohlcv_cache.earliest_ts(market.as_str(), symbol, iv);
        let late = state.ohlcv_cache.latest_ts(market.as_str(), symbol, iv);
        let covers_start = if start_ts <= 0 {
            early.is_some() && state.ohlcv_cache.has_full_history(market.as_str(), symbol, iv)
        } else {
            early.is_some_and(|e| e <= start_ts + 14 * 86400)
        };
        if covers_start && state.ohlcv_cache.is_fresh(market.as_str(), symbol, iv, ttl) {
            let cached = state.ohlcv_cache.load_candles(
                market.as_str(),
                symbol,
                iv,
                if start_ts > 0 { Some(start_ts) } else { None },
            );
            if cached.len() >= 20 {
                return Ok(cached);
            }
        }
        // Incremental fetch from latest cached timestamp when cache already covers start_ts
        let fetch_from = if covers_start {
            late.map(|l| (l - 5 * 86400).max(start_ts)).unwrap_or(start_ts)
        } else {
            start_ts
        };
        let fetched = state
            .market_toss
            .get_history(state, user_id, market, symbol, interval, fetch_from)
            .await?;
        if !fetched.is_empty() {
            let inserted = state
                .ohlcv_cache
                .upsert_candles(market.as_str(), symbol, iv, &fetched);
            if inserted > 0 && start_ts <= 0 && !covers_start {
                state
                    .ohlcv_cache
                    .mark_full_history(market.as_str(), symbol, iv);
            }
        }
        let merged = state.ohlcv_cache.load_candles(
            market.as_str(),
            symbol,
            iv,
            if start_ts > 0 { Some(start_ts) } else { None },
        );
        if !merged.is_empty() {
            Ok(merged)
        } else {
            Ok(fetched)
        }
    } else {
        Ok(mock::get_history(market, symbol, interval, start_ts))
    }
}

pub async fn get_quote(
    state: &AppState,
    user_id: &str,
    market: Market,
    symbol: &str,
) -> ApiResult<Quote> {
    if is_live_provider(&provider_name(state, market)) {
        state
            .market_toss
            .get_quote(state, user_id, market, symbol)
            .await
    } else {
        Ok(mock::get_quote(market, symbol))
    }
}

pub async fn get_quotes(
    state: &AppState,
    user_id: &str,
    market: Market,
    symbols: &[String],
) -> ApiResult<HashMap<String, Result<Quote, ApiError>>> {
    if is_live_provider(&provider_name(state, market)) {
        state
            .market_toss
            .get_quotes(state, user_id, market, symbols)
            .await
    } else {
        let mut out = HashMap::new();
        for sym in symbols {
            out.insert(sym.clone(), Ok(mock::get_quote(market, sym)));
        }
        Ok(out)
    }
}

pub async fn resolve_symbol_names(
    state: &AppState,
    user_id: &str,
    market: Market,
    symbols: &[String],
) -> HashMap<String, String> {
    if is_live_provider(&provider_name(state, market)) {
        state
            .market_toss
            .resolve_symbol_names(state, user_id, market, symbols)
            .await
    } else {
        let mut out = HashMap::new();
        for raw in symbols {
            let sym = raw.trim().to_uppercase();
            if sym.is_empty() {
                continue;
            }
            if let Some(nm) = mock::lookup_name(market, &sym) {
                out.insert(sym, nm);
            }
        }
        out
    }
}

pub async fn search(
    state: &AppState,
    user_id: &str,
    market: Market,
    query: &str,
) -> ApiResult<Vec<Instrument>> {
    if is_live_provider(&provider_name(state, market)) {
        state
            .market_toss
            .search(state, user_id, market, query)
            .await
    } else {
        Ok(mock::search(market, query))
    }
}
