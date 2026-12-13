use axum::extract::{Query, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

fn no_store(v: Value) -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-store")], Json(v))
}

use super::extras;
use super::models::{Interval, Market};
use super::research;
use crate::auth::extractors::AuthUser;
use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/candles", get(candles))
        .route("/quote", get(quote))
        .route("/quotes", get(quotes))
        .route("/search", get(search))
        .route("/overview", get(overview))
        .route("/warnings", get(warnings))
        .route("/investor-flow", get(investor_flow))
        .route("/orderbook", get(orderbook))
        .route("/regimes", get(regimes))
        .route("/macro", get(macro_snapshot))
        .route("/news", get(headlines))
        .route("/research", get(stock_research))
        .route("/filings", get(filings))
        .route("/financials", get(financials))
        .route("/treasury", get(treasury))
        .route("/economy", get(economy))
        .route("/cache/stats", get(cache_stats))
}

#[derive(Deserialize)]
struct MarketSymbolQuery {
    market: Option<String>,
    symbol: Option<String>,
    interval: Option<String>,
    limit: Option<i64>,
    count: Option<i64>,
}

#[derive(Deserialize)]
struct QuotesQuery {
    market: Option<String>,
    symbols: Option<String>,
}

#[derive(Deserialize)]
struct SearchQuery {
    market: Option<String>,
    q: Option<String>,
}

fn parse_symbol(raw: Option<&str>) -> ApiResult<String> {
    let s = raw.unwrap_or("").trim().to_uppercase();
    if s.is_empty() || s.len() > 20 {
        return Err(ApiError::code_only(400, "invalid_symbol"));
    }
    Ok(s)
}

async fn candles(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<impl IntoResponse> {
    let market = Market::parse(q.market.as_deref().unwrap_or(""))?;
    let symbol = parse_symbol(q.symbol.as_deref())?;
    let interval = Interval::parse(q.interval.as_deref().unwrap_or("1d"))?;
    let limit = q.limit.unwrap_or(200).clamp(1, 1000) as usize;
    let uid = user["id"].as_str().unwrap_or("");
    let (provider, data) =
        super::get_candles(&state, uid, market, &symbol, interval, limit).await?;
    Ok(no_store(json!({
        "market": market.as_str(),
        "symbol": symbol,
        "interval": interval.as_str(),
        "provider": provider,
        "candles": data,
    })))
}

async fn quote(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<impl IntoResponse> {
    let market = Market::parse(q.market.as_deref().unwrap_or(""))?;
    let symbol = parse_symbol(q.symbol.as_deref())?;
    let uid = user["id"].as_str().unwrap_or("");
    let provider = quote_provider(&state, uid, market);
    let res = super::get_quote(&state, uid, market, &symbol).await?;
    Ok(no_store(json!({ "quote": res, "provider": provider })))
}

fn quote_provider(state: &AppState, uid: &str, market: Market) -> &'static str {
    if super::is_live_provider(&super::provider_name(state, market)) {
        crate::users::credentials::active_broker(state, uid).as_str()
    } else {
        "mock"
    }
}

async fn quotes(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<QuotesQuery>,
) -> ApiResult<impl IntoResponse> {
    let market = Market::parse(q.market.as_deref().unwrap_or(""))?;
    let mut symbols: Vec<String> = Vec::new();
    for part in q.symbols.unwrap_or_default().split(',') {
        let s = part.trim().to_uppercase();
        if !s.is_empty() && !symbols.contains(&s) {
            symbols.push(s);
        }
    }
    if symbols.is_empty() || symbols.len() > 50 || symbols.iter().any(|s| s.len() > 20) {
        return Err(ApiError::bad_request(
            "invalid_symbols",
            "symbols: 1~50 comma-separated codes",
        ));
    }
    let uid = user["id"].as_str().unwrap_or("");
    let provider = quote_provider(&state, uid, market);
    let map = super::get_quotes(&state, uid, market, &symbols).await?;
    let mut items = Vec::with_capacity(symbols.len());
    for sym in symbols {
        match map.get(&sym) {
            None => items.push(json!({ "symbol": sym, "error": "not_found" })),
            Some(Err(e)) => items.push(json!({ "symbol": sym, "error": e.code })),
            Some(Ok(qt)) => items.push(serde_json::to_value(qt).unwrap_or(Value::Null)),
        }
    }
    Ok(no_store(json!({ "items": items, "provider": provider })))
}

async fn search(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    let market = Market::parse(q.market.as_deref().unwrap_or(""))?;
    let query = q.q.unwrap_or_default();
    if query.trim().is_empty() {
        return Ok(Json(json!({ "items": [] })));
    }
    let uid = user["id"].as_str().unwrap_or("");
    let items = super::search(&state, uid, market, &query).await?;
    Ok(Json(json!({ "items": items })))
}

async fn overview(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> ApiResult<impl IntoResponse> {
    let uid = user["id"].as_str().unwrap_or("");
    Ok(no_store(extras::overview(&state, uid).await?))
}

async fn warnings(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<Json<Value>> {
    let market = Market::parse(q.market.as_deref().unwrap_or(""))?;
    let symbol = parse_symbol(q.symbol.as_deref())?;
    let uid = user["id"].as_str().unwrap_or("");
    Ok(Json(json!({ "items": extras::warnings(&state, uid, market, &symbol).await? })))
}

async fn investor_flow(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<Json<Value>> {
    let symbol = parse_symbol(q.symbol.as_deref())?;
    let count = q.count.unwrap_or(20).clamp(1, 100) as usize;
    let uid = user["id"].as_str().unwrap_or("");
    Ok(Json(extras::investor_flow(&state, uid, &symbol, count).await?))
}

async fn orderbook(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<impl IntoResponse> {
    let market = Market::parse(q.market.as_deref().unwrap_or(""))?;
    let symbol = parse_symbol(q.symbol.as_deref())?;
    let uid = user["id"].as_str().unwrap_or("");
    Ok(no_store(extras::orderbook(&state, uid, market, &symbol).await?))
}

async fn regimes(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let kr = crate::quant::market_timing::current_regime_snapshot(&state, uid, "KR", None, 20, 60, None).await;
    let us = crate::quant::market_timing::current_regime_snapshot(&state, uid, "US", None, 20, 60, None).await;
    Ok(Json(json!({ "KR": kr, "US": us })))
}

async fn macro_snapshot(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
) -> ApiResult<impl IntoResponse> {
    Ok(no_store(research::get_macro_snapshot(&state).await))
}

async fn headlines(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<impl IntoResponse> {
    let (market, symbol) = if q.symbol.is_some() {
        let (market, symbol) = research_symbol(&q)?;
        (market, Some(symbol))
    } else {
        (Market::parse(q.market.as_deref().unwrap_or(""))?, None)
    };
    Ok(no_store(research::get_news(&state, market, symbol.as_deref()).await))
}

async fn stock_research(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<impl IntoResponse> {
    let (market, symbol) = research_symbol(&q)?;
    Ok(no_store(research::get_stock_research(&state, market, &symbol).await))
}

fn research_symbol(query: &MarketSymbolQuery) -> ApiResult<(Market, String)> {
    let market = Market::parse(query.market.as_deref().unwrap_or(""))?;
    let symbol = parse_symbol(query.symbol.as_deref())?;
    if !market.validate_symbol(&symbol) || symbol.contains("..") {
        return Err(ApiError::bad_request("invalid_symbol", "시장을 확인하고 종목 코드를 다시 입력하세요."));
    }
    Ok((market, symbol))
}

async fn filings(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<impl IntoResponse> {
    let (market, symbol) = research_symbol(&q)?;
    Ok(no_store(super::official::company(&state, market, &symbol, false).await))
}

async fn financials(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
    Query(q): Query<MarketSymbolQuery>,
) -> ApiResult<impl IntoResponse> {
    let (market, symbol) = research_symbol(&q)?;
    Ok(no_store(super::official::company(&state, market, &symbol, true).await))
}

async fn treasury(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
) -> impl IntoResponse {
    no_store(super::official::rates(&state).await)
}

async fn economy(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
) -> impl IntoResponse {
    no_store(super::official::economy(&state).await)
}

async fn cache_stats(
    State(state): State<AppState>,
    AuthUser(_): AuthUser,
) -> Json<Value> {
    Json(state.ohlcv_cache.stats())
}
