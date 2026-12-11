use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use http_body_util::BodyExt;
use mighty_trade_server::auth::google::{enforce_email_policy, GoogleUserInfo, GoogleVerifier};
use mighty_trade_server::auth::otp::{current_step, generate_totp_code};
use mighty_trade_server::autotrade::analytics;
use mighty_trade_server::autotrade::bots;
use mighty_trade_server::autotrade::exposure::{
    compute_scope_exposure, evaluate_buy_budget, ExposureGuardConfig,
};
use mighty_trade_server::build_router;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::quant::engine::{
    run_backtest, run_backtest_with_execution, Bars, Context, Costs, ExecutionModel, Order,
    RiskRules,
};
use mighty_trade_server::quant::factor_lab::{evaluate_factor_panel, get_factor};
use mighty_trade_server::quant::lookahead_audit::{
    audit_all_extractors_and_screener, audit_all_strategies, audit_engine_causality,
    synthetic_audit_bars,
};
use mighty_trade_server::quant::strategies::Strategy;
use mighty_trade_server::state::AppState;
use mighty_trade_server::trading::ticks;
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

/// Strategy that emits a limit buy on bar 10 at exact bar-11 low (exact touch -> should fill in legacy,
/// but NOT fill under strict_limit_fill) and a market buy on bar 20 / sell on bar 30.
struct LimitAndMarketProbe {
    exact_touch_price: f64,
}

impl Strategy for LimitAndMarketProbe {
    fn id(&self) -> &'static str {
        "probe_exec"
    }
    fn params_json(&self) -> Value {
        json!({})
    }
    fn warmup(&self) -> usize {
        5
    }
    fn prepare(&mut self, _bars: &Bars) {}
    fn on_bar(&self, i: usize, ctx: &Context) -> Vec<Order> {
        if i == 10 && !ctx.position.is_open() {
            vec![Order::limit("buy", self.exact_touch_price, None, "exact touch limit")]
        } else if i == 15 && ctx.position.is_open() {
            vec![Order::market("sell", "exit limit trade")]
        } else if i == 20 && !ctx.position.is_open() {
            vec![Order::market("buy", "market entry")]
        } else if i == 30 && ctx.position.is_open() {
            vec![Order::market("sell", "market exit")]
        } else {
            vec![]
        }
    }
}

#[test]
fn realistic_execution_models_dynamic_slippage_ticks_volume_cap_and_unfilled_limits() {
    let mut bars = synthetic_audit_bars(60, false);
    // Make bar 11 open above low and low equal to exact_touch_price
    bars.open[11] = 51_000.0;
    bars.low[11] = 50_000.0;
    bars.high[11] = 52_000.0;
    bars.close[11] = 51_500.0;
    // Make bar 21 thin volume so volume participation & dynamic impact clearly engage
    bars.open[21] = 50_123.0;
    bars.high[21] = 53_500.0;
    bars.low[21] = 48_500.0;
    bars.close[21] = 51_000.0;
    bars.volume[21] = 400.0; // 10% cap = 40 shares!

    let costs = Costs {
        commission_pct: 0.015,
        tax_pct: 0.20,
        slippage_pct: 0.05,
    };

    let mut s_leg = LimitAndMarketProbe { exact_touch_price: 50_000.0 };
    let legacy = run_backtest(
        &bars,
        &mut s_leg,
        10_000_000.0,
        costs,
        5,
        true,
        RiskRules::default(),
        None,
        "off",
    )
    .unwrap();
    // Legacy fills BOTH the exact-touch limit buy (bar 11) and market buy (bar 21) -> 2 trades
    assert_eq!(legacy["trades"].as_array().unwrap().len(), 2);

    let mut s_real = LimitAndMarketProbe { exact_touch_price: 50_000.0 };
    let exec = ExecutionModel::realistic_for("KR");
    let realistic = run_backtest_with_execution(
        &bars,
        &mut s_real,
        10_000_000.0,
        costs,
        5,
        true,
        RiskRules::default(),
        None,
        "off",
        &exec,
    )
    .unwrap();

    let stats = &realistic["execution_stats"];
    // Strict limit fill rejects exact-touch limit order on bar 11!
    assert_eq!(stats["unfilled_limit_orders"].as_u64().unwrap(), 1);
    let r_trades = realistic["trades"].as_array().unwrap();
    assert_eq!(r_trades.len(), 1, "only market trade should execute when exact-touch limit fails");

    // Volume participation cap (10% of 400 shares = 40 shares) capped the buy quantity!
    assert_eq!(r_trades[0]["qty"].as_f64().unwrap(), 40.0);
    assert_eq!(stats["volume_capped_fills"].as_u64().unwrap(), 1);

    // Effective slippage > naive 5 bps because of volatility spread + volume impact + KRX tick rounding
    assert!(
        stats["avg_effective_slippage_bps"].as_f64().unwrap() > 10.0,
        "expected dynamic slippage > 10 bps, got {}",
        stats["avg_effective_slippage_bps"]
    );

    // KRX tick rounding check on entry & exit prices
    let ep = r_trades[0]["entry_price"].as_f64().unwrap();
    let xp = r_trades[0]["exit_price"].as_f64().unwrap();
    assert_eq!(ep, ticks::round_price("KR", ep, "nearest"), "entry must sit on valid KRX tick");
    assert_eq!(xp, ticks::round_price("KR", xp, "nearest"), "exit must sit on valid KRX tick");
}

#[test]
fn lookahead_audit_passes_for_all_18_strategies_extractors_and_engine() {
    let strat_rep = audit_all_strategies();
    assert_eq!(strat_rep.total, 18);
    assert_eq!(strat_rep.failed, 0, "look-ahead failure: {:?}", strat_rep.items);

    let ext_rep = audit_all_extractors_and_screener();
    assert_eq!(ext_rep.failed, 0, "extractor look-ahead failure: {:?}", ext_rep.items);

    audit_engine_causality().expect("engine causality must hold");
}

#[test]
fn factor_lab_computes_ic_rank_ic_quintiles_monotonicity_and_turnover() {
    // Build 15 synthetic stocks with deterministic varying trends so momentum_quality has strong positive IC!
    let mut bars_map = HashMap::new();
    let mut name_map = HashMap::new();
    let n = 220usize;

    for idx in 0..15usize {
        let sym = format!("SYM{idx:02}");
        name_map.insert(sym.clone(), format!("테스트종목{idx:02}"));
        // Drift strictly increases with idx: -0.08%/day .. +0.20%/day -> persistent winners outperform!
        let drift = -0.0008 + (idx as f64) * 0.00020;
        let mut time = Vec::with_capacity(n);
        let mut open = Vec::with_capacity(n);
        let mut high = Vec::with_capacity(n);
        let mut low = Vec::with_capacity(n);
        let mut close = Vec::with_capacity(n);
        let mut volume = Vec::with_capacity(n);
        let mut px = 10_000.0 + (idx as f64) * 200.0;
        for d in 0..n {
            let ts = 1_704_067_200 + (d as i64) * 86_400;
            let wiggle = ((d * 7 + idx * 13) as f64).sin() * 0.003;
            let o = px;
            let c = (o * (1.0 + drift + wiggle)).max(100.0);
            let h = o.max(c) * 1.005;
            let l = o.min(c) * 0.995;
            time.push(ts);
            open.push(o);
            high.push(h);
            low.push(l);
            close.push(c);
            volume.push(100_000.0 + (idx as f64) * 5_000.0);
            px = c;
        }
        bars_map.insert(
            sym,
            Bars {
                time,
                open,
                high,
                low,
                close,
                volume,
            },
        );
    }

    let factor = get_factor("momentum_quality").unwrap();
    let rep = evaluate_factor_panel(factor, &bars_map, &name_map, &[5, 20], 5).unwrap();
    let hs = rep["horizons"].as_array().unwrap();
    assert_eq!(hs.len(), 2);
    let h5 = &hs[0];
    let h20 = &hs[1];
    assert!(
        h5["mean_rank_ic"].as_f64().unwrap() > 0.30,
        "persistent momentum panel should yield strong positive 5d RankIC, got {}",
        h5["mean_rank_ic"]
    );
    assert!(
        h20["mean_rank_ic"].as_f64().unwrap() > 0.50,
        "persistent momentum panel should yield very strong 20d RankIC, got {}",
        h20["mean_rank_ic"]
    );
    assert!(
        h5["long_short_spread_pct"].as_f64().unwrap() > 0.5,
        "Q5 - Q1 spread must be strongly positive, got {}",
        h5["long_short_spread_pct"]
    );
    assert!(
        h5["monotonicity"].as_f64().unwrap() >= 0.8,
        "quintile monotonicity should be near +1.0, got {}",
        h5["monotonicity"]
    );
    assert_eq!(rep["verdict"]["grade"].as_str().unwrap(), "STRONG");
}

#[test]
fn cross_bot_exposure_guard_enforces_symbol_sector_total_and_concurrent_limits() {
    // Two real KR bots:
    // Bot A holds 005930 (삼성전자, 반도체) = 3,000,000 KRW
    // Bot B holds 000660 (SK하이닉스, 반도체) = 2,000,000 KRW + pending BUY 005930 = 1,000,000 KRW
    // Total KR real capital = 10,000,000 KRW; total invested = 6,000,000 KRW (all in 반도체·IT부품!)
    let bot_a = json!({
        "id": "bot_a",
        "name": "스윙 A",
        "market": "KR",
        "symbol": "005930",
        "mode": "live",
        "capital": 5_000_000.0,
        "state": {
            "paper": { "position": { "qty": 0, "entry_price": 0.0 }, "pending": [] },
            "live": {
                "position": { "qty": 50, "entry_price": 60_000.0 },
                "last_price": 60_000.0,
                "pending": []
            }
        }
    });
    let bot_b = json!({
        "id": "bot_b",
        "name": "멀티단타 B",
        "market": "KR",
        "symbol": "MULTI",
        "mode": "semi",
        "capital": 5_000_000.0,
        "state": {
            "paper": { "positions": {}, "pending": [] },
            "live": {
                "positions": {
                    "000660": { "qty": 10, "entry_price": 200_000.0 }
                },
                "last_prices": { "000660": 200_000.0 },
                "pending": [
                    { "side": "BUY", "symbol": "005930", "qty": 16, "synced": 0.0, "signal_price": 62_500.0 }
                ]
            }
        }
    });
    // Paper bot holds 035420 = 4,000,000 -> MUST NOT leak into real exposure!
    let bot_paper = json!({
        "id": "bot_p",
        "name": "모의 C",
        "market": "KR",
        "symbol": "035420",
        "mode": "paper",
        "capital": 5_000_000.0,
        "state": {
            "paper": {
                "position": { "qty": 20, "entry_price": 200_000.0 },
                "last_price": 200_000.0,
                "pending": []
            },
            "live": { "position": { "qty": 0, "entry_price": 0.0 }, "pending": [] }
        }
    });

    let all = vec![bot_a, bot_b, bot_paper];
    let real_scope = compute_scope_exposure(&all, "KR", "real", None);
    assert_eq!(real_scope.bots_count, 2);
    assert_eq!(real_scope.held_symbols_count(), 2);
    // 005930 = 3,000,000 + pending 1,000,000 = 4,000,000
    assert!((real_scope.symbol_exposure["005930"] - 4_000_000.0).abs() < 1.0);
    // 000660 = 2,000,000
    assert!((real_scope.symbol_exposure["000660"] - 2_000_000.0).abs() < 1.0);
    // Paper symbol 035420 is NOT in real scope
    assert!(!real_scope.symbol_exposure.contains_key("035420"));

    // 1. Single-symbol cap = 4,500,000 -> buying 2,000,000 of 005930 gets capped to 500,000!
    let cfg_sym = ExposureGuardConfig {
        enabled: true,
        max_symbol_krw: 4_500_000.0,
        ..Default::default()
    };
    let d1 = evaluate_buy_budget(&cfg_sym, &real_scope, "005930", 2_000_000.0);
    assert!(d1.capped && !d1.blocked);
    assert!((d1.allowed_budget - 500_000.0).abs() < 1.0);

    // 2. Concurrent symbols limit = 2 -> buying a 3rd new symbol (035420) is blocked!
    let cfg_conc = ExposureGuardConfig {
        enabled: true,
        max_concurrent_symbols: 2,
        ..Default::default()
    };
    let d2 = evaluate_buy_budget(&cfg_conc, &real_scope, "035420", 1_000_000.0);
    assert!(d2.blocked && d2.allowed_budget == 0.0);
    // Adding to already-held 005930 is still allowed under concurrent limit alone
    let d2_ok = evaluate_buy_budget(&cfg_conc, &real_scope, "005930", 1_000_000.0);
    assert!(!d2_ok.blocked && d2_ok.allowed_budget == 1_000_000.0);

    // 3. Sector weight limit = 60% of 10M = 6M -> 반도체·IT부품 is already 6M -> buying another chip stock 042700 is blocked!
    let cfg_sec = ExposureGuardConfig {
        enabled: true,
        max_sector_weight_pct: 60.0,
        ..Default::default()
    };
    let d3 = evaluate_buy_budget(&cfg_sec, &real_scope, "042700", 1_000_000.0);
    assert!(d3.blocked && d3.allowed_budget == 0.0);
    // Buying 금융 (105560) is allowed!
    let d3_other = evaluate_buy_budget(&cfg_sec, &real_scope, "105560", 1_000_000.0);
    assert!(!d3_other.blocked && d3_other.allowed_budget == 1_000_000.0);

    // 4. Total invested cap = 6,300,000 -> caps any new buy to 300,000
    let cfg_tot = ExposureGuardConfig {
        enabled: true,
        max_total_invested_krw: 6_300_000.0,
        ..Default::default()
    };
    let d4 = evaluate_buy_budget(&cfg_tot, &real_scope, "105560", 1_000_000.0);
    assert!(d4.capped && (d4.allowed_budget - 300_000.0).abs() < 1.0);
}

#[tokio::test]
async fn end_to_end_mt41_apis_live_slippage_factor_lab_and_exposure_guard() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let state_ref = state.clone();
    let mut c = Client::new(build_router(state));
    c.login_admin().await;

    // 1. Seed a KR bot with live fill slippage records (10 bps, 14 bps, 18 bps -> avg 14 bps = 0.14%)
    let (st, created) = c
        .req(
            "POST",
            "/api/autotrade/bots",
            Some(json!({
                "name": "실전 슬리피지 테스트봇",
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "capital": 10_000_000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let bot_id = created["bot"]["id"].as_str().unwrap().to_string();
    let mut raw_bot = state_ref.store.get("bots", &bot_id).unwrap();
    for bps in [10.0_f64, 14.0, 18.0] {
        let rec = bots::record_live_slippage(
            &mut raw_bot["state"]["live"],
            "005930",
            "BUY",
            10.0,
            Some(70_000.0),
            70_000.0 * (1.0 + bps / 10_000.0),
            "2026-01-10",
        );
        assert!(rec.is_some());
    }
    bots::save(&state_ref, &mut raw_bot);

    // 2. Verify /api/quant/defaults includes live_slippage calibration = 14 bps (0.14%)
    let (st, defs) = c.req("GET", "/api/quant/defaults?market=KR", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(defs["live_slippage"]["has_live_data"], json!(true));
    assert_eq!(defs["live_slippage"]["sample_count"], json!(3));
    assert_eq!(defs["live_slippage"]["avg_slippage_bps"], json!(14.0));
    assert_eq!(defs["live_slippage"]["recommended_slippage_pct"], json!(0.14));

    // Also test pure calibration helper directly
    let cal_empty = analytics::compute_slippage_calibration(&[], "US");
    assert_eq!(cal_empty["has_live_data"], json!(false));

    // 3. Run backtest with realistic execution + use_live_slippage=true
    let (st, bt) = c
        .req(
            "POST",
            "/api/quant/backtest",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "period": "3y",
                "capital": 10_000_000,
                "commission_pct": 0.015,
                "tax_pct": 0.20,
                "slippage_pct": 0.05,
                "use_live_slippage": true,
                "execution": {
                    "realistic": true,
                    "tick_round": true,
                    "strict_limit_fill": true,
                    "max_participation_pct": 10.0
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bt["live_slippage_applied"], json!(true));
    assert_eq!(bt["costs"]["slippage_pct"], json!(0.14));
    assert_eq!(bt["execution_stats"]["realistic"], json!(true));

    // 4. Factor Lab catalog + offline mock validation
    let (st, cat) = c.req("GET", "/api/quant/factors/catalog", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cat["factors"].as_array().unwrap().len(), 10);

    let (st, fac) = c
        .req(
            "POST",
            "/api/quant/factors/validate",
            Some(json!({
                "market": "KR",
                "factor": "larry_low_noise",
                "universe": "kr_etf",
                "period": "1y",
                "horizons": [1, 5]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "factor validate failed: {fac}");
    assert_eq!(fac["horizons"].as_array().unwrap().len(), 2);
    assert!(fac["eval_dates"].as_u64().unwrap() >= 3);
    assert_eq!(fac["horizons"][0]["quintiles"].as_array().unwrap().len(), 5);

    // 5. Cross-Bot Exposure Guard GET / PUT + Overview integration
    let (st, eg_init) = c.req("GET", "/api/autotrade/exposure-guard", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(eg_init["config"]["enabled"], json!(false));

    let (st, eg_upd) = c
        .req(
            "PUT",
            "/api/autotrade/exposure-guard",
            Some(json!({
                "enabled": true,
                "enforce_paper": true,
                "max_symbol_krw": 3_000_000,
                "max_symbol_usd": 2000,
                "max_symbol_weight_pct": 25.0,
                "max_total_invested_krw": 15_000_000,
                "max_total_invested_usd": 10000,
                "max_concurrent_symbols": 8,
                "max_sector_weight_pct": 40.0
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(eg_upd["config"]["enabled"], json!(true));
    assert_eq!(eg_upd["config"]["max_concurrent_symbols"], json!(8));

    let (st, ov) = c.req("GET", "/api/autotrade/overview", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ov["exposure_guard"]["config"]["enabled"], json!(true));
    assert_eq!(ov["exposure_guard"]["config"]["max_sector_weight_pct"], json!(40.0));
}
