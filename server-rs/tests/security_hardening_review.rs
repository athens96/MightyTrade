use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::autotrade::bots;
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::market::research::sanitize_http_url;
use mighty_trade_server::state::{AppState, NotifierHook};
use mighty_trade_server::users::repository as users;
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

struct NoopNotifier;

#[async_trait]
impl NotifierHook for NoopNotifier {
    async fn send_http(&self, _url: &str, _payload: &Value) -> Result<(), String> {
        Ok(())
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

    async fn req_full(
        &mut self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        headers_extra: &[(&str, &str)],
        use_cookies: bool,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if use_cookies && !self.cookies.is_empty() {
            let hdr = self
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            builder = builder.header(header::COOKIE, hdr);
        }
        for &(k, v) in headers_extra {
            builder = builder.header(k, v);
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
        if use_cookies {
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
        self.req_full(method, uri, body, &[], true).await
    }

    async fn login_admin(&mut self) -> (String, String) {
        let (st, _) = self
            .req("POST", "/api/auth/google", Some(json!({ "credential": "admin" })))
            .await;
        assert_eq!(st, StatusCode::OK);
        let (st, setup) = self.req("POST", "/api/auth/otp/setup", None).await;
        assert_eq!(st, StatusCode::OK);
        let secret = setup["secret"].as_str().unwrap().to_string();
        let code = generate_totp_code(&secret, current_step(Utc::now()) - 1).unwrap();
        let (st, me) = self
            .req("POST", "/api/auth/otp/verify", Some(json!({ "code": code })))
            .await;
        assert_eq!(st, StatusCode::OK);
        (me["user"]["id"].as_str().unwrap().to_string(), secret)
    }
}

#[tokio::test]
async fn telegram_blocks_halted_approve_suspended_users_otp_echo_and_enumeration() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    state.notifier_hook = Arc::new(NoopNotifier);
    let state_ref = state.clone();
    let mut c = Client::new(build_router(state));
    let (uid, totp_secret) = c.login_admin().await;

    // 1. User/config enumeration check: nonexistent user vs user with remote disabled return same 401 code
    let (st_missing, body_missing) = c
        .req_full(
            "POST",
            "/api/autotrade/telegram/webhook/nonexistent-user-id",
            Some(json!({ "message": { "chat": { "id": 1 }, "text": "/status" } })),
            &[("x-telegram-bot-api-secret-token", "probe")],
            false,
        )
        .await;
    let (st_disabled, body_disabled) = c
        .req_full(
            "POST",
            &format!("/api/autotrade/telegram/webhook/{uid}"),
            Some(json!({ "message": { "chat": { "id": 1 }, "text": "/status" } })),
            &[("x-telegram-bot-api-secret-token", "probe")],
            false,
        )
        .await;
    assert_eq!(st_missing, StatusCode::UNAUTHORIZED);
    assert_eq!(st_disabled, StatusCode::UNAUTHORIZED);
    assert_eq!(body_missing["error"], body_disabled["error"]);

    // Enable Telegram remote control
    let (st, nview) = c
        .req(
            "PUT",
            "/api/users/me/notifications",
            Some(json!({
                "enabled": true,
                "paper_notify": false,
                "telegram_bot_token": "123456:TEST_TOKEN",
                "telegram_chat_id": "55566677",
                "telegram_remote_enabled": true,
                "events": { "order": true, "fill": true, "error": true, "halt": true, "briefing": true }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let webhook_path = nview["telegram_webhook_path"].as_str().unwrap().to_string();
    let webhook_secret = nview["telegram_webhook_secret"].as_str().unwrap().to_string();

    // Create 2 semi-auto bots with pending proposals to verify multi-bot prompt never echoes raw OTP
    for name in ["반자동봇A", "반자동봇B"] {
        let mut bot = bots::create(
            &state_ref,
            &uid,
            &json!({
                "kind": "single",
                "name": name,
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "capital": 10000000
            }),
        )
        .unwrap();
        bot["mode"] = json!("semi");
        bot["state"]["live"]["pending_approval"] = json!({
            "id": format!("prop-{name}"),
            "date": Utc::now().date_naive().to_string(),
            "expires_at": (Utc::now() + Duration::hours(2)).to_rfc3339(),
            "orders": [{ "symbol": "005930", "side": "BUY", "qty": 1, "kind": "market", "text": "test" }]
        });
        bots::save(&state_ref, &mut bot);
    }

    // 2. Multi-bot /approve reply must NOT echo the raw OTP code back
    let otp_now = generate_totp_code(&totp_secret, current_step(Utc::now())).unwrap();
    let (st, resp) = c
        .req_full(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 55566677 }, "text": format!("/approve {otp_now}") } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let reply = resp["reply"].as_str().unwrap();
    assert!(reply.contains("승인 대기 봇이 2개입니다"));
    assert!(
        !reply.contains(&otp_now),
        "raw OTP code must never be echoed back in Telegram reply: {reply}"
    );

    // 3. Global kill-switch (/stop_all) MUST block /approve even with valid OTP
    let (st, _) = c
        .req_full(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 55566677 }, "text": "/stop_all" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let otp_next = generate_totp_code(&totp_secret, current_step(Utc::now()) + 1).unwrap();
    let (st, halted_resp) = c
        .req_full(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 55566677 }, "text": format!("/approve {otp_next}") } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        halted_resp["reply"].as_str().unwrap().contains("비상 전체 중지"),
        "expected kill-switch block, got: {halted_resp}"
    );

    // 4. Suspended/rejected user is blocked with 403 even with valid secret + chat_id
    let _ = users::update_user(&state_ref, &uid, json!({ "status": "suspended" }));
    let (st, susp_err) = c
        .req_full(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 55566677 }, "text": "/status" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(susp_err["error"], "user_not_approved");
}

#[tokio::test]
async fn mcp_blocks_symbol_injection_cross_symbol_prompt_injection_and_halted_proposals() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let state_ref = state.clone();
    let mut c = Client::new(build_router(state));
    let (uid, _) = c.login_admin().await;

    let (st, tok_res) = c
        .req(
            "POST",
            "/api/mcp/tokens",
            Some(json!({ "label": "sec-test", "scopes": ["read", "paper", "semi_propose"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let tok = tok_res["token"].as_str().unwrap().to_string();
    let auth = format!("Bearer {tok}");

    // 1. URL path traversal / injection symbol rejected in research & backtest
    for bad_sym in ["../../etc/passwd", "AAPL?x=1#y", "005930/news", ""] {
        let (st, r) = c
            .req_full(
                "POST",
                "/api/mcp",
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": "get_quote_and_research",
                        "arguments": { "market": "US", "symbol": bad_sym }
                    }
                })),
                &[("authorization", &auth)],
                false,
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            r["error"]["data"]["error"], "invalid_symbol",
            "expected invalid_symbol for '{bad_sym}', got: {r}"
        );
    }

    // Create a single-symbol semi-auto bot bound strictly to 005930
    let mut bot = bots::create(
        &state_ref,
        &uid,
        &json!({
            "kind": "single",
            "name": "삼성전용반자동",
            "market": "KR",
            "symbol": "005930",
            "strategy": "ma_cross",
            "capital": 10000000
        }),
    )
    .unwrap();
    bot["mode"] = json!("semi");
    let bot_id = bot["id"].as_str().unwrap().to_string();
    bots::save(&state_ref, &mut bot);

    // 2. Prompt-injection guard: proposing an unrelated symbol on single-symbol 005930 bot is rejected
    let (st, mismatch) = c
        .req_full(
            "POST",
            "/api/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "propose_semi_auto_order",
                    "arguments": {
                        "bot_id": bot_id,
                        "symbol": "999999",
                        "side": "BUY",
                        "qty": 10
                    }
                }
            })),
            &[("authorization", &auth)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mismatch["error"]["data"]["error"], "symbol_mismatch");

    // 3. Absurd quantity (> 1,000,000) is rejected
    let (st, huge_qty) = c
        .req_full(
            "POST",
            "/api/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "propose_semi_auto_order",
                    "arguments": {
                        "bot_id": bot_id,
                        "symbol": "005930",
                        "side": "BUY",
                        "qty": 50_000_000
                    }
                }
            })),
            &[("authorization", &auth)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(huge_qty["error"]["code"], -32602);

    // 4. Control chars / newlines in reason are stripped (prevents log injection)
    let (st, clean_res) = c
        .req_full(
            "POST",
            "/api/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "propose_semi_auto_order",
                    "arguments": {
                        "bot_id": bot_id,
                        "symbol": "005930",
                        "side": "BUY",
                        "qty": 3,
                        "reason": "정상 사유\r\nFAKE LOG ENTRY\x00"
                    }
                }
            })),
            &[("authorization", &auth)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let stored_reason = clean_res["result"]["structuredContent"]["proposal"]["reason"]
        .as_str()
        .unwrap();
    assert!(!stored_reason.contains('\n') && !stored_reason.contains('\r') && !stored_reason.contains('\0'));

    // 5. Global kill-switch blocks MCP semi-auto proposals
    let _ = users::update_user(&state_ref, &uid, json!({ "autotrade_halted": true }));
    let (st, halted_res) = c
        .req_full(
            "POST",
            "/api/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "propose_semi_auto_order",
                    "arguments": {
                        "bot_id": bot_id,
                        "symbol": "005930",
                        "side": "BUY",
                        "qty": 2
                    }
                }
            })),
            &[("authorization", &auth)],
            false,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(halted_res["error"]["data"]["error"], "autotrade_halted");
}

#[tokio::test]
async fn research_url_sanitizer_and_tearsheet_dos_limit_enforce_safety() {
    // 1. News URL scheme sanitizer blocks XSS schemes and allows only http(s)
    assert_eq!(sanitize_http_url("javascript:alert(document.cookie)"), "");
    assert_eq!(sanitize_http_url("JAVASCRIPT:alert(1)"), "");
    assert_eq!(sanitize_http_url("data:text/html,<script>alert(1)</script>"), "");
    assert_eq!(sanitize_http_url("vbscript:msgbox(1)"), "");
    assert_eq!(sanitize_http_url("file:///etc/passwd"), "");
    assert_eq!(
        sanitize_http_url("https://finance.yahoo.com/news/test-article.html"),
        "https://finance.yahoo.com/news/test-article.html"
    );

    // 2. Tearsheet endpoint rejects oversized equity arrays (> 20,000 points) to prevent CPU/RAM DoS
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let mut c = Client::new(build_router(state));
    let _ = c.login_admin().await;

    let huge: Vec<Value> = (0..20_005)
        .map(|i| json!({ "time": 1_700_000_000i64 + i * 60, "equity": 100.0 }))
        .collect();
    let (st, err) = c
        .req("POST", "/api/quant/tearsheet", Some(json!({ "equity": huge })))
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"], "too_many_points");
}

#[tokio::test]
async fn serde_json_rawvalue_recursion_dos_and_webhook_body_limits_are_blocked() {
    // 1. RUSTSEC-2026-0650 regression: deeply nested `$serde_json::private::RawValue` must fail
    // cleanly at the recursion limit instead of overflowing the stack.
    let depth = 256;
    let mut crafted = String::new();
    for _ in 0..depth {
        crafted.push_str("{\"$serde_json::private::RawValue\":");
    }
    crafted.push('1');
    for _ in 0..depth {
        crafted.push('}');
    }
    let parsed: Result<Value, _> = serde_json::from_str(&crafted);
    assert!(
        parsed.is_err(),
        "serde_json >= 1.0.157 must reject deeply nested RawValue recursion cleanly"
    );

    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let state_ref = state.clone();
    let app = build_router(state);
    let mut c = Client::new(app.clone());
    let (uid, _) = c.login_admin().await;

    let bot = bots::create(
        &state_ref,
        &uid,
        &json!({
            "kind": "webhook",
            "name": "웹훅보안테스트",
            "market": "KR",
            "symbol": "005930",
            "capital": 1_000_000
        }),
    )
    .unwrap();
    let bot_id = bot["id"].as_str().unwrap().to_string();

    // 2. Unauthenticated Telegram webhook rejects bad secret BEFORE parsing malformed/nested JSON
    let tg_req = Request::builder()
        .method("POST")
        .uri(format!("/api/autotrade/telegram/webhook/{uid}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-telegram-bot-api-secret-token", "wrong-secret")
        .body(Body::from(crafted.clone()))
        .unwrap();
    let tg_resp = app.clone().oneshot(tg_req).await.unwrap();
    assert_eq!(tg_resp.status(), StatusCode::UNAUTHORIZED);
    let tg_bytes = tg_resp.into_body().collect().await.unwrap().to_bytes();
    let tg_json: Value = serde_json::from_slice(&tg_bytes).unwrap();
    assert_eq!(tg_json["error"], "invalid_telegram_secret");

    // 3. Unauthenticated TradingView webhook rejects deeply nested JSON cleanly (400 invalid_json)
    let wh_req = Request::builder()
        .method("POST")
        .uri(format!("/api/autotrade/webhook/{bot_id}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(crafted))
        .unwrap();
    let wh_resp = app.clone().oneshot(wh_req).await.unwrap();
    assert_eq!(wh_resp.status(), StatusCode::BAD_REQUEST);
    let wh_bytes = wh_resp.into_body().collect().await.unwrap().to_bytes();
    let wh_json: Value = serde_json::from_slice(&wh_bytes).unwrap();
    assert_eq!(wh_json["error"], "invalid_json");

    // 4. Both unauthenticated webhook endpoints enforce tight 64 KiB body limit (413 Payload Too Large)
    let huge_body = format!("{{\"pad\":\"{}\"}}", "A".repeat(70 * 1024));
    for uri in [
        format!("/api/autotrade/webhook/{bot_id}"),
        format!("/api/autotrade/telegram/webhook/{uid}"),
    ] {
        let req = Request::builder()
            .method("POST")
            .uri(&uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(huge_body.clone()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "expected 413 Payload Too Large on oversized webhook body for {uri}"
        );
    }
}
