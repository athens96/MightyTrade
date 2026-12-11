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
use mighty_trade_server::quant::cpcv::{
    evaluate_multi_trial_cpcv, evaluate_single_equity_cpcv,
};
use mighty_trade_server::quant::portfolio::{
    discrete_allocation, empirical_cvar, get_model, herc_weights, ledoit_wolf_covariance,
    min_cvar_weights, AssetItem,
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
fn ledoit_wolf_shrinks_more_on_small_noisy_samples_and_is_symmetric_pd() {
    let make_rets = |m: usize| -> Vec<Vec<f64>> {
        (0..5usize)
            .map(|a| {
                (0..m)
                    .map(|t| {
                        let common = ((t as f64) * 0.21).sin() * 0.012;
                        let idio = (((t * (a + 3) + a * 17) as f64) * 0.37).cos() * 0.018;
                        common + idio
                    })
                    .collect()
            })
            .collect()
    };

    let (cov_short, delta_short) = ledoit_wolf_covariance(&make_rets(20));
    let (_cov_long, delta_long) = ledoit_wolf_covariance(&make_rets(250));

    assert!(delta_short > 0.0 && delta_short <= 1.0);
    assert!(delta_long >= 0.0 && delta_long <= 1.0);
    assert!(
        delta_short > delta_long,
        "short sample shrinkage ({delta_short}) should exceed long sample ({delta_long})"
    );
    for a in 0..5 {
        assert!(cov_short[a][a] > 0.0);
        for b in 0..5 {
            assert!((cov_short[a][b] - cov_short[b][a]).abs() < 1e-12);
        }
    }
}

#[test]
fn min_cvar_and_herc_defend_against_crash_tails_and_cluster_duplication() {
    let n = 180usize;
    let assets = vec![
        AssetItem { symbol: "CRASH".into(), name: "CrashStock".into(), role: "offensive".into(), weight: 25.0 },
        AssetItem { symbol: "TWIN_A".into(), name: "TwinA".into(), role: "offensive".into(), weight: 25.0 },
        AssetItem { symbol: "TWIN_B".into(), name: "TwinB".into(), role: "offensive".into(), weight: 25.0 },
        AssetItem { symbol: "SAFE".into(), name: "SafeBond".into(), role: "defensive".into(), weight: 25.0 },
    ];

    let mut closes: HashMap<String, Vec<f64>> = HashMap::new();
    let mut c_crash = vec![100.0];
    let mut c_ta = vec![100.0];
    let mut c_tb = vec![100.0];
    let mut c_safe = vec![100.0];
    for t in 1..n {
        // CRASH suffers severe -10% tail drops every 17 days
        let r_crash = if t % 17 == 0 { -0.10 } else { 0.004 + ((t as f64) * 0.3).sin() * 0.01 };
        // TWIN_A and TWIN_B move almost identically
        let common_stk = ((t as f64) * 0.25).sin() * 0.018 + 0.0005;
        let r_ta = common_stk + ((t as f64) * 1.1).cos() * 0.001;
        let r_tb = common_stk - ((t as f64) * 1.1).cos() * 0.001;
        // SAFE bond has tiny volatility & zero crash tail
        let r_safe = 0.0002 + ((t as f64) * 0.15).cos() * 0.0015;

        c_crash.push(c_crash[t - 1] * (1.0 + r_crash));
        c_ta.push(c_ta[t - 1] * (1.0 + r_ta));
        c_tb.push(c_tb[t - 1] * (1.0 + r_tb));
        c_safe.push(c_safe[t - 1] * (1.0 + r_safe));
    }
    closes.insert("CRASH".into(), c_crash);
    closes.insert("TWIN_A".into(), c_ta);
    closes.insert("TWIN_B".into(), c_tb);
    closes.insert("SAFE".into(), c_safe);

    // 1. min_cvar strictly reduces worst-5% CVaR compared to equal weight and caps max weight at 45%
    let cvar_spec = get_model("min_cvar").unwrap();
    let cvar_p = cvar_spec.resolve(Some(&json!({"lookback": 150, "confidence_pct": 95, "max_weight_pct": 45}))).unwrap();
    let w_cvar = min_cvar_weights(&closes, n - 1, &assets, &cvar_p);
    let sum_cvar: f64 = w_cvar.values().sum();
    assert!((sum_cvar - 1.0).abs() < 1e-6);
    for (k, &v) in &w_cvar {
        assert!(v >= -1e-9 && v <= 0.45 + 1e-6, "min_cvar {k}={v} out of [0, 0.45]");
    }
    assert!(
        w_cvar["SAFE"] > w_cvar["CRASH"],
        "min_cvar must allocate more to SAFE than CRASH: {w_cvar:?}"
    );

    // Compute realized portfolio CVaR_95 for min_cvar vs 1/N
    let port_cvar = |w: &HashMap<String, f64>| -> f64 {
        let mut s = Vec::new();
        for t in (n - 150)..n {
            let r: f64 = assets
                .iter()
                .map(|a| {
                    let cs = &closes[&a.symbol];
                    w[&a.symbol] * (cs[t] / cs[t - 1] - 1.0)
                })
                .sum();
            s.push(r);
        }
        empirical_cvar(&s, 0.05)
    };
    let eq_w: HashMap<String, f64> = assets.iter().map(|a| (a.symbol.clone(), 0.25)).collect();
    assert!(
        port_cvar(&w_cvar) < port_cvar(&eq_w),
        "min_cvar CVaR ({}) must be strictly lower than equal-weight ({})",
        port_cvar(&w_cvar),
        port_cvar(&eq_w)
    );

    // 2. HERC gives SAFE > CRASH and avoids over-allocating to correlated twins
    let herc_spec = get_model("herc").unwrap();
    let herc_p = herc_spec.resolve(Some(&json!({"vol_window": 120, "tail_risk": 1, "shrinkage": 1}))).unwrap();
    let w_herc = herc_weights(&closes, n - 1, &assets, &herc_p);
    let sum_herc: f64 = w_herc.values().sum();
    assert!((sum_herc - 1.0).abs() < 1e-6);
    assert!(
        w_herc["SAFE"] > w_herc["CRASH"],
        "HERC with tail_risk=1 must allocate more to SAFE than CRASH: {w_herc:?}"
    );
}

#[test]
fn discrete_allocation_reduces_idle_cash_below_naive_floor_without_overspending() {
    let mut weights = HashMap::new();
    weights.insert("069500".into(), 0.40);
    weights.insert("148070".into(), 0.35);
    weights.insert("132030".into(), 0.25);

    let mut prices = HashMap::new();
    prices.insert("069500".into(), 38_500.0);
    prices.insert("148070".into(), 112_000.0);
    prices.insert("132030".into(), 18_400.0);

    let names = HashMap::new();
    let capital = 1_000_000.0;
    let res = discrete_allocation(&weights, &prices, &names, capital, "KR", 0.015, 0.05);

    assert!(res.invested_amount <= capital + 1e-6, "must never overspend");
    assert!(
        res.leftover_cash < res.naive_leftover_cash,
        "optimized leftover ({}) should beat naive floor leftover ({})",
        res.leftover_cash,
        res.naive_leftover_cash
    );
    assert!(res.cash_utilization_pct > 97.0, "expected >97% utilization, got {}", res.cash_utilization_pct);
    assert!(res.cash_saved > 0.0);
}

#[test]
fn cpcv_distinguishes_robust_edge_from_overfit_strategies() {
    // 1. Single-series CPCV: steady trend vs one-time lucky spike
    let steady_eq: Vec<f64> = (0..260)
        .map(|i| 100.0 * (1.0 + 0.0012 * i as f64 + 0.003 * ((i as f64) * 0.4).sin()))
        .collect();
    let good = evaluate_single_equity_cpcv(&steady_eq, 6, 2, 5, 5);
    assert_eq!(good["available"], json!(true));
    assert_eq!(good["status"], json!("pass"), "steady trend should pass CPCV: {good}");
    assert!(good["pbo_pct"].as_f64().unwrap() <= 20.0);

    // One-time lucky spike in block 0, losing everywhere else
    let mut spike_eq = vec![100.0; 260];
    for i in 1..260 {
        spike_eq[i] = if i < 25 {
            spike_eq[i - 1] * 1.02
        } else {
            spike_eq[i - 1] * 0.9985
        };
    }
    let bad = evaluate_single_equity_cpcv(&spike_eq, 6, 2, 5, 5);
    assert_eq!(bad["status"], json!("fail"), "lucky-spike equity should fail CPCV: {bad}");
    assert!(bad["pbo_pct"].as_f64().unwrap() >= 50.0);

    // 2. Multi-trial CPCV: 1 genuine winner vs 5 pure noise/inverse candidates -> PBO == 0%
    let t_len = 240usize;
    let mut trials_good = Vec::new();
    // Trial 0: genuine consistent positive alpha across all 6 blocks
    trials_good.push(
        (0..t_len)
            .map(|t| 0.0025 + ((t as f64) * 0.5).sin() * 0.004)
            .collect::<Vec<f64>>(),
    );
    // Trials 1..6: pure zero-mean / negative drift noise
    for m in 1..6usize {
        trials_good.push(
            (0..t_len)
                .map(|t| -0.0005 + (((t * (m + 2) + m * 19) as f64) * 0.41).cos() * 0.01)
                .collect::<Vec<f64>>(),
        );
    }
    let mt_good = evaluate_multi_trial_cpcv(&trials_good, 6, 3, 5, 5);
    assert_eq!(mt_good["splits"], json!(20)); // C(6, 3) = 20
    assert_eq!(mt_good["status"], json!("pass"), "dominant real edge should pass PBO: {mt_good}");
    assert!(mt_good["pbo_pct"].as_f64().unwrap() <= 15.0);

    // Regime-overfit trials: each candidate spikes ONLY in 1 block and crashes in the other 5 blocks -> PBO high!
    let mut trials_overfit = Vec::new();
    for m in 0..6usize {
        let b_start = m * (t_len / 6);
        let b_end = (m + 1) * (t_len / 6);
        trials_overfit.push(
            (0..t_len)
                .map(|t| {
                    if t >= b_start && t < b_end {
                        0.03 + ((t as f64) * 0.7).sin() * 0.005
                    } else {
                        -0.006 + (((t + m * 11) as f64) * 0.3).cos() * 0.004
                    }
                })
                .collect::<Vec<f64>>(),
        );
    }
    let mt_bad = evaluate_multi_trial_cpcv(&trials_overfit, 6, 3, 5, 5);
    assert!(
        mt_bad["pbo_pct"].as_f64().unwrap() >= 50.0,
        "regime-overfit trials must yield high PBO >= 50%, got {mt_bad}"
    );
}

#[tokio::test]
async fn end_to_end_mt40_portfolio_allocate_and_cpcv_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::test_default(dir.path().to_path_buf());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let mut c = Client::new(build_router(state));
    c.login_admin().await;

    // 1. Models list includes min_cvar & herc
    let (st, models) = c.req("GET", "/api/quant/portfolio/models", None).await;
    assert_eq!(st, StatusCode::OK);
    let ids: Vec<&str> = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(ids.contains(&"min_cvar"));
    assert!(ids.contains(&"herc"));

    // 2. Portfolio backtest returns discrete_allocation + risk_audit.cpcv
    let (st, pb) = c
        .req(
            "POST",
            "/api/quant/portfolio/backtest",
            Some(json!({
                "market": "US",
                "model": "min_cvar",
                "period": "3y",
                "capital": 10000
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "min_cvar backtest failed: {pb}");
    assert!(pb["discrete_allocation"]["items"].as_array().unwrap().len() >= 2);
    assert_eq!(pb["risk_audit"]["cpcv"]["available"], json!(true));
    assert_eq!(pb["risk_audit"]["gates"].as_array().unwrap().len(), 6);

    // 3. Standalone /api/quant/portfolio/allocate live calculator
    let (st, alloc) = c
        .req(
            "POST",
            "/api/quant/portfolio/allocate",
            Some(json!({
                "market": "KR",
                "capital": 5_000_000,
                "weights": { "069500": 50, "148070": 30, "132030": 20 },
                "prices": { "069500": 37_500, "148070": 108_000, "132030": 17_800 }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "allocate failed: {alloc}");
    assert!(alloc["invested_amount"].as_f64().unwrap() <= 5_000_000.0);
    assert!(alloc["cash_utilization_pct"].as_f64().unwrap() > 95.0);

    // 4. Standalone /api/quant/cpcv multi-trial PBO endpoint
    let (st, cpcv_res) = c
        .req(
            "POST",
            "/api/quant/cpcv",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "period": "3y",
                "x": { "key": "fast", "start": 5, "stop": 20, "step": 5 },
                "y": { "key": "slow", "start": 30, "stop": 60, "step": 15 },
                "n_groups": 6,
                "k_test": 3
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "cpcv failed: {cpcv_res}");
    assert_eq!(cpcv_res["cpcv"]["available"], json!(true));
    assert_eq!(cpcv_res["cpcv"]["splits"], json!(20));
    assert!(cpcv_res["cpcv"]["pbo_pct"].is_number());

    // 5. Walk-forward automatically includes multi-trial CPCV PBO
    let (st, wf) = c
        .req(
            "POST",
            "/api/quant/walkforward",
            Some(json!({
                "market": "KR",
                "symbol": "005930",
                "strategy": "ma_cross",
                "period": "5y",
                "x": { "key": "fast", "start": 5, "stop": 15, "step": 5 },
                "objective": "sharpe",
                "min_trades": 1,
                "is_years": 2,
                "oos_months": 12,
                "mode": "rolling"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "walkforward failed: {wf}");
    assert_eq!(wf["cpcv"]["available"], json!(true));
    assert!(wf["cpcv"]["pbo_pct"].is_number());
}
