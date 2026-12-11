use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::integrations::toss::TossHttpOverride;
use mighty_trade_server::state::AppState;
use mighty_trade_server::users::credentials::{self, LlmProvider};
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

    async fn login_as(&mut self, user_tag: &str) -> String {
        let (st, _) = self
            .req("POST", "/api/auth/google", Some(json!({ "credential": user_tag })))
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
        let (st, me) = self.req("GET", "/api/auth/me", None).await;
        assert_eq!(st, StatusCode::OK);
        me["user"]["id"].as_str().unwrap().to_string()
    }
}

struct FakeToss;

#[async_trait]
impl TossHttpOverride for FakeToss {
    async fn request(
        &self,
        method: &str,
        path: &str,
        _params: Option<&HashMap<String, String>>,
        _json_body: Option<&Value>,
        _account_seq: Option<i64>,
    ) -> ApiResult<Option<Value>> {
        let now = Utc::now();
        let today = now.date_naive().to_string();
        let st_iso = (now - Duration::hours(1)).to_rfc3339();
        let en_iso = (now + Duration::hours(4)).to_rfc3339();
        match (method, path) {
            ("GET", "/api/v1/market-calendar/KR") | ("GET", "/api/v1/market-calendar/US") => {
                Ok(Some(json!({
                    "today": {
                        "date": today,
                        "integrated": {
                            "regularMarket": { "startTime": st_iso, "endTime": en_iso }
                        }
                    }
                })))
            }
            _ => Ok(Some(json!({}))),
        }
    }
}

fn setup_test_app() -> (tempfile::TempDir, AppState, axum::Router) {
    let dir = tempfile::TempDir::new().unwrap();
    let mut cfg = Config::test_default(dir.path().to_path_buf());
    cfg.admin_emails = vec![
        "admin@example.com".to_string(),
        "alice@example.com".to_string(),
        "bob@example.com".to_string(),
    ];
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    state.toss_override = Some(Arc::new(FakeToss));
    let app = build_router(state.clone());
    (dir, state, app)
}

#[tokio::test]
async fn byok_llm_keys_are_encrypted_at_rest_masked_on_read_and_deletable() {
    let (_dir, state, app) = setup_test_app();
    let mut c = Client::new(app);
    let uid = c.login_as("admin").await;

    let openai_secret = "sk-proj-super-secret-openai-token-987654";
    let gemini_secret = "AIzaSySuperSecretGeminiKey1234567890";

    // Initially unconfigured
    let (st, v0) = c.req("GET", "/api/users/me/llm", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v0["configured"], json!(false));

    // Save OpenAI key
    let (st, v1) = c
        .req(
            "PUT",
            "/api/users/me/llm",
            Some(json!({
                "provider": "openai",
                "api_key": openai_secret,
                "model": "gpt-4o-mini",
                "set_active": true,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v1["configured"], json!(true));
    assert_eq!(v1["active_provider"], json!("openai"));
    assert!(!v1.to_string().contains(openai_secret), "plaintext key must never leak in API response");

    // Save Gemini key and make it active
    let (st, v2) = c
        .req(
            "PUT",
            "/api/users/me/llm",
            Some(json!({
                "provider": "gemini",
                "api_key": gemini_secret,
                "model": "gemini-2.0-flash",
                "set_active": true,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v2["active_provider"], json!("gemini"));
    assert!(!v2.to_string().contains(gemini_secret));

    // Verify raw store does NOT store plaintext keys
    let raw = state.store.get("broker_credentials", &uid).unwrap();
    let raw_str = raw.to_string();
    assert!(!raw_str.contains(openai_secret), "OpenAI key must be encrypted at rest");
    assert!(!raw_str.contains(gemini_secret), "Gemini key must be encrypted at rest");

    // Verify runtime decryption recovers exact secrets
    let rt_openai = credentials::get_llm(&state, &uid, Some(LlmProvider::OpenAi)).unwrap();
    assert_eq!(rt_openai.api_key, openai_secret);
    assert_eq!(rt_openai.model, "gpt-4o-mini");

    let rt_active = credentials::get_llm(&state, &uid, None).unwrap();
    assert_eq!(rt_active.provider, LlmProvider::Gemini);
    assert_eq!(rt_active.api_key, gemini_secret);

    // Delete Gemini -> active_provider cleanly falls back to OpenAI
    let (st, v3) = c.req("DELETE", "/api/users/me/llm?provider=gemini", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v3["configured"], json!(true));
    assert_eq!(v3["active_provider"], json!("openai"));

    // Delete all LLM keys
    let (st, v4) = c.req("DELETE", "/api/users/me/llm", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v4["configured"], json!(false));
    assert!(credentials::get_llm(&state, &uid, None).is_none());
}

#[tokio::test]
async fn ai_committee_diagnose_returns_four_analysts_debate_verdict_and_caches() {
    let (_dir, _state, app) = setup_test_app();
    let mut c = Client::new(app);
    let _uid = c.login_as("admin").await;

    // 1. Standard diagnosis (quant fallback, zero cost, deterministic structure)
    let (st, r1) = c
        .req(
            "POST",
            "/api/ai/committee/diagnose",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "mode": "quant",
                "force_refresh": true,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "diagnose failed: {r1}");
    assert_eq!(r1["symbol"], json!("005930"));
    assert_eq!(r1["cached"], json!(false));
    assert_eq!(r1["engine"], json!("quant_committee"));

    let analysts = r1["analysts"].as_array().unwrap();
    assert_eq!(analysts.len(), 4);
    let roles: Vec<&str> = analysts.iter().filter_map(|a| a["role"].as_str()).collect();
    assert_eq!(roles, vec!["technical", "fundamental", "news_macro", "risk"]);

    assert!(r1["debate"]["bull"]["points"].as_array().unwrap().len() >= 2);
    assert!(r1["debate"]["bear"]["points"].as_array().unwrap().len() >= 2);
    let action = r1["verdict"].as_str().unwrap();
    assert!(matches!(action, "BUY" | "HOLD" | "CAUTION" | "AVOID"));
    assert!(r1["safety_notice"].as_str().unwrap().contains("OTP"));

    // 2. Immediate repeat call hits 15-min TTL cache
    let (st, r2) = c
        .req(
            "POST",
            "/api/ai/committee/diagnose",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "mode": "quant",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r2["cached"], json!(true));

    // 3. Semi-auto order review context succeeds
    let (st, r3) = c
        .req(
            "POST",
            "/api/ai/committee/diagnose",
            Some(json!({
                "market": "US",
                "symbol": "AAPL",
                "mode": "quant",
                "order_context": {
                    "side": "BUY",
                    "qty": 5,
                    "price": 195.0,
                    "reason": "골든크로스 (20/60)"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "order context diagnose failed: {r3}");
    assert_eq!(r3["analysts"].as_array().unwrap().len(), 4);

    // 4. Invalid symbol rejected cleanly
    let (st, _) = c
        .req(
            "POST",
            "/api/ai/committee/diagnose",
            Some(json!({
                "market": "KR",
                "symbol": "BAD SYMBOL!!",
                "mode": "quant",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn custom_strategy_crud_tenant_isolation_backtest_and_bot_otp_safety() {
    let (_dir, state, app) = setup_test_app();
    let mut alice = Client::new(app.clone());
    let alice_id = alice.login_as("alice").await;
    credentials::save_toss(&state, &alice_id, "test_cid", "test_csec", None);
    let mut bob = Client::new(app);
    let _bob_id = bob.login_as("bob").await;

    // 1. Catalog & templates available
    let (st, cat) = alice.req("GET", "/api/quant/custom-strategies", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(cat["templates"].as_array().unwrap().len() >= 4);
    assert!(cat["operands"].as_array().unwrap().len() >= 15);
    assert_eq!(cat["operators"].as_array().unwrap().len(), 6);

    // 2. Alice creates a custom no-code strategy
    let def = json!({
        "name": "앨리스 RSI+이평 커스텀",
        "description": "RSI(10) < 48 이면 매수, RSI(10) > 55 이면 매도",
        "entry_logic": "and",
        "entry_rules": [
            {
                "left": { "kind": "rsi", "period": 10 },
                "op": "lt",
                "right": { "kind": "const", "value": 48 }
            }
        ],
        "exit_logic": "or",
        "exit_rules": [
            {
                "left": { "kind": "rsi", "period": 10 },
                "op": "gt",
                "right": { "kind": "const", "value": 55 }
            }
        ]
    });
    let (st, created) = alice
        .req("POST", "/api/quant/custom-strategies", Some(json!({ "definition": def })))
        .await;
    assert_eq!(st, StatusCode::OK, "create failed: {created}");
    let cid = created["id"].as_str().unwrap().to_string();
    let strategy_id = created["strategy_id"].as_str().unwrap().to_string();
    assert!(strategy_id.starts_with("custom:"));
    assert!(created["summary_ko"].as_str().unwrap().contains("RSI(10)"));

    // 3. Tenant isolation: Bob cannot read/update/delete/backtest or create a bot from Alice's strategy
    let (st, _) = bob
        .req(
            "PUT",
            &format!("/api/quant/custom-strategies/{cid}"),
            Some(json!({ "definition": def })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = bob
        .req("DELETE", &format!("/api/quant/custom-strategies/{cid}"), None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = bob
        .req(
            "POST",
            "/api/quant/custom-strategies/backtest",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "period": "3y",
                "strategy_id": strategy_id,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = bob
        .req(
            "POST",
            "/api/autotrade/bots",
            Some(json!({
                "kind": "single",
                "market": "KR",
                "symbol": "005930",
                "strategy": strategy_id,
                "capital": 1_000_000,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // 4. Alice runs backtest on her saved custom strategy (6-Gate + CPCV + TearSheet + chart indicators)
    let (st, bt) = alice
        .req(
            "POST",
            "/api/quant/custom-strategies/backtest",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "period": "3y",
                "strategy_id": strategy_id,
                "capital": 10_000_000,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "custom backtest failed: {bt}");
    assert_eq!(bt["risk_audit"]["gates"].as_array().unwrap().len(), 6);
    assert!(bt["risk_audit"]["cpcv"].is_object());
    assert!(bt["tearsheet"].is_object());
    assert!(bt["trades"].as_array().unwrap().len() >= 1);
    assert!(bt["chart_indicators"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["id"].as_str() == Some("rsi")));

    // 5. Alice creates a paper bot with her custom strategy & runs a paper step
    let (st, bot_resp) = alice
        .req(
            "POST",
            "/api/autotrade/bots",
            Some(json!({
                "kind": "single",
                "market": "KR",
                "symbol": "005930",
                "strategy": strategy_id,
                "capital": 5_000_000,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "bot create failed: {bot_resp}");
    let bot = &bot_resp["bot"];
    let bot_id = bot["id"].as_str().unwrap().to_string();
    assert_eq!(bot["mode"], json!("paper"));
    assert_eq!(bot["enabled"], json!(false));
    assert_eq!(bot["strategy"], json!(strategy_id));
    assert_eq!(bot["custom_strategy_name"], json!("앨리스 RSI+이평 커스텀"));

    let (st, run_resp) = alice
        .req("POST", &format!("/api/autotrade/bots/{bot_id}/run"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "paper run failed: {run_resp}");

    // 6. Safety rail check: switching custom-strategy bot to live without OTP MUST be rejected
    let (st, mode_err) = alice
        .req(
            "POST",
            &format!("/api/autotrade/bots/{bot_id}/mode"),
            Some(json!({ "mode": "live" })),
        )
        .await;
    assert_ne!(
        st,
        StatusCode::OK,
        "live mode switch without OTP must be blocked! body={mode_err}"
    );

    // 7. Alice deletes her custom strategy
    let (st, _) = alice
        .req("DELETE", &format!("/api/quant/custom-strategies/{cid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, after) = alice.req("GET", "/api/quant/custom-strategies", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after["items"].as_array().unwrap().len(), 0);
}
