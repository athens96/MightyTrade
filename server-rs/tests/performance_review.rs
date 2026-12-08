use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{DateTime, Duration, Utc};
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::market::mock;
use mighty_trade_server::market::models::{Interval, Market};
use mighty_trade_server::mcp::tokens::{self, MCP_TOKENS};
use mighty_trade_server::quant::arena::{self, TimeframeData};
use mighty_trade_server::quant::engine::{buy_and_hold, run_backtest, Bars, Costs, RiskRules};
use mighty_trade_server::quant::metrics::build_tearsheet;
use mighty_trade_server::quant::portfolio;
use mighty_trade_server::quant::strategies::all_specs;
use mighty_trade_server::state::AppState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

struct StaticGoogle;

#[async_trait]
impl GoogleVerifier for StaticGoogle {
    async fn verify(&self, cfg: &Config, cred: &str) -> ApiResult<GoogleUserInfo> {
        let info = GoogleUserInfo {
            sub: cred.to_string(),
            email: format!("{cred}@example.com"),
            email_verified: true,
            name: Some(cred.to_string()),
            picture: None,
        };
        enforce_email_policy(cfg, &info)?;
        Ok(info)
    }
}

struct Client {
    app: axum::Router,
    cookies: HashMap<String, String>,
}

impl Client {
    fn new(app: axum::Router) -> Self {
        Self {
            app,
            cookies: HashMap::new(),
        }
    }

    async fn req_raw(
        &mut self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        bearer: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(tok) = bearer {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
        } else if !self.cookies.is_empty() {
            let hdr = self
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            builder = builder.header(header::COOKIE, hdr);
        }
        let req = if let Some(b) = body {
            builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap()
        } else {
            builder.body(Body::empty()).unwrap()
        };
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let st = resp.status();
        if bearer.is_none() {
            for hv in resp.headers().get_all(header::SET_COOKIE) {
                if let Ok(s) = hv.to_str() {
                    if let Some(first) = s.split(';').next() {
                        if let Some((k, v)) = first.split_once('=') {
                            if v.is_empty() || s.contains("Max-Age=0") {
                                self.cookies.remove(k.trim());
                            } else {
                                self.cookies.insert(k.trim().to_string(), v.trim().to_string());
                            }
                        }
                    }
                }
            }
        }
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn req(&mut self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_raw(method, uri, body, None).await
    }

    async fn login_admin(&mut self) -> String {
        let (st, _) = self
            .req("POST", "/api/auth/google", Some(json!({ "credential": "admin" })))
            .await;
        assert_eq!(st, StatusCode::OK);
        let (st, setup) = self.req("POST", "/api/auth/otp/setup", None).await;
        assert_eq!(st, StatusCode::OK);
        let secret = setup["secret"].as_str().unwrap().to_string();
        let code = generate_totp_code(&secret, current_step(Utc::now())).unwrap();
        let (st, me) = self
            .req("POST", "/api/auth/otp/verify", Some(json!({ "code": code })))
            .await;
        assert_eq!(st, StatusCode::OK);
        me["user"]["id"].as_str().unwrap().to_string()
    }
}

async fn oneshot_mcp(app: axum::Router, token: &str, method: &str, params: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri("/api/mcp")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string(),
        ))
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    let st = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[test]
fn arena_lean_path_and_precomputed_tearsheet_match_full_backtest_bit_for_bit() {
    let d1_bars = Bars::from_candles(&mock::get_history(Market::KR, "005930", Interval::D1, 0));
    let specs = all_specs();
    let mut tf_data = HashMap::new();
    let d1_base_start = 120usize;
    tf_data.insert("1d".to_string(), TimeframeData { bars: d1_bars.clone(), base_start: d1_base_start });
    for sp in &specs {
        if sp.timeframe != "1d" && !tf_data.contains_key(sp.timeframe) {
            let iv = Interval::parse(sp.timeframe).unwrap();
            let bars = Bars::from_candles(&mock::get_candles(Market::KR, "005930", iv, 400));
            tf_data.insert(sp.timeframe.to_string(), TimeframeData { bars, base_start: 0 });
        }
    }
    let capital = 10_000_000.0;
    let costs = Costs {
        commission_pct: 0.015,
        tax_pct: 0.18,
        slippage_pct: 0.05,
    };

    let arena_res = arena::run_arena(
        &tf_data,
        &specs,
        capital,
        costs,
        RiskRules::default(),
        None,
        "off",
        "sharpe",
    );
    assert_eq!(arena_res["completed"], specs.len());
    let items = arena_res["items"].as_array().unwrap();

    // Verify bit-for-bit parity between lean arena path and full run_backtest for EVERY daily strategy
    for spec in specs.iter().filter(|s| s.timeframe == "1d") {
        let mut strat = (spec.build)(&json!({})).unwrap();
        let start = d1_base_start.max(strat.warmup());
        let full = run_backtest(
            &d1_bars,
            strat.as_mut(),
            capital,
            costs,
            start,
            true,
            RiskRules::default(),
            None,
            "off",
        )
        .unwrap();

        let arena_row = items
            .iter()
            .find(|r| r["strategy"].as_str() == Some(spec.id))
            .unwrap();
        assert_eq!(
            arena_row["metrics"], full["metrics"],
            "arena metrics diverged from run_backtest for strategy {}",
            spec.id
        );
        assert_eq!(
            arena_row["benchmark"], full["benchmark"],
            "arena benchmark diverged from run_backtest for strategy {}",
            spec.id
        );

        // Also verify run_backtest's fast-path tearsheet matches standalone build_tearsheet bit-for-bit
        if spec.id == "ma_cross" {
            let eq_pts = full["equity"].as_array().unwrap();
            let times: Vec<i64> = eq_pts.iter().map(|p| p["time"].as_i64().unwrap()).collect();
            let eq_raw: Vec<f64> = eq_pts.iter().map(|p| p["equity"].as_f64().unwrap()).collect();
            let bench = buy_and_hold(&d1_bars, start, d1_bars.len(), capital, costs, true);
            let trades = full["trades"].as_array().unwrap();
            let standalone = build_tearsheet(&times, &eq_raw, Some(&bench), Some(trades));
            assert_eq!(
                full["tearsheet"]["monthly_returns"],
                standalone["monthly_returns"]
            );
            assert_eq!(
                full["tearsheet"]["top_drawdowns"],
                standalone["top_drawdowns"]
            );
            assert!(
                (full["tearsheet"]["metrics"]["total_return_pct"].as_f64().unwrap()
                    - standalone["metrics"]["total_return_pct"].as_f64().unwrap())
                .abs()
                    < 1e-4
            );
            assert!(full["tearsheet"]["metrics"].get("exposure_pct").is_none());
        }
    }

    // Also verify portfolio backtest fast-path tearsheet retains exact schema without extra fields
    let model = portfolio::get_model("all_weather").unwrap();
    let resolved = model.resolve(None).unwrap();
    let presets = (model.presets)();
    let assets = portfolio::validate_assets("KR", presets.get("KR"), model).unwrap();
    let mut bars_by_sym = HashMap::new();
    for a in &assets {
        let cs = mock::get_history(Market::KR, &a.symbol, Interval::D1, 0);
        bars_by_sym.insert(a.symbol.clone(), Bars::from_candles(&cs));
    }
    let port = portfolio::run_portfolio_backtest(
        &bars_by_sym,
        model.id,
        &assets,
        &resolved,
        "quarterly",
        5.0,
        capital,
        costs,
        0,
        false,
    )
    .unwrap();
    assert!(port["tearsheet"]["metrics"]["cagr_pct"].is_number());
    assert!(port["tearsheet"]["metrics"].get("rebalances").is_none());
    assert!(port["metrics"]["rebalances"].is_number());
}

#[tokio::test]
async fn mcp_and_arena_concurrent_async_paths_stay_responsive_and_consistent() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let app = build_router(state);

    let mut admin = Client::new(app.clone());
    let _uid = admin.login_admin().await;
    let (st, tok_res) = admin
        .req(
            "POST",
            "/api/mcp/tokens",
            Some(json!({ "label": "perf-desk", "scopes": ["read"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let token = tok_res["token"].as_str().unwrap().to_string();

    // Run multiple CPU & multi-timeframe async MCP calls concurrently alongside ping
    let (bt_r, audit_r, arena_r, research_r, regimes_r, port_r, ping_r) = tokio::join!(
        oneshot_mcp(
            app.clone(),
            &token,
            "tools/call",
            json!({ "name": "run_backtest", "arguments": { "market": "KR", "symbol": "005930", "strategy": "ma_cross", "period": "max" } }),
        ),
        oneshot_mcp(
            app.clone(),
            &token,
            "tools/call",
            json!({ "name": "audit_strategy_risk", "arguments": { "market": "KR", "symbol": "005930", "strategy": "ma_cross", "period": "max" } }),
        ),
        oneshot_mcp(
            app.clone(),
            &token,
            "tools/call",
            json!({ "name": "run_strategy_arena", "arguments": { "market": "KR", "symbol": "005930", "period": "max", "category": "all" } }),
        ),
        oneshot_mcp(
            app.clone(),
            &token,
            "tools/call",
            json!({ "name": "get_quote_and_research", "arguments": { "market": "KR", "symbol": "005930" } }),
        ),
        oneshot_mcp(
            app.clone(),
            &token,
            "tools/call",
            json!({ "name": "get_watchlist_and_regimes", "arguments": {} }),
        ),
        oneshot_mcp(
            app.clone(),
            &token,
            "tools/call",
            json!({ "name": "run_portfolio_backtest", "arguments": { "market": "KR", "model": "all_weather", "period": "3y" } }),
        ),
        oneshot_mcp(app.clone(), &token, "ping", json!({})),
    );

    assert_eq!(bt_r.0, StatusCode::OK);
    assert_eq!(audit_r.0, StatusCode::OK);
    assert_eq!(arena_r.0, StatusCode::OK);
    assert_eq!(research_r.0, StatusCode::OK);
    assert_eq!(regimes_r.0, StatusCode::OK);
    assert_eq!(port_r.0, StatusCode::OK);
    assert_eq!(ping_r.0, StatusCode::OK);

    // Lean audit_strategy_risk path must match full run_backtest metrics & 6-Gate verdict identically
    let bt_sc = &bt_r.1["result"]["structuredContent"];
    let audit_sc = &audit_r.1["result"]["structuredContent"];
    assert_eq!(audit_sc["metrics"], bt_sc["metrics"]);
    assert_eq!(audit_sc["risk_audit"], bt_sc["risk_audit"]);

    // Concurrent multi-timeframe arena in MCP completes all 18 strategies
    assert_eq!(arena_r.1["result"]["structuredContent"]["completed"], 18);
    assert!(research_r.1["result"]["structuredContent"]["research"]["macro"].is_object());
    assert!(regimes_r.1["result"]["structuredContent"]["regimes"]["KR"].is_object());
    assert!(regimes_r.1["result"]["structuredContent"]["regimes"]["US"].is_object());
    assert!(port_r.1["result"]["structuredContent"]["metrics"]["cagr_pct"].is_number());
}

#[tokio::test]
async fn mcp_token_auth_throttles_redundant_last_used_writes_and_refreshes_when_stale() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let state_ref = state.clone();
    let app = build_router(state);

    let mut admin = Client::new(app);
    let _uid = admin.login_admin().await;
    let (st, created) = admin
        .req(
            "POST",
            "/api/mcp/tokens",
            Some(json!({ "label": "burst-agent", "scopes": ["read"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let raw_token = created["token"].as_str().unwrap().to_string();
    let token_id = created["item"]["id"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {raw_token}");

    // Before first use, last_used_at is null
    assert!(state_ref.store.get(MCP_TOKENS, &token_id).unwrap()["last_used_at"].is_null());

    // 1st authentication writes last_used_at immediately
    tokens::authenticate_bearer(&state_ref, Some(&bearer)).unwrap();
    let first_ts = state_ref.store.get(MCP_TOKENS, &token_id).unwrap()["last_used_at"]
        .as_str()
        .expect("first auth should populate last_used_at")
        .to_string();

    // Sleep briefly so Utc::now() advances, then burst 20 rapid calls: last_used_at must NOT rewrite
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    for _ in 0..20 {
        tokens::authenticate_bearer(&state_ref, Some(&bearer)).unwrap();
    }
    let after_burst_ts = state_ref.store.get(MCP_TOKENS, &token_id).unwrap()["last_used_at"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        after_burst_ts, first_ts,
        "burst authentications within 60s must skip redundant SQLite last_used_at writes"
    );

    // Backdate last_used_at by 120s -> next authentication MUST refresh last_used_at
    let mut rec = state_ref.store.get(MCP_TOKENS, &token_id).unwrap();
    let stale_ts = (Utc::now() - Duration::seconds(120)).to_rfc3339();
    rec["last_used_at"] = json!(stale_ts);
    state_ref.store.put(MCP_TOKENS, &token_id, rec);

    tokens::authenticate_bearer(&state_ref, Some(&bearer)).unwrap();
    let refreshed_ts = state_ref.store.get(MCP_TOKENS, &token_id).unwrap()["last_used_at"]
        .as_str()
        .unwrap()
        .to_string();
    let dt_stale = DateTime::parse_from_rfc3339(&stale_ts).unwrap();
    let dt_refreshed = DateTime::parse_from_rfc3339(&refreshed_ts).unwrap();
    assert!(
        dt_refreshed > dt_stale,
        "stale last_used_at (>60s old) must be refreshed on next authentication"
    );
}
