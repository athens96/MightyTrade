use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::autotrade::protections;
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::market::models::Candle;
use mighty_trade_server::market::ohlcv_cache::{incremental_fetch_days, OhlcvCache};
use mighty_trade_server::market::research::classify_macro_temperature;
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

#[test]
fn changing_chart_length_keeps_mock_quotes_and_recent_closes_consistent() {
    use mighty_trade_server::market::{mock, models::{Interval, Market}};
    for (m, s) in [(Market::US, "MSFT"), (Market::KR, "005930")] {
        let quote = mock::get_quote(m, s);
        let daily = mock::get_candles(m, s, Interval::D1, 500);
        let short = mock::get_candles(m, s, Interval::D1, 70);
        assert_eq!(quote.price, daily.last().unwrap().close);
        assert_eq!(quote.prev_close, Some(daily[daily.len()-2].close));
        for (a, b) in daily.iter().rev().zip(short.iter().rev()) {
            assert_eq!((a.time, a.open, a.close, a.volume), (b.time, b.open, b.close, b.volume));
        }
    }
}

#[test]
fn sqlite_ohlcv_cache_persists_and_merges_incrementally() {
    let dir = tempfile::tempdir().unwrap();
    let base_ts = 1_704_153_600i64; // 2024-01-02 UTC
    let batch1: Vec<Candle> = (0..10)
        .map(|i| Candle {
            time: base_ts + i * 86400,
            open: 100.0 + i as f64,
            high: 105.0 + i as f64,
            low: 99.0 + i as f64,
            close: 102.0 + i as f64,
            volume: 100_000.0,
        })
        .collect();

    {
        let cache = OhlcvCache::open(dir.path()).unwrap();
        assert_eq!(cache.upsert_candles("KR", "005930", "1d", &batch1), 10);
        let invalid = [
            Candle { close: 1.0, ..batch1[0].clone() },
            Candle { open: 1.0, ..batch1[1].clone() },
            Candle { high: 1.0, ..batch1[2].clone() },
        ];
        assert_eq!(cache.upsert_candles("KR", "005930", "1d", &invalid), 0);
        let incomplete = Candle { volume: -1.0, ..batch1[1].clone() };
        assert_eq!(cache.upsert_candles("KR", "005930", "1d", &[incomplete]), 1);
        let kept = cache.load_candles("KR", "005930", "1d", None);
        assert_eq!(kept[0].close, 102.0);
        assert_eq!(kept[1].volume, 100_000.0);
        assert_eq!(kept[2].high, 107.0);
        assert!(cache.is_fresh("KR", "005930", "1d", 3600));
        assert_eq!(cache.earliest_ts("KR", "005930", "1d"), Some(base_ts));
        assert_eq!(cache.latest_ts("KR", "005930", "1d"), Some(base_ts + 9 * 86400));
    }

    // Reopen from disk to prove SQLite persistence, then apply overlapping incremental delta
    let cache = OhlcvCache::open(dir.path()).unwrap();
    let batch2: Vec<Candle> = (8..15)
        .map(|i| Candle {
            time: base_ts + i * 86400,
            open: 100.0 + i as f64,
            high: 106.0 + i as f64,
            low: 99.0 + i as f64,
            close: 103.5 + i as f64, // updated close on overlap + new bars 10..14
            volume: 120_000.0,
        })
        .collect();
    cache.upsert_candles("KR", "005930", "1d", &batch2);

    let loaded = cache.load_candles("KR", "005930", "1d", None);
    assert_eq!(loaded.len(), 15, "overlapping timestamps must deduplicate cleanly");
    assert!((loaded[8].close - 111.5).abs() < 1e-9, "overlap should update to latest value");
    assert_eq!(loaded[14].time, base_ts + 14 * 86400);

    let stats = cache.stats();
    assert_eq!(stats["total_bars"], 15);
    assert_eq!(stats["total_series"], 1);

    // Incremental fetch window returns small delta when cache already covers start_ts
    let inc = incremental_fetch_days(
        Some(base_ts),
        Some(base_ts + 14 * 86400),
        base_ts + 86400,
        base_ts + 20 * 86400,
    );
    assert_eq!(inc, Some(11));

    // Needs full fetch when requested start_ts is much earlier than cached earliest_ts
    let full = incremental_fetch_days(
        Some(base_ts + 100 * 86400),
        Some(base_ts + 150 * 86400),
        base_ts,
        base_ts + 155 * 86400,
    );
    assert_eq!(full, None);
}

#[test]
fn manual_earnings_are_not_overwritten_by_automatic_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let cache = OhlcvCache::open(dir.path()).unwrap();
    cache.set_earnings_date("KR", "005930", "2026-12-15", "manual");
    let original = cache.get_earnings_date("KR", "005930");
    cache.set_earnings_date("KR", "005930", "2026-12-23", "yahoo");
    assert_eq!(cache.get_earnings_date("KR", "005930"), original);
    cache.set_earnings_date("KR", "005930", "2026-12-16", "manual");
    assert_eq!(cache.get_earnings_date("KR", "005930").unwrap().0, "2026-12-16");
}

#[test]
fn missing_vix_is_not_a_normal_market_signal() {
    for vix in [None, Some(f64::NAN), Some(0.0), Some(-2.0)] {
        assert_eq!(classify_macro_temperature(vix).0, "unknown");
    }
}

#[test]
fn earnings_avoidance_guard_and_macro_temperature_work() {
    assert_eq!(classify_macro_temperature(Some(14.2)).0, "calm");
    assert_eq!(classify_macro_temperature(Some(19.5)).0, "neutral");
    assert_eq!(classify_macro_temperature(Some(27.0)).0, "caution");
    assert_eq!(classify_macro_temperature(Some(36.0)).0, "fear");

    // Guard validation accepts 0..=14 and rejects >14
    let ok = protections::validate_guard(Some(&json!({ "avoid_earnings_days": 3 }))).unwrap();
    assert_eq!(ok["avoid_earnings_days"], 3);
    assert!(protections::validate_guard(Some(&json!({ "avoid_earnings_days": 20 }))).is_err());

    // Inside [-3, +3] window blocks new entry
    let b1 = protections::check_earnings_avoidance(3, "2026-05-01", Some("2026-05-03"));
    assert!(b1.as_deref().unwrap().contains("D-2"));
    let b2 = protections::check_earnings_avoidance(3, "2026-05-03", Some("2026-05-03"));
    assert!(b2.as_deref().unwrap().contains("D-Day"));
    let b3 = protections::check_earnings_avoidance(3, "2026-05-05", Some("2026-05-03"));
    assert!(b3.as_deref().unwrap().contains("D+2"));

    // Outside window or disabled (0) allows entry
    assert!(protections::check_earnings_avoidance(3, "2026-04-20", Some("2026-05-03")).is_none());
    assert!(protections::check_earnings_avoidance(0, "2026-05-03", Some("2026-05-03")).is_none());
}

#[tokio::test]
async fn official_sources_are_private_validated_and_explicitly_simulated() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::new(Config::test_default(dir.path().to_path_buf())).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let mut c = Client::new(build_router(state));
    let paths = [
        "/api/market/orderbook?market=KR&symbol=005930",
        "/api/market/filings?market=US&symbol=brk.b",
        "/api/market/financials?market=KR&symbol=005930",
        "/api/market/treasury",
        "/api/market/economy",
    ];
    for path in paths {
        assert_eq!(c.req("GET", path, None).await.0, StatusCode::UNAUTHORIZED);
    }
    c.login_admin().await;
    for path in paths {
        let (status, value) = c.req("GET", path, None).await;
        assert_eq!(status, StatusCode::OK);
        if path.contains("orderbook") {
            assert_eq!(value["provider"], "mock");
            assert_eq!(value["symbol"], "005930");
            assert_eq!(value["orderbook"]["currency"], "KRW");
            assert_eq!(value["trades"], json!([]));
            let asks = value["orderbook"]["asks"].as_array().unwrap();
            let bids = value["orderbook"]["bids"].as_array().unwrap();
            assert_eq!(asks.len(), 10);
            assert_eq!(bids.len(), 10);
            assert!(asks[0]["price"].as_f64() > bids[0]["price"].as_f64());
            continue;
        }
        assert_eq!(value["source"], "mock");
        assert_eq!(value["status"], "mock");
        if path.contains("filings") {
            assert_eq!(value["symbol"], "BRK.B");
            assert!(value["data"][0]["url"].is_null());
        } else if path.contains("financials") {
            assert_eq!(value["data"]["periods"].as_array().unwrap().len(), 3);
            assert_eq!(value["data"]["currency"], "KRW");
        } else if path.contains("economy") {
            let series = value["data"]["series"].as_array().unwrap();
            assert_eq!(series.len(), 4);
            assert_eq!(series[0]["id"], "CUUR0000SA0");
            assert_eq!(series[3]["months"].as_array().unwrap().len(), 13);
        } else {
            assert_eq!(value["data"]["points"].as_array().unwrap().len(), 14);
        }
    }
    for path in [
        "/api/market/filings?market=KR&symbol=MSFT",
        "/api/market/financials?market=US&symbol=AA..B",
        "/api/market/financials?market=US&symbol=XYZ%2Fetc",
        "/api/market/filings?market=JP&symbol=000012",
    ] {
        assert_eq!(c.req("GET", path, None).await.0, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn public_headlines_are_independent_of_slow_research_and_require_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::new(Config::test_default(dir.path().to_path_buf())).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let mut c = Client::new(build_router(state));
    let url = "/api/market/news?market=US&symbol=aapl";
    assert_eq!(c.req("GET", url, None).await.0, StatusCode::UNAUTHORIZED);
    c.login_admin().await;
    let (status, data) = c.req("GET", url, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["symbol"], "AAPL");
    assert_eq!(data["market"], "US");
    assert_eq!(data["source"], "mock");
    assert_eq!(data["stale"], false);
    assert!(data["updated_at"].is_string());
    assert!(!data["news"].as_array().unwrap().is_empty());
    assert!(data.get("earnings").is_none() && data.get("macro").is_none());
    let (status, market) = c.req("GET", "/api/market/news?market=KR", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(market["symbol"].is_null());
    assert_eq!(market["source"], "mock");
    assert!(!market["news"].as_array().unwrap().is_empty());
    for path in [
        "/api/market/news?market=US&symbol=..",
        "/api/market/news?market=KR&symbol=AAPL",
        "/api/market/news?market=US&symbol=",
        "/api/market/news?market=JP",
    ] {
        assert_eq!(c.req("GET", path, None).await.0, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn research_hub_and_bot_earnings_guard_endpoints_work() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    state
        .ohlcv_cache
        .set_earnings_date("US", "NVDA", "2026-12-10", "manual");
    let mut c = Client::new(build_router(state));
    c.login_admin().await;

    let (st, macro_res) = c.req("GET", "/api/market/macro", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(macro_res["indicators"].as_array().unwrap().len(), 4);

    let (st, res) = c
        .req("GET", "/api/market/research?market=US&symbol=NVDA", None)
        .await;
    assert_eq!(st, StatusCode::OK, "research failed: {res}");
    assert_eq!(res["symbol"], "NVDA");
    assert_eq!(res["earnings"]["next_earnings_date"], "2026-12-10");
    assert_eq!(res["earnings"]["date_source"], "manual");
    assert_eq!(res["sources"]["news"], "mock");
    assert_eq!(res["sources"]["fundamentals"], "mock");
    let (bad, _) = c
        .req("GET", "/api/market/research?market=US&symbol=..", None)
        .await;
    assert_eq!(bad, StatusCode::BAD_REQUEST);
    assert!(!res["news"].as_array().unwrap().is_empty());
    assert!(res["macro"]["temperature"].is_string());

    let (st, stats) = c.req("GET", "/api/market/cache/stats", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(stats["total_bars"].is_number());

    // Create bot with avoid_earnings_days=3 and confirm persisted
    let (st, bot_res) = c
        .req(
            "POST",
            "/api/autotrade/bots",
            Some(json!({
                "kind": "single",
                "market": "US",
                "symbol": "NVDA",
                "strategy": "ma_cross",
                "capital": 10000,
                "guard": { "avoid_earnings_days": 3 }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "bot create failed: {bot_res}");
    assert_eq!(bot_res["bot"]["guard"]["avoid_earnings_days"], 3);
}
