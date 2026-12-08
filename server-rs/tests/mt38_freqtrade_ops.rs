use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::autotrade::protections;
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::quant::engine::{run_backtest, Bars, Context, Costs, Order, RiskRules, RoiStep};
use mighty_trade_server::quant::strategies::Strategy;
use mighty_trade_server::state::{AppState, NotifierHook};
use parking_lot::Mutex;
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

struct CaptureNotifier {
    sent: Mutex<Vec<(String, Value)>>,
}

#[async_trait]
impl NotifierHook for CaptureNotifier {
    async fn send_http(&self, url: &str, payload: &Value) -> Result<(), String> {
        self.sent.lock().push((url.to_string(), payload.clone()));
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

    async fn req_with_headers(
        &mut self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        extra_headers: &[(&str, &str)],
    ) -> (StatusCode, Value) {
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
        for &(k, v) in extra_headers {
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

    async fn req(&mut self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_with_headers(method, uri, body, &[]).await
    }

    async fn login_admin(&mut self) -> (String, String) {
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
        let uid = me["user"]["id"].as_str().unwrap().to_string();
        (uid, secret)
    }
}

struct BuyOnceStrategy;

impl Strategy for BuyOnceStrategy {
    fn id(&self) -> &'static str {
        "buy_once_test"
    }
    fn warmup(&self) -> usize {
        0
    }
    fn params_json(&self) -> Value {
        json!({})
    }
    fn prepare(&mut self, _bars: &Bars) {}
    fn on_bar(&self, i: usize, ctx: &Context) -> Vec<Order> {
        if i == 0 && !ctx.position.is_open() {
            vec![Order::market("buy", "initial_entry")]
        } else {
            vec![]
        }
    }
}

#[test]
fn minimal_roi_table_decays_target_over_time_and_triggers_backtest_exit() {
    let risk = RiskRules::from_value(Some(&json!({
        "roi_table": [
            { "minutes": 0, "target_pct": 5.0 },
            { "minutes": 120, "target_pct": 2.0 },
            { "minutes": 240, "target_pct": 0.5 }
        ]
    })))
    .unwrap();
    assert_eq!(risk.roi_target_pct(0), Some(5.0));
    assert_eq!(risk.roi_target_pct(60), Some(5.0));
    assert_eq!(risk.roi_target_pct(120), Some(2.0));
    assert_eq!(risk.roi_target_pct(300), Some(0.5));

    // Direct check_minimal_roi helper
    assert!(protections::check_minimal_roi(&risk, 100.0, 102.5, 60).is_none());
    let hit = protections::check_minimal_roi(&risk, 100.0, 102.5, 130);
    assert!(hit.as_deref().unwrap().contains("ROI 130분"));

    // Backtest with hourly bars: enters at bar 1 @ 100, rises slowly to +2.2% at bar 4 (180 mins elapsed -> exceeds 2.0% ROI target!)
    let t0 = 1_704_153_600i64;
    let prices = [100.0, 100.0, 101.0, 101.5, 102.2, 101.0, 100.5];
    let bars = Bars {
        time: (0..prices.len()).map(|i| t0 + (i as i64) * 3600).collect(),
        open: prices.to_vec(),
        high: prices.iter().map(|p| p + 0.1).collect(),
        low: prices.iter().map(|p| p - 0.1).collect(),
        close: prices.to_vec(),
        volume: vec![1000.0; prices.len()],
    };
    let mut strat = BuyOnceStrategy;
    let res = run_backtest(
        &bars,
        &mut strat,
        10_000.0,
        Costs {
            commission_pct: 0.0,
            tax_pct: 0.0,
            slippage_pct: 0.0,
        },
        0,
        false,
        RiskRules {
            roi_table: vec![
                RoiStep { minutes: 0, target_pct: 5.0 },
                RoiStep { minutes: 120, target_pct: 2.0 },
            ],
            ..Default::default()
        },
        None,
        "off",
    )
    .unwrap();
    let trades = res["trades"].as_array().unwrap();
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0]["open"], false);
    assert!(trades[0]["exit_reason"].as_str().unwrap().contains("시간별 목표 익절"));
}

#[test]
fn freqtrade_multilayer_protections_lock_stoploss_window_symbol_and_low_profit() {
    let now = Utc::now();
    let recent_iso = (now - Duration::hours(2)).to_rfc3339();

    // 1. StoplossGuard window (2 losses in 24h)
    let bot_sl = json!({
        "symbol": "005930",
        "guard": {
            "stoploss_window_hours": 24,
            "stoploss_limit_count": 2,
            "stoploss_lock_hours": 12
        }
    });
    let st_sl = json!({
        "trades": [
            { "symbol": "005930", "exit_date": "2026-12-08", "exit_at": recent_iso, "pnl": -50000.0, "return_pct": -2.0 },
            { "symbol": "005930", "exit_date": "2026-12-08", "exit_at": recent_iso, "pnl": -40000.0, "return_pct": -1.6 }
        ]
    });
    let blk = protections::check_multilayer_locks(&bot_sl, &st_sl, Some("005930"), now);
    assert!(blk.as_deref().unwrap().contains("단기 손절 보호막"));

    // 2. SymbolCooldown blocks losing symbol only, allows another symbol
    let bot_sym = json!({
        "guard": { "symbol_cooldown_hours": 6 }
    });
    let st_sym = json!({
        "trades": [
            { "symbol": "AAPL", "exit_date": "2026-12-08", "exit_at": recent_iso, "pnl": -120.0, "return_pct": -1.5 }
        ]
    });
    assert!(protections::check_multilayer_locks(&bot_sym, &st_sym, Some("AAPL"), now)
        .as_deref()
        .unwrap()
        .contains("AAPL"));
    assert!(protections::check_multilayer_locks(&bot_sym, &st_sym, Some("MSFT"), now).is_none());

    // 3. LowProfitGuard blocks when last N trades avg return < threshold
    let bot_lp = json!({
        "guard": {
            "low_profit_min_trades": 3,
            "low_profit_min_pct": -1.0,
            "low_profit_lock_hours": 24
        }
    });
    let st_lp = json!({
        "trades": [
            { "exit_date": "2026-12-06", "pnl": -100.0, "return_pct": -2.0 },
            { "exit_date": "2026-12-07", "pnl": -150.0, "return_pct": -2.5 },
            { "exit_date": "2026-12-08", "pnl": 20.0, "return_pct": 0.3 }
        ]
    });
    assert!(protections::check_multilayer_locks(&bot_lp, &st_lp, Some("NVDA"), now)
        .as_deref()
        .unwrap()
        .contains("저수익 구간"));
}

#[tokio::test]
async fn telegram_bidirectional_webhook_enforces_security_and_executes_commands() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    let capture = Arc::new(CaptureNotifier {
        sent: Mutex::new(Vec::new()),
    });
    state.google_verifier = Arc::new(StaticGoogle);
    state.notifier_hook = capture.clone();

    let state_ref = state.clone();
    let mut c = Client::new(build_router(state));
    let (uid, totp_secret) = c.login_admin().await;
    mighty_trade_server::users::credentials::save_toss(
        &state_ref,
        &uid,
        "test-client-id",
        "test-client-secret",
        Some(1),
    );

    // Save Telegram notification config with remote control enabled
    let (st, nview) = c
        .req(
            "PUT",
            "/api/users/me/notifications",
            Some(json!({
                "enabled": true,
                "paper_notify": false,
                "telegram_bot_token": "123456:TEST_TOKEN",
                "telegram_chat_id": "99887766",
                "telegram_remote_enabled": true,
                "events": { "order": true, "fill": true, "error": true, "halt": true, "briefing": true }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "save notifications failed: {nview}");
    let webhook_path = nview["telegram_webhook_path"].as_str().unwrap().to_string();
    let webhook_secret = nview["telegram_webhook_secret"].as_str().unwrap().to_string();
    assert_eq!(webhook_path, format!("/api/autotrade/telegram/webhook/{uid}"));
    assert_eq!(webhook_secret.len(), 32);

    // Create and enable a test bot
    let (st, created) = c
        .req(
            "POST",
            "/api/autotrade/bots",
            Some(json!({
                "kind": "single",
                "name": "알파스윙봇",
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "capital": 10000000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let bot_id = created["bot"]["id"].as_str().unwrap().to_string();
    let (st, _) = c
        .req("POST", &format!("/api/autotrade/bots/{bot_id}/enable"), None)
        .await;
    assert_eq!(st, StatusCode::OK);

    // 1. Wrong secret token header -> 401
    let (st, _) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 99887766 }, "text": "/status" } })),
            &[("x-telegram-bot-api-secret-token", "wrong-secret")],
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 2. Unregistered chat_id -> 403 Forbidden
    let (st, err) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 11111111 }, "text": "/status" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(err["error"], "unauthorized_chat_id");

    // 3. Whitelisted chat_id: /status
    let (st, r) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 99887766 }, "text": "/status" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(r["delivered"], true);
    assert!(r["reply"].as_str().unwrap().contains("알파스윙봇"));

    // 4. /profit separates real vs virtual
    let (st, r) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 99887766 }, "text": "/profit" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let reply = r["reply"].as_str().unwrap();
    assert!(reply.contains("실제 투자"));
    assert!(reply.contains("가상 투자"));

    // 5. /approve without valid OTP is rejected
    let (st, r) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 99887766 }, "text": "/approve 000000" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(r["reply"].as_str().unwrap().contains("OTP 인증 실패"));

    // Valid OTP (next window step +1 to satisfy TOTP replay protection) passes OTP check
    let valid_otp = generate_totp_code(&totp_secret, current_step(Utc::now()) + 1).unwrap();
    let (st, r) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 99887766 }, "text": format!("/approve {valid_otp}") } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(r["reply"].as_str().unwrap().contains("승인 대기 중인 반자동 주문 제안이 없습니다"));

    // 6. /pause 알파스윙봇 disables the bot
    let (st, r) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 99887766 }, "text": "/pause 알파스윙봇" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(r["reply"].as_str().unwrap().contains("일시정지"));
    let (_, bot_after) = c.req("GET", &format!("/api/autotrade/bots/{bot_id}"), None).await;
    assert_eq!(bot_after["bot"]["enabled"], false);

    // 7. /stop_all sets global autotrade_halted = true
    let (st, r) = c
        .req_with_headers(
            "POST",
            &webhook_path,
            Some(json!({ "message": { "chat": { "id": 99887766 }, "text": "/stop_all" } })),
            &[("x-telegram-bot-api-secret-token", &webhook_secret)],
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(r["reply"].as_str().unwrap().contains("비상 전체 중지 완료"));
    let (_, st_after) = c.req("GET", "/api/autotrade/status", None).await;
    assert_eq!(st_after["halted"], true);
    assert!(!capture.sent.lock().is_empty());
}
