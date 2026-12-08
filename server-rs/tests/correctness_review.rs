use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::autotrade::protections;
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::market::models::Candle;
use mighty_trade_server::market::ohlcv_cache::{incremental_fetch_days, OhlcvCache};
use mighty_trade_server::quant::metrics::build_tearsheet;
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

fn ts(y: i32, m: u32, d: u32) -> i64 {
    NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp()
}

#[tokio::test]
async fn multilayer_protections_expire_without_deadlock_keep_longer_lock_and_clear_on_enable() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let state = AppState::new(cfg).unwrap();

    let now = Utc::now();
    let today = now.date_naive().to_string();
    let t1 = (now - Duration::hours(3)).to_rfc3339();
    let t2 = (now - Duration::hours(2)).to_rfc3339();
    let t3 = (now - Duration::hours(1)).to_rfc3339();

    let mut bot = json!({
        "id": "bot-guard-test",
        "user_id": "u1",
        "name": "Guard Test Bot",
        "mode": "paper",
        "market": "US",
        "symbol": "AAPL",
        "capital": 10000.0,
        "enabled": true,
        "guard": {
            "stoploss_window_hours": 24,
            "stoploss_limit_count": 2,
            "stoploss_lock_hours": 48,
            "symbol_cooldown_hours": 6,
            "low_profit_min_trades": 3,
            "low_profit_min_pct": -1.0,
            "low_profit_lock_hours": 12
        },
        "state": {
            "paper": {
                "equity": [{ "date": today, "value": 9500.0 }],
                "trades": [
                    { "symbol": "AAPL", "exit_date": today, "exit_at": t1, "pnl": -200.0, "return_pct": -2.0 },
                    { "symbol": "AAPL", "exit_date": today, "exit_at": t2, "pnl": -250.0, "return_pct": -2.5 },
                    { "symbol": "MSFT", "exit_date": today, "exit_at": t3, "pnl": -150.0, "return_pct": -1.5 }
                ]
            },
            "live": {}
        }
    });

    // Step 1: evaluate_after_step arms locks once; shorter 12h LowProfit lock must NOT shorten 48h Stoploss lock.
    protections::evaluate_after_step(&state, &mut bot, &today).await;
    let lock_until_1 = bot["state"]["paper"]["lock_until"]
        .as_str()
        .expect("lock_until should be armed")
        .to_string();
    let dt_1 = DateTime::parse_from_rfc3339(&lock_until_1)
        .unwrap()
        .with_timezone(&Utc);
    let remaining_hours = (dt_1 - now).num_hours();
    assert!(
        remaining_hours >= 47,
        "longer 48h StoplossGuard lock must not be shortened by 12h LowProfitGuard: {remaining_hours}h"
    );

    // Case-insensitive lookup for symbol_locks ("aapl" matches stored "AAPL")
    assert!(protections::check_multilayer_locks(
        &bot,
        &bot["state"]["paper"],
        Some("aapl"),
        now + Duration::hours(1)
    )
    .is_some());

    // Both AAPL and MSFT lost in the newly closed batch, so both must have symbol locks
    assert!(bot["state"]["paper"]["symbol_locks"]["AAPL"].is_string());
    assert!(bot["state"]["paper"]["symbol_locks"]["MSFT"].is_string());

    // Step 2: calling evaluate_after_step again with no new closed trades must NOT re-arm or push lock_until forward
    let sym_lock_before = bot["state"]["paper"]["symbol_locks"]["AAPL"]
        .as_str()
        .unwrap()
        .to_string();
    protections::evaluate_after_step(&state, &mut bot, &today).await;
    assert_eq!(
        bot["state"]["paper"]["lock_until"].as_str().unwrap(),
        lock_until_1,
        "lock_until must not be extended infinitely when no new trade closed"
    );
    assert_eq!(
        bot["state"]["paper"]["symbol_locks"]["AAPL"].as_str().unwrap(),
        sym_lock_before,
        "symbol_locks must not be extended infinitely when no new trade closed"
    );

    // Step 3: After the 48h lock expires, LowProfitGuard must NOT permanently deadlock new buys!
    let after_expiry = now + Duration::hours(49);
    assert!(
        protections::check_multilayer_locks(
            &bot,
            &bot["state"]["paper"],
            Some("AAPL"),
            after_expiry
        )
        .is_none(),
        "expired multi-layer locks must allow trading again without permanent deadlock"
    );

    // Step 4: Stateless LowProfitGuard with explicit exit_at also expires after low_profit_lock_hours
    let old_exit = (now - Duration::hours(30)).to_rfc3339();
    let old_date = (now - Duration::hours(30)).date_naive().to_string();
    let st_old = json!({
        "trades": [
            { "exit_date": old_date, "exit_at": old_exit, "pnl": -100.0, "return_pct": -2.0 },
            { "exit_date": old_date, "exit_at": old_exit, "pnl": -120.0, "return_pct": -2.4 },
            { "exit_date": old_date, "exit_at": old_exit, "pnl": -80.0, "return_pct": -1.6 }
        ]
    });
    assert!(
        protections::check_multilayer_locks(&bot, &st_old, Some("NVDA"), now).is_none(),
        "stateless LowProfitGuard with exit_at older than lock_hours should expire cleanly"
    );

    // Step 5: acknowledge_on_enable clears temporary locks and advances guard_reset_trade_idx
    protections::acknowledge_on_enable(&mut bot);
    assert!(bot["state"]["paper"].get("lock_until").is_none());
    assert!(bot["state"]["paper"].get("symbol_locks").is_none());
    assert_eq!(bot["state"]["paper"]["guard_reset_trade_idx"], 3);
    assert!(
        protections::check_multilayer_locks(
            &bot,
            &bot["state"]["paper"],
            Some("AAPL"),
            now + Duration::minutes(5)
        )
        .is_none(),
        "manually re-enabling a locked bot must clear stale multi-layer locks"
    );
}

#[test]
fn ohlcv_cache_does_not_truncate_max_period_and_rejects_corrupt_candles() {
    let dir = tempfile::tempdir().unwrap();
    let cache = OhlcvCache::open(dir.path()).unwrap();

    let now_ts = 1_750_000_000i64;
    // 1. Corrupt OHLC candles must be rejected AND must not poison ohlcv_meta freshness
    let corrupt = vec![
        Candle {
            time: now_ts - 3 * 86400,
            open: -10.0,
            high: 105.0,
            low: 95.0,
            close: 100.0,
            volume: 1000.0,
        },
        Candle {
            time: now_ts - 2 * 86400,
            open: 100.0,
            high: f64::NAN,
            low: 95.0,
            close: 100.0,
            volume: 1000.0,
        },
        Candle {
            time: now_ts - 86400,
            open: 100.0,
            high: 105.0,
            low: 0.0,
            close: 100.0,
            volume: 1000.0,
        },
    ];
    assert_eq!(cache.upsert_candles("US", "AAPL", "1d", &corrupt), 0);
    assert!(
        !cache.is_fresh("US", "AAPL", "1d", 3600),
        "all-invalid batch must not mark cache as fresh"
    );

    // 2. Valid candle with non-finite/negative volume should sanitize volume to 0.0 and load cleanly
    let mut partial: Vec<Candle> = (0..100)
        .map(|i| Candle {
            time: now_ts - (100 - i) * 86400,
            open: 150.0 + i as f64 * 0.1,
            high: 152.0 + i as f64 * 0.1,
            low: 149.0 + i as f64 * 0.1,
            close: 151.0 + i as f64 * 0.1,
            volume: if i == 0 { f64::NAN } else if i == 1 { -5.0 } else { 10_000.0 },
        })
        .collect();
    assert_eq!(cache.upsert_candles("US", "AAPL", "1d", &partial), 100);
    let loaded = cache.load_candles("US", "AAPL", "1d", None);
    assert_eq!(loaded.len(), 100);
    assert_eq!(loaded[0].volume, 0.0);
    assert_eq!(loaded[1].volume, 0.0);

    // 3. Unbounded "max" request (desired_start_ts <= 0) must NOT treat a short partial cache as full history
    let early = cache.earliest_ts("US", "AAPL", "1d");
    let late = cache.latest_ts("US", "AAPL", "1d");
    assert_eq!(
        incremental_fetch_days(early, late, 0, now_ts),
        None,
        "desired_start_ts == 0 (max) must trigger full fetch instead of truncating to partial cache"
    );
    assert_eq!(
        incremental_fetch_days(early, late, -100, now_ts),
        None,
        "negative desired_start_ts must also trigger full fetch"
    );

    // 4. Finite lookback already covered by cached earliest_ts still uses small incremental delta
    let covered_start = early.unwrap() + 10 * 86400;
    let inc = incremental_fetch_days(early, late, covered_start, now_ts);
    assert!(
        inc.is_some_and(|d| d <= 15),
        "covered finite range should still use small incremental delta: {inc:?}"
    );
    partial.clear();
}

#[tokio::test]
async fn tearsheet_normalizes_unsorted_duplicate_timestamps_and_rejects_non_positive_equity() {
    // Part A: Direct library build_tearsheet parity between canonical sorted vs unsorted+duplicate inputs
    let canonical_pts = vec![
        (ts(2024, 1, 2), 100.0, 100.0),
        (ts(2024, 1, 31), 110.0, 104.0),
        (ts(2024, 2, 15), 88.0, 96.0),
        (ts(2024, 2, 29), 99.0, 99.0),
        (ts(2024, 3, 29), 112.0, 105.0),
        (ts(2024, 6, 28), 126.0, 110.0),
    ];
    let c_t: Vec<i64> = canonical_pts.iter().map(|p| p.0).collect();
    let c_e: Vec<f64> = canonical_pts.iter().map(|p| p.1).collect();
    let c_b: Vec<f64> = canonical_pts.iter().map(|p| p.2).collect();
    let expected = build_tearsheet(&c_t, &c_e, Some(&c_b), None);

    // Shuffled order + an earlier stale duplicate mark for 2024-02-15 (95.0 overridden by later 88.0)
    let messy_pts = vec![
        (ts(2024, 6, 28), 126.0, 110.0),
        (ts(2024, 2, 15), 95.0, 97.0), // stale duplicate — must be overridden by the later 2024-02-15 mark
        (ts(2024, 1, 2), 100.0, 100.0),
        (ts(2024, 3, 29), 112.0, 105.0),
        (ts(2024, 2, 15), 88.0, 96.0), // latest mark for 2024-02-15
        (ts(2024, 2, 29), 99.0, 99.0),
        (ts(2024, 1, 31), 110.0, 104.0),
    ];
    let m_t: Vec<i64> = messy_pts.iter().map(|p| p.0).collect();
    let m_e: Vec<f64> = messy_pts.iter().map(|p| p.1).collect();
    let m_b: Vec<f64> = messy_pts.iter().map(|p| p.2).collect();
    let normalized = build_tearsheet(&m_t, &m_e, Some(&m_b), None);

    assert_eq!(normalized["metrics"], expected["metrics"]);
    assert_eq!(normalized["monthly_returns"], expected["monthly_returns"]);
    assert_eq!(normalized["top_drawdowns"], expected["top_drawdowns"]);
    assert_eq!(normalized["underwater"], expected["underwater"]);
    assert!(
        normalized["metrics"]["cagr_pct"].as_f64().unwrap() > 0.0,
        "CAGR must stay positive and valid after chronological normalization"
    );

    // Part B: HTTP POST /api/quant/tearsheet validation & external benchmark alignment
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let mut c = Client::new(build_router(state));
    c.login_admin().await;

    // Out-of-order equity with external benchmark array + duplicate date
    let (st, api_res) = c
        .req(
            "POST",
            "/api/quant/tearsheet",
            Some(json!({
                "equity": [
                    { "date": "2024-06-28", "value": 126.0 },
                    { "date": "2024-02-15", "value": 95.0 },
                    { "date": "2024-01-02", "value": 100.0 },
                    { "date": "2024-03-29", "value": 112.0 },
                    { "date": "2024-02-15", "value": 88.0 },
                    { "date": "2024-02-29", "value": 99.0 },
                    { "date": "2024-01-31", "value": 110.0 }
                ],
                "benchmark": [110.0, 97.0, 100.0, 105.0, 96.0, 99.0, 104.0]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "normalized tearsheet failed: {api_res}");
    let api_m = api_res["metrics"].as_object().unwrap();
    let exp_m = expected["metrics"].as_object().unwrap();
    assert_eq!(api_m.len(), exp_m.len());
    for (k, ev) in exp_m {
        let av = api_m.get(k).unwrap_or_else(|| panic!("missing metric {k}"));
        if let (Some(a), Some(e)) = (av.as_f64(), ev.as_f64()) {
            assert!(
                (a - e).abs() < 1e-12,
                "metric {k} mismatch: api={a}, expected={e}"
            );
        } else {
            assert_eq!(av, ev, "metric {k} mismatch");
        }
    }
    assert_eq!(api_res["monthly_returns"], expected["monthly_returns"]);
    assert_eq!(api_res["top_drawdowns"], expected["top_drawdowns"]);

    // Reject zero or negative equity with 400 invalid_equity
    for bad_val in [0.0, -500.0] {
        let (st, err) = c
            .req(
                "POST",
                "/api/quant/tearsheet",
                Some(json!({
                    "equity": [
                        { "date": "2024-01-02", "value": 100.0 },
                        { "date": "2024-01-31", "value": bad_val }
                    ]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "expected 400 for equity={bad_val}: {err}");
        assert_eq!(err["error"], "invalid_equity");
    }

    // Reject duplicate-only timestamps (< 2 unique timestamps after dedup)
    let (st, err) = c
        .req(
            "POST",
            "/api/quant/tearsheet",
            Some(json!({
                "equity": [
                    { "date": "2024-01-02", "value": 100.0 },
                    { "date": "2024-01-02", "value": 105.0 }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "expected 400 for single unique date: {err}");
    assert_eq!(err["error"], "not_enough_data");
}
