use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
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

    async fn login_admin(&mut self) {
        let (st, _) = self
            .req("POST", "/api/auth/google", Some(json!({ "credential": "admin" })))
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

#[tokio::test]
async fn strategy_arena_runs_all_18_strategies_in_parallel_and_matches_single_backtest() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let mut c = Client::new(build_router(state));
    c.login_admin().await;

    // 1. Run full arena across all 18 strategies (period=max ensures identical mock history length)
    let (st, arena) = c
        .req(
            "POST",
            "/api/quant/arena",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "period": "max",
                "category": "all",
                "sort_by": "sharpe",
                "capital": 10000000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "arena failed: {arena}");
    assert_eq!(arena["total"], 18);
    assert_eq!(arena["completed"], 18);
    assert_eq!(arena["failed_runs"], 0);

    let items = arena["items"].as_array().unwrap();
    assert_eq!(items.len(), 18);

    // Every completed item has 6-Gate audit grade + curve + ranks 1..=18
    for (idx, row) in items.iter().enumerate() {
        assert_eq!(row["rank"], idx + 1);
        assert!(row["error"].is_null());
        assert!(row["metrics"]["total_return_pct"].is_number());
        let grade = row["risk_audit"]["grade"].as_str().unwrap();
        assert!(matches!(grade, "KEEP" | "CAUTION" | "KILL"));
        assert!(!row["curve"].as_array().unwrap().is_empty());
    }

    // Verify sorting by sharpe descending (ignoring null sharpes at bottom)
    let sharpes: Vec<f64> = items
        .iter()
        .filter_map(|r| r["metrics"]["sharpe"].as_f64())
        .collect();
    for pair in sharpes.windows(2) {
        assert!(
            pair[0] >= pair[1] - 1e-9,
            "arena rows must be sorted by sharpe desc: {} < {}",
            pair[0],
            pair[1]
        );
    }

    // Verify summary counts match total
    let keep = arena["summary"]["keep"].as_u64().unwrap();
    let caution = arena["summary"]["caution"].as_u64().unwrap();
    let kill = arena["summary"]["kill"].as_u64().unwrap();
    assert_eq!(keep + caution + kill, 18);

    // 2. Bit-for-bit parity check: compare ma_cross from arena vs direct POST /api/quant/backtest
    let (st, single) = c
        .req(
            "POST",
            "/api/quant/backtest",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "period": "max",
                "capital": 10000000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let arena_ma = items.iter().find(|r| r["strategy"] == "ma_cross").unwrap();
    let diff = (arena_ma["metrics"]["total_return_pct"].as_f64().unwrap()
        - single["metrics"]["total_return_pct"].as_f64().unwrap())
    .abs();
    assert!(diff < 1e-6, "arena ma_cross return mismatch vs backtest: {diff}");

    // 3. Category filter works ("swing" = 10 strategies)
    let (st, swing_only) = c
        .req(
            "POST",
            "/api/quant/arena",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "period": "3y",
                "category": "swing",
                "sort_by": "total_return_pct",
                "capital": 10000000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(swing_only["total"], 10);
    for row in swing_only["items"].as_array().unwrap() {
        assert_eq!(row["category"], "swing");
    }
}
