//! MightyTrade MCP (Model Context Protocol) JSON-RPC 2.0 Server (MT-39).
//!
//! Enables Claude Desktop, ChatGPT, and Gemini (Antigravity) to connect directly
//! to MightyTrade's real market data, screener, backtest, Strategy Arena, portfolio
//! optimizer, 6-Gate risk audit, paper bot builder, and semi-auto order proposer.
//!
//! Security policy:
//! - Strict bearer token authentication with scope isolation (`read`, `paper`, `semi_propose`).
//! - Tenant isolation: all bot/watchlist/account operations are bound strictly to `token.user_id`.
//! - Unattended live order execution is unconditionally prohibited via MCP.

pub mod tokens;

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{Duration, Utc};
use futures_util::future::join_all;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

static MCP_SYMBOL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[0-9A-Z][0-9A-Z.\-]{0,19}$").unwrap());

fn parse_valid_symbol(raw: Option<&str>) -> Result<String, (i64, String, Option<Value>)> {
    let s = raw.unwrap_or("").trim().to_uppercase();
    if !MCP_SYMBOL_RE.is_match(&s) {
        return Err((
            -32602,
            "유효하지 않은 종목 코드 형식입니다 (영문 대문자·숫자·점·하이픈 최대 20자)".to_string(),
            Some(json!({ "error": "invalid_symbol" })),
        ));
    }
    Ok(s)
}

fn sanitize_reason(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect::<String>()
        .trim()
        .to_string()
}

use crate::auth::extractors::AuthUser;
use crate::autotrade::{analytics, bots, multi_daytrade};
use crate::errors::{ApiError, ApiResult};
use crate::market::models::{Interval, Market};
use crate::market::{self, research};
use crate::quant::arena::{self, TimeframeData};
use crate::quant::data::cost_defaults;
use crate::quant::engine::{run_backtest, Bars, Costs, RiskRules};
use crate::quant::indicators as ind;
use crate::quant::market_timing;
use crate::quant::portfolio;
use crate::quant::risk_audit;
use crate::quant::screener;
use crate::quant::screener_data;
use crate::quant::strategies::get_spec;
use crate::state::AppState;

use tokens::VerifiedMcpToken;

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(mcp_jsonrpc))
        .route("/tokens", get(list_my_tokens).post(create_my_token))
        .route("/tokens/{token_id}", delete(revoke_my_token))
}

async fn list_my_tokens(State(state): State<AppState>, AuthUser(user): AuthUser) -> Json<Value> {
    let uid = user["id"].as_str().unwrap_or("");
    Json(json!({
        "endpoint": "/api/mcp",
        "protocol_version": MCP_PROTOCOL_VERSION,
        "items": tokens::list_tokens(&state, uid),
    }))
}

async fn create_my_token(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let label = body
        .get("label")
        .and_then(|v| v.as_str())
        .unwrap_or("AI 퀀트 데스크");
    let created = tokens::create_token(&state, uid, label, body.get("scopes"))?;
    Ok(Json(created))
}

async fn revoke_my_token(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(token_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    tokens::revoke_token(&state, uid, &token_id)?;
    Ok(Json(json!({ "ok": true })))
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>, data: Option<Value>) -> Value {
    let mut err = json!({
        "code": code,
        "message": message.into(),
    });
    if let Some(d) = data {
        err["data"] = d;
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": err,
    })
}

fn tool_defs() -> Value {
    json!([
        {
            "name": "get_quote_and_research",
            "description": "[scope: read] 종목의 실시간/최신 시세, 기술적 추세 진단(SMA20·60·RSI14), 거시 시장 온도(VIX·환율·금리), 실적발표일·재무 성장률·최근 뉴스를 통합 조회합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "market": { "type": "string", "enum": ["KR", "US"] },
                    "symbol": { "type": "string", "description": "종목 코드 (예: 005930, NVDA)" }
                },
                "required": ["market", "symbol"]
            }
        },
        {
            "name": "run_screener",
            "description": "[scope: read] 퀀트 종목 발굴 스크리너를 실행해 유망 종목 상위 목록과 점수·근거를 반환합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "market": { "type": "string", "enum": ["KR", "US"] },
                    "preset": { "type": "string", "default": "momentum_quality" },
                    "universe": { "type": "string", "description": "유니버스 ID 또는 custom" },
                    "symbols": { "type": "array", "items": { "type": "string" } },
                    "top_n": { "type": "integer", "default": 10 }
                },
                "required": ["market"]
            }
        },
        {
            "name": "run_backtest",
            "description": "[scope: read] 선택한 종목과 전략(18종 중 1개)으로 백테스트를 실행하고 수익률·샤프·MDD·QuantStats 티어시트 핵심 지표 및 6-Gate 리스크 심사 결과를 반환합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "market": { "type": "string", "enum": ["KR", "US"] },
                    "symbol": { "type": "string" },
                    "strategy": { "type": "string", "description": "전략 ID (예: ma_cross, rsi2, vol_breakout, alpha_combo)" },
                    "period": { "type": "string", "enum": ["1y", "3y", "5y", "10y", "max"], "default": "3y" },
                    "params": { "type": "object" },
                    "risk": { "type": "object" }
                },
                "required": ["market", "symbol", "strategy"]
            }
        },
        {
            "name": "run_strategy_arena",
            "description": "[scope: read] 선택한 종목에 대해 18종 전체 전략을 rayon 병렬 백테스트하고 6-Gate 등급(KEEP/CAUTION/KILL)과 순위표를 반환합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "market": { "type": "string", "enum": ["KR", "US"] },
                    "symbol": { "type": "string" },
                    "period": { "type": "string", "enum": ["1y", "3y", "5y", "10y", "max"], "default": "3y" },
                    "category": { "type": "string", "enum": ["all", "daily", "swing", "daytrade"], "default": "all" },
                    "sort_by": { "type": "string", "default": "sharpe" }
                },
                "required": ["market", "symbol"]
            }
        },
        {
            "name": "run_portfolio_backtest",
            "description": "[scope: read] 다중 ETF/주식 자산배분 이론(all_weather, hrp, vaa, daa, baa 등)으로 포트폴리오 백테스트와 6-Gate 심사를 실행합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "market": { "type": "string", "enum": ["KR", "US"] },
                    "model": { "type": "string", "default": "all_weather" },
                    "period": { "type": "string", "enum": ["1y", "3y", "5y", "10y", "max"], "default": "5y" },
                    "rebalance": { "type": "string", "enum": ["monthly", "quarterly", "yearly", "drift"] }
                },
                "required": ["market"]
            }
        },
        {
            "name": "audit_strategy_risk",
            "description": "[scope: read] 종목·전략 조합에 대해 6-Gate 리스크 검열(거래수·샤프·MDD·알파·집중도·승률)만 집중 진단합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "market": { "type": "string", "enum": ["KR", "US"] },
                    "symbol": { "type": "string" },
                    "strategy": { "type": "string" },
                    "period": { "type": "string", "default": "3y" }
                },
                "required": ["market", "symbol", "strategy"]
            }
        },
        {
            "name": "get_bots_overview",
            "description": "[scope: read] 본인 계정의 자동매매 봇 전체 목록과 실제 투자 vs 가상 투자 분리 통합 현황을 조회합니다.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_bot_detail",
            "description": "[scope: read] 본인 소유 특정 자동매매 봇의 보유 현황, 최근 매매 기록, 성과 티어시트 요약을 조회합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "bot_id": { "type": "string" }
                },
                "required": ["bot_id"]
            }
        },
        {
            "name": "get_watchlist_and_regimes",
            "description": "[scope: read] 본인 관심종목 목록과 국내(KR)·미국(US) 마켓 타이밍 신호등(상승/주의/하락) 상태를 조회합니다.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "create_paper_bot",
            "description": "[scope: paper] 안전한 모의투자(paper) 전용 봇을 꺼진 상태(enabled=false)로 생성합니다. 실거래(live) 모드 생성은 보안상 영구 차단됩니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["single", "multi_daytrade", "rebalance", "rotation", "dca"], "default": "single" },
                    "name": { "type": "string" },
                    "market": { "type": "string", "enum": ["KR", "US"] },
                    "symbol": { "type": "string" },
                    "strategy": { "type": "string" },
                    "extractor": { "type": "string" },
                    "custom_symbols": { "type": "array", "items": { "type": "string" } },
                    "capital": { "type": "number" },
                    "params": { "type": "object" },
                    "risk": { "type": "object" },
                    "guard": { "type": "object" }
                },
                "required": ["market"]
            }
        },
        {
            "name": "propose_semi_auto_order",
            "description": "[scope: semi_propose] 본인 소유의 반자동(semi) 봇에 1클릭 승인 대기 주문 제안을 등록합니다. 실제 주문 전송은 반드시 사용자가 웹 또는 텔레그램 OTP로 직접 승인해야 합니다.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "bot_id": { "type": "string" },
                    "symbol": { "type": "string" },
                    "side": { "type": "string", "enum": ["BUY", "SELL"] },
                    "qty": { "type": "integer", "minimum": 1 },
                    "kind": { "type": "string", "enum": ["market", "limit"], "default": "market" },
                    "level": { "type": "number" },
                    "reason": { "type": "string" }
                },
                "required": ["bot_id", "symbol", "side", "qty"]
            }
        }
    ])
}

fn period_days(period: &str) -> Option<Option<i64>> {
    match period {
        "1y" => Some(Some(365)),
        "3y" => Some(Some(365 * 3)),
        "5y" => Some(Some(365 * 5)),
        "10y" => Some(Some(3652)),
        "max" => Some(None),
        _ => None,
    }
}

async fn load_bars_for_mcp(
    state: &AppState,
    uid: &str,
    market: Market,
    symbol: &str,
    tf: &str,
    period: &str,
    warmup: usize,
) -> ApiResult<(Bars, usize)> {
    let is_mock = market::provider_name(state, market) != "toss";
    if tf != "1d" {
        let interval = Interval::parse(tf)?;
        let mut bars_opt = if !is_mock {
            screener_data::fetch_public_intraday_cached(
                Some(&state.ohlcv_cache),
                market.as_str(),
                symbol,
                tf,
            )
            .await
        } else {
            None
        };
        if bars_opt.is_none() {
            let (_, cs) = market::get_candles(state, uid, market, symbol, interval, 400).await?;
            bars_opt = Some(Bars::from_candles(&cs));
        }
        let bars = bars_opt.unwrap();
        if bars.len() < 2 || warmup >= bars.len() - 1 {
            return Err(ApiError::bad_request("not_enough_data", "데이터가 부족합니다"));
        }
        return Ok((bars, warmup));
    }

    let days_opt = period_days(period).ok_or_else(|| ApiError::code_only(400, "invalid_period"))?;
    let now = Utc::now().timestamp();
    let start_ts = days_opt.map(|d| now - d * 86400).unwrap_or(0);
    let fetch_from = days_opt
        .map(|_| start_ts - ((warmup as f64 * 1.6 + 15.0) * 86400.0) as i64)
        .unwrap_or(0);
    let mut bars_opt = if !is_mock {
        screener_data::fetch_public_history_cached(
            Some(&state.ohlcv_cache),
            market.as_str(),
            &[symbol.to_string()],
            period,
        )
        .await
        .remove(symbol)
    } else {
        None
    };
    if bars_opt.is_none() {
        let cs = market::get_history(state, uid, market, symbol, Interval::D1, fetch_from).await?;
        bars_opt = Some(Bars::from_candles(&cs));
    }
    let bars = bars_opt.unwrap();
    let first = bars
        .time
        .iter()
        .position(|&t| t >= start_ts)
        .unwrap_or(0);
    let start = first.max(warmup);
    if bars.len() < 2 || start >= bars.len() - 1 {
        return Err(ApiError::bad_request("not_enough_data", "데이터가 부족합니다"));
    }
    Ok((bars, start))
}

async fn execute_tool(
    state: &AppState,
    tok: &VerifiedMcpToken,
    name: &str,
    args: &Value,
) -> Result<Value, (i64, String, Option<Value>)> {
    let uid = &tok.user_id;
    let require_scope = |sc: &str| -> Result<(), (i64, String, Option<Value>)> {
        if tok.has_scope(sc) {
            Ok(())
        } else {
            Err((
                -32003,
                format!("이 도구를 호출하려면 '{sc}' 권한 스코프가 필요합니다"),
                Some(json!({ "error": "insufficient_scope", "required": sc })),
            ))
        }
    };

    // Unconditional security block against any live trading attempt
    if matches!(
        name,
        "place_live_order" | "execute_order" | "set_bot_live" | "approve_order" | "buy_live" | "sell_live"
    ) {
        return Err((
            -32003,
            "보안 원칙상 MCP를 통한 무인 실거래 직접 주문 및 승인은 영구 차단되어 있습니다. 모의 봇 생성(create_paper_bot) 또는 반자동 제안(propose_semi_auto_order)을 사용해 주세요.".to_string(),
            Some(json!({ "error": "live_trading_forbidden_via_mcp" })),
        ));
    }

    match name {
        "get_quote_and_research" => {
            require_scope("read")?;
            let market = Market::parse(args["market"].as_str().unwrap_or(""))
                .map_err(|e| (-32602, e.message, None))?;
            let symbol = parse_valid_symbol(args["symbol"].as_str())?;
            let (quote_res, candles_res, res) = tokio::join!(
                market::get_quote(state, uid, market, &symbol),
                market::get_candles(state, uid, market, &symbol, Interval::D1, 120),
                research::get_stock_research(state, market, &symbol),
            );
            let quote = quote_res.map_err(|e| (-32000, e.message, None))?;
            let (_, candles) = candles_res.map_err(|e| (-32000, e.message, None))?;
            let closes: Vec<f64> = candles.iter().map(|c| c.close).collect();
            let sma20 = ind::sma(&closes, 20).last().copied().flatten();
            let sma60 = ind::sma(&closes, 60).last().copied().flatten();
            let rsi14 = ind::rsi(&closes, 14).last().copied().flatten();
            let last_close = closes.last().copied();
            let trend = match (last_close, sma20, sma60) {
                (Some(c), Some(s20), Some(s60)) if c > s20 && s20 > s60 => "상승 정배열",
                (Some(c), Some(s20), Some(s60)) if c < s20 && s20 < s60 => "하락 역배열",
                _ => "횡보/혼조",
            };
            Ok(json!({
                "market": market.as_str(),
                "symbol": symbol,
                "quote": quote,
                "technical_diagnosis": {
                    "trend": trend,
                    "last_close": last_close,
                    "sma20": sma20,
                    "sma60": sma60,
                    "rsi14": rsi14,
                },
                "research": res,
            }))
        }

        "run_screener" => {
            require_scope("read")?;
            let market = Market::parse(args["market"].as_str().unwrap_or(""))
                .map_err(|e| (-32602, e.message, None))?;
            let preset = args["preset"].as_str().unwrap_or("momentum_quality");
            let default_uni = if market == Market::KR { "kr_all_150" } else { "us_sp100" };
            let universe = args["universe"].as_str().unwrap_or(default_uni);
            let custom: Option<Vec<String>> = args["symbols"].as_array().map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_uppercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            });
            let top_n = args["top_n"].as_u64().unwrap_or(10).clamp(1, 30) as usize;
            let res = screener::run_screen(
                state,
                uid,
                market,
                preset,
                universe,
                custom.as_deref(),
                None,
                true,
                false,
                top_n,
            )
            .await
            .map_err(|e| (-32000, e.message, None))?;
            Ok(res)
        }

        "run_backtest" | "audit_strategy_risk" => {
            require_scope("read")?;
            let market = Market::parse(args["market"].as_str().unwrap_or(""))
                .map_err(|e| (-32602, e.message, None))?;
            let symbol = parse_valid_symbol(args["symbol"].as_str())?;
            let sid = args["strategy"].as_str().unwrap_or("");
            let spec = get_spec(sid).ok_or_else(|| (-32602, format!("알 수 없는 전략: {sid}"), None))?;
            let period = args["period"].as_str().unwrap_or("3y");
            let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
            let risk = RiskRules::from_value(args.get("risk")).map_err(|e| (-32602, e, None))?;
            let strat_probe = (spec.build)(&params).map_err(|e| (-32602, e, None))?;
            let warmup = strat_probe.warmup();
            let params_json = strat_probe.params_json();
            let (bars_res, def) = tokio::join!(
                load_bars_for_mcp(state, uid, market, &symbol, spec.timeframe, period, warmup),
                cost_defaults(state, uid, market),
            );
            let (bars, start) = bars_res.map_err(|e| (-32000, e.message, None))?;
            let capital = def["capital"].as_f64().unwrap_or(10_000_000.0);
            let costs = Costs {
                commission_pct: def["commission_pct"].as_f64().unwrap_or(0.015),
                tax_pct: def["tax_pct"].as_f64().unwrap_or(0.0),
                slippage_pct: def["slippage_pct"].as_f64().unwrap_or(0.05),
            };
            let is_audit_only = name == "audit_strategy_risk";
            let tf_str = spec.timeframe;
            // Offload CPU-heavy backtest simulation from the Tokio async worker thread
            let bt = tokio::task::spawn_blocking(move || -> Result<Value, String> {
                let mut strat = (spec.build)(&params)?;
                if is_audit_only {
                    let out = crate::quant::engine::run_backtest_for_arena(
                        &bars,
                        strat.as_mut(),
                        capital,
                        costs,
                        start,
                        true,
                        risk,
                        None,
                        "off",
                        None,
                    )?;
                    let audit = risk_audit::audit_backtest(&out.metrics, &out.benchmark, &out.trades, tf_str);
                    Ok(json!({
                        "metrics": out.metrics,
                        "benchmark": out.benchmark,
                        "risk_audit": audit,
                    }))
                } else {
                    let bt = run_backtest(&bars, strat.as_mut(), capital, costs, start, true, risk, None, "off")?;
                    let trades_slice = bt["trades"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
                    let audit = risk_audit::audit_backtest(&bt["metrics"], &bt["benchmark"], trades_slice, tf_str);
                    Ok(json!({
                        "metrics": bt["metrics"],
                        "benchmark": bt["benchmark"],
                        "risk_audit": audit,
                        "top_drawdowns": bt["tearsheet"]["top_drawdowns"],
                        "monthly_returns": bt["tearsheet"]["monthly_returns"],
                        "trades_count": trades_slice.len(),
                    }))
                }
            })
            .await
            .map_err(|e| (-32000, e.to_string(), None))?
            .map_err(|e| (-32000, e, None))?;

            if is_audit_only {
                Ok(json!({
                    "market": market.as_str(),
                    "symbol": symbol,
                    "strategy": spec.id,
                    "strategy_name": spec.name,
                    "metrics": bt["metrics"],
                    "benchmark": bt["benchmark"],
                    "risk_audit": bt["risk_audit"],
                }))
            } else {
                Ok(json!({
                    "market": market.as_str(),
                    "symbol": symbol,
                    "strategy": spec.id,
                    "strategy_name": spec.name,
                    "params": params_json,
                    "metrics": bt["metrics"],
                    "benchmark": bt["benchmark"],
                    "risk_audit": bt["risk_audit"],
                    "top_drawdowns": bt["top_drawdowns"],
                    "monthly_returns": bt["monthly_returns"],
                    "trades_count": bt["trades_count"],
                }))
            }
        }

        "run_strategy_arena" => {
            require_scope("read")?;
            let market = Market::parse(args["market"].as_str().unwrap_or(""))
                .map_err(|e| (-32602, e.message, None))?;
            let symbol = parse_valid_symbol(args["symbol"].as_str())?;
            let period = args["period"].as_str().unwrap_or("3y");
            let category = args["category"].as_str().unwrap_or("all");
            let sort_by = args["sort_by"].as_str().unwrap_or("sharpe").to_string();
            let specs = arena::filter_specs(category);
            let mut seen_tf: Vec<&'static str> = Vec::new();
            for sp in &specs {
                if !seen_tf.contains(&sp.timeframe) {
                    seen_tf.push(sp.timeframe);
                }
            }
            let (tf_results, def) = tokio::join!(
                join_all(seen_tf.into_iter().map(|tf| {
                    let sym_c = symbol.clone();
                    async move {
                        let loaded = load_bars_for_mcp(state, uid, market, &sym_c, tf, period, 0).await;
                        (tf, loaded)
                    }
                })),
                cost_defaults(state, uid, market),
            );
            let mut tf_data: HashMap<String, TimeframeData> = HashMap::new();
            for (tf, loaded) in tf_results {
                if let Ok((bars, start)) = loaded {
                    tf_data.insert(tf.to_string(), TimeframeData { bars, base_start: start });
                }
            }
            let capital = def["capital"].as_f64().unwrap_or(10_000_000.0);
            let costs = Costs {
                commission_pct: def["commission_pct"].as_f64().unwrap_or(0.015),
                tax_pct: def["tax_pct"].as_f64().unwrap_or(0.0),
                slippage_pct: def["slippage_pct"].as_f64().unwrap_or(0.05),
            };
            let res = tokio::task::spawn_blocking(move || {
                arena::run_arena(&tf_data, &specs, capital, costs, RiskRules::default(), None, "off", &sort_by)
            })
            .await
            .map_err(|e| (-32000, e.to_string(), None))?;
            Ok(res)
        }

        "run_portfolio_backtest" => {
            require_scope("read")?;
            let market = Market::parse(args["market"].as_str().unwrap_or(""))
                .map_err(|e| (-32602, e.message, None))?;
            let model_id = args["model"].as_str().unwrap_or("all_weather");
            let model = portfolio::get_model(model_id)
                .ok_or_else(|| (-32602, format!("알 수 없는 포트폴리오 모델: {model_id}"), None))?;
            let resolved = model.resolve(args.get("params")).map_err(|e| (-32602, e, None))?;
            let presets_val = (model.presets)();
            let assets = portfolio::validate_assets(market.as_str(), presets_val.get(market.as_str()), model)
                .map_err(|e| (-32602, e.message, None))?;
            let rebalance = args["rebalance"].as_str().unwrap_or(model.default_rebalance).to_string();
            let period = args["period"].as_str().unwrap_or("5y");
            let days_opt = period_days(period).ok_or_else(|| (-32602, "invalid_period".to_string(), None))?;
            let now = Utc::now().timestamp();
            let start_ts = days_opt.map(|d| now - d * 86400).unwrap_or(0);
            let warm = (model.warmup_fn)(&resolved);
            let fetch_from = days_opt.map(|_| start_ts - ((warm as f64 * 1.6 + 20.0) * 86400.0) as i64).unwrap_or(0);
            let syms: Vec<String> = assets.iter().map(|a| a.symbol.clone()).collect();
            let is_mock = market::provider_name(state, market) != "toss";
            let mut bars_by_sym = if !is_mock {
                screener_data::fetch_public_history_cached(Some(&state.ohlcv_cache), market.as_str(), &syms, period).await
            } else {
                HashMap::new()
            };
            let missing_syms: Vec<String> = syms
                .iter()
                .filter(|s| !bars_by_sym.contains_key(*s))
                .cloned()
                .collect();
            let (fallback_results, def) = tokio::join!(
                join_all(missing_syms.into_iter().map(|sym| async move {
                    let res = market::get_history(state, uid, market, &sym, Interval::D1, fetch_from).await;
                    (sym, res)
                })),
                cost_defaults(state, uid, market),
            );
            for (sym, res) in fallback_results {
                let cs = res.map_err(|e| (-32000, e.message, None))?;
                bars_by_sym.insert(sym, Bars::from_candles(&cs));
            }
            let capital = def["capital"].as_f64().unwrap_or(10_000_000.0);
            let costs = Costs {
                commission_pct: def["commission_pct"].as_f64().unwrap_or(0.015),
                tax_pct: def["tax_pct"].as_f64().unwrap_or(0.0),
                slippage_pct: def["slippage_pct"].as_f64().unwrap_or(0.05),
            };
            let mid = model.id;
            let assets_c = assets.clone();
            let res = tokio::task::spawn_blocking(move || {
                portfolio::run_portfolio_backtest(&bars_by_sym, mid, &assets_c, &resolved, &rebalance, 5.0, capital, costs, start_ts, false)
            })
            .await
            .map_err(|e| (-32000, e.to_string(), None))?
            .map_err(|e| (-32000, e.message, None))?;
            let audit = risk_audit::audit_portfolio(
                &res["metrics"],
                &res["benchmark"],
                res["rebalances"].as_array().map(|a| a.as_slice()).unwrap_or(&[]),
                res["equity"].as_array().map(|a| a.as_slice()).unwrap_or(&[]),
            );
            Ok(json!({
                "market": market.as_str(),
                "model": model.id,
                "metrics": res["metrics"],
                "benchmark": res["benchmark"],
                "current_weights": res["current_weights"],
                "risk_audit": audit,
            }))
        }

        "get_bots_overview" => {
            require_scope("read")?;
            let list: Vec<Value> = bots::list_for(state, uid).iter().map(bots::public).collect();
            let overview = analytics::build_overview(state, uid);
            Ok(json!({
                "count": list.len(),
                "bots": list,
                "overview": overview,
            }))
        }

        "get_bot_detail" => {
            require_scope("read")?;
            let bot_id = args["bot_id"].as_str().unwrap_or("").trim();
            if bot_id.is_empty() {
                return Err((-32602, "bot_id가 필요합니다".to_string(), None));
            }
            // bots::get enforces user_id ownership strictly
            let bot = bots::get(state, uid, bot_id)
                .map_err(|e| (-32004, e.message, Some(json!({ "error": e.code }))))?;
            Ok(json!({ "bot": bots::public(&bot) }))
        }

        "get_watchlist_and_regimes" => {
            require_scope("read")?;
            let wl = state
                .store
                .get("watchlists", uid)
                .and_then(|r| r.get("items").cloned())
                .unwrap_or_else(|| json!([]));
            let (kr, us) = tokio::join!(
                market_timing::current_regime_snapshot(state, uid, "KR", None, 20, 60, None),
                market_timing::current_regime_snapshot(state, uid, "US", None, 20, 60, None),
            );
            Ok(json!({
                "watchlist": wl,
                "regimes": { "KR": kr, "US": us },
            }))
        }

        "create_paper_bot" => {
            require_scope("paper")?;
            if let Some(req_mode) = args.get("mode").and_then(|v| v.as_str()) {
                if req_mode != "paper" {
                    return Err((
                        -32003,
                        "보안 원칙상 MCP에서는 모의투자(paper) 봇만 생성할 수 있습니다. 실거래 전환은 웹 앱에서 OTP 인증으로 직접 수행하세요.".to_string(),
                        Some(json!({ "error": "live_trading_forbidden_via_mcp" })),
                    ));
                }
            }
            let mut body = args.clone();
            if let Some(obj) = body.as_object_mut() {
                // Unconditionally enforce safe defaults: paper mode, disabled on creation
                obj.insert("mode".to_string(), json!("paper"));
                obj.insert("enabled".to_string(), json!(false));
            }
            let mut rec = bots::create(state, uid, &body)
                .map_err(|e| (-32602, e.message, Some(json!({ "error": e.code }))))?;
            // Double-enforce invariants after creation
            rec["mode"] = json!("paper");
            rec["enabled"] = json!(false);
            let mut saved = bots::save(state, &mut rec);
            if crate::autotrade::executor::is_multi_daytrade(&saved) {
                multi_daytrade::initialize_candidates(state, &mut saved).await;
            }
            bots::log(
                state,
                &saved,
                "config",
                &format!("MCP 토큰({})으로 모의투자 봇이 생성되었습니다 (꺼짐 상태)", tok.label),
                "info",
                None,
            )
            .await;
            Ok(json!({
                "created": true,
                "safety_note": "모의(paper) 모드·꺼짐 상태로 안전하게 생성되었습니다.",
                "bot": bots::public(&saved),
            }))
        }

        "propose_semi_auto_order" => {
            require_scope("semi_propose")?;
            if let Some(u) = crate::users::repository::get_user(state, uid) {
                if u.get("autotrade_halted").and_then(|v| v.as_bool()).unwrap_or(false) {
                    return Err((
                        -32003,
                        "비상 전체 중지(글로벌 잠금) 상태에서는 반자동 주문 제안을 등록할 수 없습니다".to_string(),
                        Some(json!({ "error": "autotrade_halted" })),
                    ));
                }
            }
            let bot_id = args["bot_id"].as_str().unwrap_or("").trim();
            let symbol = parse_valid_symbol(args["symbol"].as_str())?;
            let side = args["side"].as_str().unwrap_or("").trim().to_uppercase();
            let qty = args["qty"].as_i64().unwrap_or(0);
            let kind = args["kind"].as_str().unwrap_or("market").to_lowercase();
            let level = args.get("level").and_then(|v| v.as_f64());
            let clean_reason = sanitize_reason(
                args.get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("MCP AI 에이전트 반자동 주문 제안"),
            );
            let reason = if clean_reason.is_empty() {
                "MCP AI 에이전트 반자동 주문 제안".to_string()
            } else {
                clean_reason
            };
            if bot_id.is_empty() || !(1..=1_000_000).contains(&qty) || !matches!(side.as_str(), "BUY" | "SELL") {
                return Err((-32602, "bot_id, symbol, side(BUY/SELL), qty(1~1,000,000)가 필요합니다".to_string(), None));
            }
            if !matches!(kind.as_str(), "market" | "limit") {
                return Err((-32602, "kind는 market 또는 limit만 허용됩니다".to_string(), None));
            }
            if kind == "limit" && level.is_none_or(|p| !p.is_finite() || p <= 0.0) {
                return Err((-32602, "지정가(limit) 제안에는 유효한 양수 level 가격이 필요합니다".to_string(), None));
            }
            // Tenant-isolated bot lookup
            let mut bot = bots::get(state, uid, bot_id)
                .map_err(|e| (-32004, e.message, Some(json!({ "error": e.code }))))?;
            if bot["mode"].as_str() != Some("semi") {
                return Err((
                    -32003,
                    "반자동 주문 제안은 반자동(semi) 모드의 봇에만 등록할 수 있습니다 (실거래 무인 자동 주문 금지)".to_string(),
                    Some(json!({ "error": "semi_mode_required" })),
                ));
            }
            // Prompt-injection guard: single-symbol bots must never receive proposals for an unrelated symbol
            let bot_kind = bots::bot_kind(&bot);
            if matches!(bot_kind, "single" | "dca" | "webhook") {
                let bound_sym = bot["symbol"].as_str().unwrap_or("").trim().to_uppercase();
                if !bound_sym.is_empty() && bound_sym != symbol {
                    return Err((
                        -32003,
                        format!("이 봇은 {bound_sym} 전용이므로 다른 종목({symbol}) 주문을 제안할 수 없습니다"),
                        Some(json!({ "error": "symbol_mismatch", "expected": bound_sym })),
                    ));
                }
            }
            let now = Utc::now();
            let today = now.date_naive().to_string();
            let approval_id = Uuid::new_v4().to_string();
            let order_text = format!(
                "[MCP 제안] {symbol} {} {qty}주 ({}) — {reason}",
                if side == "BUY" { "매수" } else { "매도" },
                if kind == "limit" { "지정가" } else { "시장가" }
            );
            let proposal = json!({
                "id": approval_id,
                "date": today,
                "created_at": now.to_rfc3339(),
                "expires_at": (now + Duration::hours(4)).to_rfc3339(),
                "source": "mcp",
                "reason": reason,
                "orders": [
                    {
                        "symbol": symbol,
                        "side": side,
                        "qty": qty,
                        "kind": kind,
                        "level": level,
                        "text": order_text,
                    }
                ],
            });
            bot["state"]["live"]["pending_approval"] = proposal.clone();
            bots::save(state, &mut bot);
            bots::log(
                state,
                &bot,
                "approval",
                &format!("✋ MCP({}): {order_text} — 사용자 OTP 승인 대기", tok.label),
                "info",
                None,
            )
            .await;
            Ok(json!({
                "staged": true,
                "requires_user_otp_approval": true,
                "proposal": proposal,
            }))
        }

        _ => Err((-32601, format!("알 수 없는 MCP 도구입니다: {name}"), None)),
    }
}

async fn mcp_jsonrpc(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Response {
    let auth_hdr = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let tok = match tokens::authenticate_bearer(&state, auth_hdr) {
        Ok(t) => t,
        Err(e) => {
            return (
                e.status,
                Json(json!({ "error": e.code, "message": e.message })),
            )
                .into_response();
        }
    };

    let Some(Json(req)) = body else {
        return (
            StatusCode::BAD_REQUEST,
            Json(rpc_err(Value::Null, -32700, "JSON-RPC 본문이 필요합니다", None)),
        )
            .into_response();
    };

    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let resp_json = match method {
        "initialize" => rpc_ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "mightytrade-mcp",
                    "version": state.app_version,
                },
                "instructions": "MightyTrade AI Quant Desk MCP Server. Read-only research, backtesting, Strategy Arena, 6-Gate risk audit, paper bot creation, and semi-auto order proposal staging are supported. Direct live order execution is strictly forbidden.",
            }),
        ),
        "notifications/initialized" => {
            return StatusCode::ACCEPTED.into_response();
        }
        "ping" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, json!({ "tools": tool_defs() })),
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match execute_tool(&state, &tok, tool_name, &tool_args).await {
                Ok(data) => {
                    let pretty = serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string());
                    rpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": pretty }],
                            "structuredContent": data,
                            "isError": false,
                        }),
                    )
                }
                Err((code, msg, data)) => rpc_err(id, code, msg, data),
            }
        }
        _ => rpc_err(id, -32601, format!("Method not found: {method}"), None),
    };

    (StatusCode::OK, Json(resp_json)).into_response()
}
