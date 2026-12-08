use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{NaiveDate, Utc};
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::quant::metrics::{
    benchmark_relative, build_tearsheet, monthly_returns, performance, rolling_stats, top_drawdowns,
};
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

    async fn req(&mut self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if !self.cookies.is_empty() {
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
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn login(&mut self, user: &str) {
        let (st, _) = self
            .req("POST", "/api/auth/google", Some(json!({ "credential": user })))
            .await;
        assert_eq!(st, StatusCode::OK);
        let (st, setup) = self.req("POST", "/api/auth/otp/setup", None).await;
        assert_eq!(st, StatusCode::OK);
        let secret = setup["secret"].as_str().unwrap().to_string();
        let code = generate_totp_code(&secret, current_step(Utc::now())).unwrap();
        let (st, _) = self
            .req("POST", "/api/auth/otp/verify", Some(json!({ "code": code })))
            .await;
        assert_eq!(st, StatusCode::OK);
    }
}

fn ts(y: i32, m: u32, d: u32) -> i64 {
    NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp()
}

#[test]
fn quantstats_risk_and_benchmark_metrics_are_accurate() {
    let n = 120usize;
    let base = ts(2024, 1, 2);
    let times: Vec<i64> = (0..n).map(|i| base + (i as i64) * 86400).collect();

    // Benchmark oscillates +/- 2% with slight drift; strategy has higher upside & half the downside
    let mut bench = Vec::with_capacity(n);
    let mut strat = Vec::with_capacity(n);
    bench.push(100.0);
    strat.push(100.0);
    for i in 1..n {
        let b_ret = if i % 7 == 0 {
            -0.035
        } else if i % 3 == 0 {
            -0.012
        } else {
            0.011
        };
        let s_ret = if b_ret > 0.0 {
            b_ret * 1.25 + 0.0008
        } else {
            b_ret * 0.45
        };
        bench.push(bench[i - 1] * (1.0 + b_ret));
        strat.push(strat[i - 1] * (1.0 + s_ret));
    }

    let m = performance(&times, &strat);
    let var95 = m["var_95_pct"].as_f64().unwrap();
    let cvar95 = m["cvar_95_pct"].as_f64().unwrap();
    let tail = m["tail_ratio"].as_f64().unwrap();
    let ulcer = m["ulcer_index"].as_f64().unwrap();
    let kelly = m["kelly_pct"].as_f64().unwrap();

    assert!(var95 < 0.0, "VaR(95%) should be negative on losing days: {var95}");
    assert!(cvar95 <= var95 + 1e-9, "CVaR ({cvar95}) must be <= VaR ({var95})");
    assert!(tail > 0.5, "Tail ratio should be positive and meaningful: {tail}");
    assert!(ulcer >= 0.0 && ulcer.is_finite(), "Ulcer index should be >= 0: {ulcer}");
    assert!(kelly > 0.0 && kelly <= 100.0, "Kelly should be positive for winning strategy: {kelly}");

    // Benchmark relative: strategy vs identical benchmark must have beta=1, alpha~0, up/down capture=100%
    let self_rel = benchmark_relative(&times, &bench, &bench);
    assert!((self_rel["beta"].as_f64().unwrap() - 1.0).abs() < 1e-6);
    assert!(self_rel["alpha_pct"].as_f64().unwrap().abs() < 1e-6);
    assert!((self_rel["up_capture_pct"].as_f64().unwrap() - 100.0).abs() < 1e-6);
    assert!((self_rel["down_capture_pct"].as_f64().unwrap() - 100.0).abs() < 1e-6);

    // Strategy vs benchmark: alpha > 0, up capture > 100%, down capture < 60%
    let rel = benchmark_relative(&times, &strat, &bench);
    assert!(rel["alpha_pct"].as_f64().unwrap() > 0.0);
    assert!(rel["up_capture_pct"].as_f64().unwrap() > 110.0);
    assert!(rel["down_capture_pct"].as_f64().unwrap() < 60.0);
}

#[test]
fn monthly_heatmap_top_drawdowns_and_rolling_stats_work() {
    // 2024 Jan..Jun with two distinct drawdowns (one -20% recovered, one -10% ongoing)
    let points = vec![
        (ts(2024, 1, 2), 100.0),
        (ts(2024, 1, 31), 110.0),  // Jan: +10%
        (ts(2024, 2, 15), 88.0),   // -20% from 110 peak
        (ts(2024, 2, 29), 99.0),   // Feb: -10% vs 110
        (ts(2024, 3, 29), 110.0),  // Recovered to 110; Mar: +11.11%
        (ts(2024, 4, 30), 120.0),  // New peak; Apr: +9.09%
        (ts(2024, 5, 15), 108.0),  // -10% ongoing
        (ts(2024, 5, 31), 114.0),  // May: -5% vs 120
    ];
    let times: Vec<i64> = points.iter().map(|p| p.0).collect();
    let equity: Vec<f64> = points.iter().map(|p| p.1).collect();

    let mr = monthly_returns(&times, &equity);
    let years = mr["years"].as_array().unwrap();
    assert_eq!(years.len(), 1);
    assert_eq!(years[0]["year"], 2024);
    assert!((years[0]["months"][0].as_f64().unwrap() - 10.0).abs() < 0.05);
    assert!((years[0]["months"][1].as_f64().unwrap() - (-10.0)).abs() < 0.05);
    assert!((years[0]["ytd_pct"].as_f64().unwrap() - 14.0).abs() < 0.05);
    assert_eq!(mr["total_months"], 5);
    assert_eq!(mr["positive_months"], 3);

    let dds = top_drawdowns(&times, &equity, 5);
    assert_eq!(dds.len(), 2);
    assert_eq!(dds[0]["rank"], 1);
    assert!((dds[0]["depth_pct"].as_f64().unwrap() - (-20.0)).abs() < 0.05);
    assert_eq!(dds[0]["recovered"], true);
    assert_eq!(dds[0]["start_date"], "2024-01-31");
    assert_eq!(dds[0]["valley_date"], "2024-02-15");
    assert_eq!(dds[0]["recovery_date"], "2024-03-29");

    assert_eq!(dds[1]["rank"], 2);
    assert!((dds[1]["depth_pct"].as_f64().unwrap() - (-10.0)).abs() < 0.05);
    assert_eq!(dds[1]["recovered"], false);
    assert!(dds[1]["recovery_date"].is_null());

    let roll = rolling_stats(&times, &equity, Some(3));
    assert_eq!(roll["window"], 3);
    assert!(!roll["series"].as_array().unwrap().is_empty());

    let sheet = build_tearsheet(&times, &equity, None, None);
    assert!(sheet["monthly_returns"]["years"].is_array());
    assert_eq!(sheet["top_drawdowns"].as_array().unwrap().len(), 2);
    assert!(!sheet["underwater"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn backtest_and_bot_tearsheet_endpoints_return_full_report() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let mut c = Client::new(build_router(state));
    c.login("admin").await;

    // 1. Backtest endpoint includes QuantStats tearsheet & benchmark-relative metrics
    let (st, bt) = c
        .req(
            "POST",
            "/api/quant/backtest",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "period": "3y",
                "capital": 10000000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "backtest failed: {bt}");
    assert!(bt["tearsheet"].is_object());
    assert!(bt["metrics"]["var_95_pct"].is_number());
    assert!(bt["metrics"]["cvar_95_pct"].is_number());
    assert!(bt["metrics"]["ulcer_index"].is_number());
    assert!(bt["metrics"]["beta"].is_number());
    assert!(bt["tearsheet"]["monthly_returns"]["years"].as_array().unwrap().len() >= 1);
    assert!(!bt["tearsheet"]["underwater"].as_array().unwrap().is_empty());

    // 2. Standalone POST /api/quant/tearsheet endpoint
    let (st, ts_resp) = c
        .req(
            "POST",
            "/api/quant/tearsheet",
            Some(json!({
                "equity": [
                    { "date": "2024-01-02", "value": 10000000.0, "benchmark": 10000000.0 },
                    { "date": "2024-01-31", "value": 10500000.0, "benchmark": 10200000.0 },
                    { "date": "2024-02-28", "value": 10100000.0, "benchmark": 9800000.0 },
                    { "date": "2024-03-29", "value": 10900000.0, "benchmark": 10400000.0 }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "tearsheet endpoint failed: {ts_resp}");
    assert!(ts_resp["metrics"]["var_95_pct"].is_number());
    assert!(ts_resp["metrics"]["alpha_pct"].is_number());
    assert_eq!(ts_resp["top_drawdowns"].as_array().unwrap().len(), 1);

    // 3. Bot tearsheet endpoint works cleanly
    let (st, created) = c
        .req(
            "POST",
            "/api/autotrade/bots",
            Some(json!({
                "kind": "single",
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "capital": 10000000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create bot failed: {created}");
    let bot_id = created["bot"]["id"].as_str().unwrap();
    let (st, bot_ts) = c
        .req("GET", &format!("/api/autotrade/bots/{bot_id}/tearsheet?funding=virtual"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "bot tearsheet failed: {bot_ts}");
    assert_eq!(bot_ts["bot_id"], bot_id);
    assert_eq!(bot_ts["funding"], "virtual");
    assert!(bot_ts["tearsheet"].is_object());
}
