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

    async fn mcp(&mut self, token: &str, method: &str, params: Value) -> (StatusCode, Value) {
        self.req_raw(
            "POST",
            "/api/mcp",
            Some(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })),
            Some(token),
        )
        .await
    }

    async fn login(&mut self, cred: &str) -> String {
        let (st, _) = self
            .req("POST", "/api/auth/google", Some(json!({ "credential": cred })))
            .await;
        assert_eq!(st, StatusCode::OK, "login {cred} failed");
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

#[tokio::test]
async fn mcp_server_enforces_scopes_tenant_isolation_and_blocks_live_trading() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let state_ref = state.clone();
    let app = build_router(state);

    let mut admin = Client::new(app.clone());
    let admin_uid = admin.login("admin").await;

    let mut alice = Client::new(app.clone());
    // Alice signs in first (pending approval), admin approves her, then alice logs in and completes OTP
    let (_, a_login) = alice
        .req("POST", "/api/auth/google", Some(json!({ "credential": "alice" })))
        .await;
    let alice_uid = a_login["user"]["id"].as_str().unwrap().to_string();
    let (st, _) = admin
        .req("POST", &format!("/api/admin/users/{alice_uid}/approve"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let _ = alice.login("alice").await;

    // 1. Live scope is forbidden at token issuance
    let (st, err) = admin
        .req(
            "POST",
            "/api/mcp/tokens",
            Some(json!({ "label": "bad", "scopes": ["read", "live"] })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(err["error"], "live_scope_forbidden");

    // 2. Issue read-only token and paper+semi token for admin
    let (st, tok_read_res) = admin
        .req(
            "POST",
            "/api/mcp/tokens",
            Some(json!({ "label": "read-only", "scopes": ["read"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let read_token = tok_read_res["token"].as_str().unwrap().to_string();
    assert!(read_token.starts_with("mt_mcp_"));

    let (st, tok_full_res) = admin
        .req(
            "POST",
            "/api/mcp/tokens",
            Some(json!({ "label": "quant-desk", "scopes": ["read", "paper", "semi_propose"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let full_token = tok_full_res["token"].as_str().unwrap().to_string();
    let full_token_id = tok_full_res["item"]["id"].as_str().unwrap().to_string();

    // Raw token must NEVER appear in GET /api/mcp/tokens
    let (st, list_res) = admin.req("GET", "/api/mcp/tokens", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(!list_res.to_string().contains(&full_token));

    // Issue token for alice
    let (st, alice_tok_res) = alice
        .req(
            "POST",
            "/api/mcp/tokens",
            Some(json!({ "label": "alice-desk", "scopes": ["read", "paper", "semi_propose"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let alice_token = alice_tok_res["token"].as_str().unwrap().to_string();

    // 3. Unauthenticated & invalid bearer rejected with 401
    let (st, _) = admin.mcp("invalid_token", "initialize", json!({})).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 4. MCP initialize & tools/list
    let (st, init_res) = admin.mcp(&read_token, "initialize", json!({})).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(init_res["result"]["serverInfo"]["name"], "mightytrade-mcp");

    let (st, tools_res) = admin.mcp(&read_token, "tools/list", json!({})).await;
    assert_eq!(st, StatusCode::OK);
    let tool_names: Vec<&str> = tools_res["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(tool_names.contains(&"get_quote_and_research"));
    assert!(tool_names.contains(&"run_backtest"));
    assert!(tool_names.contains(&"run_strategy_arena"));
    assert!(tool_names.contains(&"run_portfolio_backtest"));
    assert!(tool_names.contains(&"audit_strategy_risk"));
    assert!(tool_names.contains(&"create_paper_bot"));
    assert!(tool_names.contains(&"propose_semi_auto_order"));

    // 5. Research & backtest & 6-Gate audit & Strategy Arena via read token
    let (st, q_res) = admin
        .mcp(
            &read_token,
            "tools/call",
            json!({ "name": "get_quote_and_research", "arguments": { "market": "KR", "symbol": "005930" } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(q_res["result"]["structuredContent"]["symbol"], "005930");
    assert!(q_res["result"]["structuredContent"]["technical_diagnosis"]["trend"].is_string());

    let (st, bt_res) = admin
        .mcp(
            &read_token,
            "tools/call",
            json!({ "name": "run_backtest", "arguments": { "market": "KR", "symbol": "005930", "strategy": "ma_cross", "period": "3y" } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(bt_res["result"]["structuredContent"]["risk_audit"]["verdict"].is_string());

    let (st, arena_res) = admin
        .mcp(
            &read_token,
            "tools/call",
            json!({ "name": "run_strategy_arena", "arguments": { "market": "KR", "symbol": "005930", "period": "3y", "category": "swing" } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(arena_res["result"]["structuredContent"]["total"], 10);

    // 6. Scope boundary: read-only token CANNOT create paper bot
    let (st, denied) = admin
        .mcp(
            &read_token,
            "tools/call",
            json!({ "name": "create_paper_bot", "arguments": { "market": "KR", "symbol": "005930", "strategy": "ma_cross" } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(denied["error"]["code"], -32003);

    // 7. Live trading unconditionally blocked (direct tool AND mode=live attempt)
    let (st, live_blk1) = admin
        .mcp(
            &full_token,
            "tools/call",
            json!({ "name": "place_live_order", "arguments": { "market": "KR", "symbol": "005930", "side": "BUY", "qty": 1 } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(live_blk1["error"]["data"]["error"], "live_trading_forbidden_via_mcp");

    let (st, live_blk2) = admin
        .mcp(
            &full_token,
            "tools/call",
            json!({ "name": "create_paper_bot", "arguments": { "market": "KR", "symbol": "005930", "strategy": "ma_cross", "mode": "live" } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(live_blk2["error"]["data"]["error"], "live_trading_forbidden_via_mcp");

    // 8. Paper bot creation forces mode=paper & enabled=false
    let (st, bot_res) = admin
        .mcp(
            &full_token,
            "tools/call",
            json!({
                "name": "create_paper_bot",
                "arguments": {
                    "kind": "single",
                    "name": "MCP모의봇",
                    "market": "KR",
                    "symbol": "005930",
                    "strategy": "ma_cross",
                    "capital": 10000000,
                    "enabled": true
                }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "create_paper_bot failed: {bot_res}");
    let created_bot = &bot_res["result"]["structuredContent"]["bot"];
    let admin_bot_id = created_bot["id"].as_str().unwrap().to_string();
    assert_eq!(created_bot["mode"], "paper");
    assert_eq!(created_bot["enabled"], false);

    // Put admin's bot into semi mode in storage to test semi proposal staging & tenant isolation
    let mut stored_bot = mighty_trade_server::autotrade::bots::get(&state_ref, &admin_uid, &admin_bot_id).unwrap();
    stored_bot["mode"] = json!("semi");
    mighty_trade_server::autotrade::bots::save(&state_ref, &mut stored_bot);

    // Admin can stage a semi-auto proposal (does NOT send a live order)
    let (st, prop_res) = admin
        .mcp(
            &full_token,
            "tools/call",
            json!({
                "name": "propose_semi_auto_order",
                "arguments": {
                    "bot_id": admin_bot_id,
                    "symbol": "005930",
                    "side": "BUY",
                    "qty": 5,
                    "reason": "AI 분석 매수 제안"
                }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(prop_res["result"]["structuredContent"]["staged"], true);
    assert_eq!(prop_res["result"]["structuredContent"]["requires_user_otp_approval"], true);

    // 9. Cross-user tenant isolation: Alice CANNOT read admin's bot, CANNOT see it in overview, CANNOT propose on it, CANNOT revoke admin's token!
    let (st, cross_read) = alice
        .mcp(
            &alice_token,
            "tools/call",
            json!({ "name": "get_bot_detail", "arguments": { "bot_id": admin_bot_id } }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(cross_read["error"].is_object(), "alice must not read admin's bot");

    let (st, alice_ov) = alice
        .mcp(
            &alice_token,
            "tools/call",
            json!({ "name": "get_bots_overview", "arguments": {} }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(alice_ov["result"]["structuredContent"]["count"], 0);

    let (st, cross_prop) = alice
        .mcp(
            &alice_token,
            "tools/call",
            json!({
                "name": "propose_semi_auto_order",
                "arguments": { "bot_id": admin_bot_id, "symbol": "005930", "side": "BUY", "qty": 1 }
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(cross_prop["error"].is_object(), "alice must not propose on admin's bot");

    let (st, _) = alice
        .req("DELETE", &format!("/api/mcp/tokens/{full_token_id}"), None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // 10. Revoking admin's token immediately invalidates it
    let (st, _) = admin
        .req("DELETE", &format!("/api/mcp/tokens/{full_token_id}"), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = admin.mcp(&full_token, "ping", json!({})).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}
