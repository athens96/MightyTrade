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
use mighty_trade_server::users::credentials;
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
async fn paid_provider_registration_is_disabled() {
    let (_dir, state, app) = setup_test_app();
    let mut c = Client::new(app);
    let uid = c.login_as("admin").await;
    let before = state.store.get(credentials::CREDENTIALS, &uid);
    for provider in ["openai", "anthropic", "gemini"] {
        let (status, response) = c.req("PUT", "/api/users/me/llm", Some(json!({
            "provider": provider, "api_key": "test-key-must-not-be-saved", "set_active": true
        }))).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
        assert!(!response.to_string().contains("test-key-must-not-be-saved"));
        assert_eq!(state.store.get(credentials::CREDENTIALS, &uid), before);
    }
}

#[tokio::test]
async fn previous_credentials_are_inactive_and_removable_only_by_the_owner() {
    let (_dir, state, app) = setup_test_app();
    let mut owner = Client::new(app.clone());
    let mut other = Client::new(app);
    let uid = owner.login_as("alice").await;
    other.login_as("bob").await;

    credentials::save_toss(&state, &uid, "test_cid", "test_csec", None);
    let broker = state.store.get(credentials::CREDENTIALS, &uid).unwrap();
    let mut seeded = broker.clone();
    let ciphertext = state.crypto.encrypt("inactive-fixture-key");
    seeded["llm"] = json!({
        "active_provider": "gemini",
        "providers": {
            "openai": {"api_key_enc": ciphertext, "api_key_masked":"****-key"},
            "gemini": {"api_key_enc": ciphertext}
        }
    });
    state.store.put(credentials::CREDENTIALS, &uid, seeded.clone());

    let (status, view) = owner.req("GET", "/api/users/me/llm", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(view["active_provider"].is_null());
    assert_eq!(view["configured"], true);
    assert_eq!(view["providers"]["openai"]["configured"], true);
    assert!(!view.to_string().contains("inactive-fixture-key"));
    assert!(!view.to_string().contains(&ciphertext));
    assert!(!view.to_string().contains("****-key"));
    let (_, other_view) = other.req("GET", "/api/users/me/llm", None).await;
    assert_eq!(other_view["configured"], false);
    other.req("DELETE", "/api/users/me/llm", None).await;
    let (status, _) = owner.req("DELETE", "/api/users/me/llm?provider=", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(state.store.get(credentials::CREDENTIALS, &uid).unwrap(), seeded);

    let (status, remaining) = owner.req("DELETE", "/api/users/me/llm?provider=gemini", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(remaining["providers"]["openai"]["configured"], true);
    assert_eq!(remaining["providers"]["gemini"]["configured"], false);
    assert!(remaining["active_provider"].is_null());
    let (status, empty) = owner.req("DELETE", "/api/users/me/llm", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["configured"], false);
    assert_eq!(state.store.get(credentials::CREDENTIALS, &uid).unwrap(), broker);
}

#[tokio::test]
async fn old_clients_and_saved_keys_cannot_enable_external_models() {
    let (_dir, state, app) = setup_test_app();
    let mut c = Client::new(app);
    let uid = c.login_as("alice").await;
    let seeded = json!({"llm": {
        "active_provider":"openai",
        "providers":{"openai":{"api_key_enc": state.crypto.encrypt("inactive-fixture-key")}}
    }});
    state.store.put(credentials::CREDENTIALS, &uid, seeded);
    let before = state.store.get(credentials::CREDENTIALS, &uid);
    for mut request in [
        json!({}),
        json!({"mode":"auto"}),
        json!({"mode":"llm","provider":"openai"}),
        json!({"mode":"llm","provider":"anthropic"}),
        json!({"mode":"llm","provider":"gemini"}),
    ] {
        request["market"] = json!("US");
        request["symbol"] = json!("MSFT");
        request["force_refresh"] = json!(true);
        let (status, report) = c.req("POST", "/api/ai/committee/diagnose", Some(request)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["engine"], "quant_committee");
        assert_eq!(report["simulated"], true);
        assert!(report["fallback_note"].is_null());
        assert!(report["score"].as_i64().is_some_and(|s| (0..=100).contains(&s)));
        assert_eq!(report["analysts"].as_array().unwrap().len(), 4);
        assert!(!report.to_string().contains("inactive-fixture-key"));
        assert_eq!(state.store.get(credentials::CREDENTIALS, &uid), before);
    }
}

#[tokio::test]
async fn ai_committee_diagnose_returns_four_analysts_debate_verdict_and_caches() {
    let (_dir, _state, app) = setup_test_app();
    let mut c = Client::new(app);
    let _uid = c.login_as("admin").await;

    // 1. Standard diagnosis (quantitative rules, deterministic structure)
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
