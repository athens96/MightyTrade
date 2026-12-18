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
use mighty_trade_server::integrations::kiwoom::KiwoomHttpOverride;
use mighty_trade_server::state::AppState;
use mighty_trade_server::users::credentials;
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

struct FakeKiwoom {
    calls: Mutex<Vec<(bool, String, String, Value)>>,
}

#[async_trait]
impl KiwoomHttpOverride for FakeKiwoom {
    async fn tr_post(
        &self,
        is_mock: bool,
        path: &str,
        api_id: &str,
        body: &Value,
        _cont_yn: &str,
        _next_key: &str,
    ) -> ApiResult<Value> {
        self.calls
            .lock()
            .push((is_mock, path.to_string(), api_id.to_string(), body.clone()));
        match api_id {
            "ka10001" => Ok(json!({
                "stk_cd": if body["stk_cd"] == "000111" { json!("005930") } else { body["stk_cd"].clone() },
                "stk_nm": "삼성전자",
                "cur_prc": "+72000",
                "upl_pric": "+93600",
                "lst_pric": "-50400",
            })),
            "usa10098" => Ok(json!({
                "list": [{ "stex_tp": "ND", "stk_cd": body["stk_cd"], "stk_nm": "애플", "stk_enm": "APPLE INC", "mkgb": "NASDAQ" }]
            })),
            "usa10099" => Ok(json!({
                "list": [
                    { "stex_tp": "ND", "stk_cd": "AAPL", "stk_nm": "애플", "stk_enm": "APPLE INC", "mkgb": "NASDAQ" },
                    { "stex_tp": "ND", "stk_cd": "NVDA", "stk_nm": "엔비디아", "stk_enm": "NVIDIA CORP", "mkgb": "NASDAQ" }
                ]
            })),
            "usa20100" if body["stk_cd"] == "NOPX" => Ok(json!({
                "stk_cd":"NOPX", "base_close_pric": "132.5", "cur_prc":"0"
            })),
            "usa20100" => Ok(json!({
                "stex_tp": "ND",
                "stk_cd": body["stk_cd"],
                "cur_prc": "+230.5000",
                "base_close_pric": "228.0000"
            })),
            "usa20101" => Ok(json!({
                "sel_1bid": "+230.5500", "sel_1bid_req": "40",
                "buy_1bid": "+230.4800", "buy_1bid_req": "55"
            })),
            "usa20151" => Ok(json!({
                "result_list": [{ "dt": "20261123", "cur_prc": "+230.5000", "pred_pre": "+2.5000", "acc_trde_qty": "45000000" }]
            })),
            "usa06011" => {
                assert_eq!(body["exrt_appl_tp"], json!("0"));
                Ok(json!({
                    "result_list": [
                        { "cntr_tm": "20261120093500", "bus_dt": "20261120", "open_pric": "230.1000", "high_pric": "230.6000", "low_pric": "230.0000", "cur_prc": "230.5000", "trde_qty": "12500" },
                        { "cntr_tm": "20261120093400", "bus_dt": "20261120", "open_pric": "229.8000", "high_pric": "230.2000", "low_pric": "229.7000", "cur_prc": "230.1000", "trde_qty": "9800" },
                    ]
                }))
            }
            "usa06012" => {
                assert_eq!(body["exrt_appl_tp"], json!("0"));
                Ok(json!({
                    "result_list": [
                        { "dt": "20261123", "open_pric": "228.5000", "high_pric": "231.2000", "low_pric": "227.9000", "cur_prc": "230.5000", "acc_trde_qty": "45000000" },
                        { "dt": "20261120", "open_pric": "226.0000", "high_pric": "229.0000", "low_pric": "225.5000", "cur_prc": "228.0000", "acc_trde_qty": "39000000" }
                    ]
                }))
            }
            "ka10081" => Ok(json!({
                "stk_dt_pole_chart_qry": [
                    { "dt": "20261123", "open_pric": "71500", "high_pric": "72500", "low_pric": "71200", "cur_prc": "+72000", "trde_qty": "1200000" },
                    { "dt": "20261120", "open_pric": "70500", "high_pric": "71500", "low_pric": "70000", "cur_prc": "+71000", "trde_qty": "980000" }
                ]
            })),
            "ka10004" => Ok(json!({
                "sel_fpr_bid": "+72100", "sel_fpr_req": "1500",
                "buy_fpr_bid": "+72000", "buy_fpr_req": "2100",
                "tot_sel_req": "1500", "tot_buy_req": "2100"
            })),
            "ka10003" => Ok(json!({
                "cntr_infr": [
                    { "tm": "110500", "cur_prc": "+72000", "cntr_trde_qty": "+25" }
                ]
            })),
            "ka10059" => Ok(json!({
                "stk_invsr_orgn": [
                    { "dt": "20261123", "ind_invsr": "-5000", "frgnr_invsr": "+3500", "orgn": "+1500" }
                ]
            })),
            "ka10099" => Ok(json!({
                "list": [
                    { "code": "005930", "name": "삼성전자" },
                    { "code": "000660", "name": "SK하이닉스" }
                ]
            })),
            "kt00018" => Ok(json!({
                "tot_evlt_amt": "720000",
                "tot_evlt_pl": "+20000",
                "tot_prft_rt": "+2.86",
                "acnt_evlu_remn_indv_tot": [{
                    "stk_cd": "A005930",
                    "stk_nm": "삼성전자",
                    "rmnd_qty": "10",
                    "pur_pric": "70000",
                    "cur_prc": "72000",
                    "evlt_amt": "720000",
                    "evltv_prft": "20000",
                    "prft_rt": "2.86"
                }]
            })),
            "kt00001" => Ok(json!({ "ord_alow_amt": "15000000" })),
            "ust21110" => Ok(json!({
                "result_list": [
                    { "crnc_code": "USD", "fc_ord_alowa": "8500.25", "fc_entra": "8500.25" }
                ]
            })),
            "ust21070" => Ok(json!({
                "tot_evlt_amt": "2305.00",
                "tot_pl_amt": "105.00",
                "result_list": [{
                    "stk_cd": "AAPL",
                    "frgn_stk_nm": "애플",
                    "poss_qty": "000000000010",
                    "sell_alowq": "000000000010",
                    "frgn_stk_book_uv": "220.0000",
                    "now_pric": "230.5000",
                    "evlt_amt": "2305.0000",
                    "pl_amt": "105.0000",
                    "pl_rt": "4.77"
                }]
            })),
            "ust21510" => Ok(json!({
                "result_lsit": [{
                    "ord_no": "KW-US-001",
                    "stk_cd": "AAPL",
                    "frgn_stk_nm": "애플",
                    "slby_tp": "2",
                    "slby_tp_nm": "매수",
                    "ord_qty": "000000000002",
                    "cntr_qty": "000000000000",
                    "ord_remnq": "000000000002",
                    "ord_uv": "230.5000",
                    "ord_stat": "접수",
                    "ord_time": "22:35:00"
                }]
            })),
            "kt10000" => Ok(json!({ "ord_no": "KW-KR-001" })),
            "ust20000" => Ok(json!({ "ord_no": "KW-US-001" })),
            "ust20003" => Ok(json!({ "ord_no": "KW-US-001" })),
            "kt10002" if body["mdfy_uv"] == "73000" => Ok(json!({})),
            "kt10002" => Ok(json!({ "ord_no": "KW-KR-EDIT" })),
            "kt10003" => Ok(json!({ "ord_no": "KW-KR-001" })),
            "ka10075" => Ok(json!({
                "oso": [{
                    "ord_no": "KW-KR-001",
                    "stk_cd": "A005930",
                    "stk_nm": "삼성전자",
                    "ord_qty": "5",
                    "oso_qty": "3",
                    "ord_pric": "72000",
                    "io_tp_nm": "매수",
                    "tm": "110600"
                }]
            })),
            "ka10076" => Ok(json!({
                "cntr": [{
                    "ord_no": "KW-KR-FILLED-1",
                    "stk_cd": "A005930",
                    "stk_nm": "삼성전자",
                    "ord_qty": "10",
                    "cntr_qty": "10",
                    "cntr_pric": "72500",
                    "ord_pric": "72000",
                    "io_tp_nm": "매수",
                    "ord_tm": "093105"
                }]
            })),
            _ => Ok(json!({})),
        }
    }

    async fn ws_conditions(&self, _is_mock: bool) -> ApiResult<Vec<(String, String)>> {
        Ok(vec![
            ("0".to_string(), "단기돌파검색".to_string()),
            ("1".to_string(), "외국인수급급증".to_string()),
        ])
    }

    async fn ws_condition_matches(&self, _is_mock: bool, _seq: &str) -> ApiResult<Vec<Value>> {
        Ok(vec![
            json!({ "9001": "A005930", "302": "삼성전자", "10": "+72000", "11": "+1000", "12": "+1.41", "13": "1200000" }),
            json!({ "9001": "A000660", "302": "SK하이닉스", "10": "+198000", "11": "+3500", "12": "+1.80", "13": "850000" }),
        ])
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
        let body = if let Some(v) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        } else {
            Body::empty()
        };
        let resp = self
            .app
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        for hv in resp.headers().get_all(header::SET_COOKIE) {
            if let Ok(s) = hv.to_str() {
                if let Some((kv, _)) = s.split_once(';') {
                    if let Some((k, v)) = kv.split_once('=') {
                        if v.is_empty() {
                            self.cookies.remove(k.trim());
                        } else {
                            self.cookies.insert(k.trim().to_string(), v.trim().to_string());
                        }
                    }
                }
            }
        }
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, val)
    }
}

#[tokio::test]
async fn kiwoom_rest_account_market_trading_and_conditions_e2e() {
    let tmp = tempfile::tempdir().unwrap();
    let mut cfg = Config::test_default(tmp.path().to_path_buf());
    cfg.market_providers.insert("KR".to_string(), "toss".to_string());
    cfg.market_providers.insert("US".to_string(), "toss".to_string());
    let mut state = AppState::new(cfg).unwrap();
    state.google_verifier = Arc::new(StaticGoogle);
    let fake_kw = Arc::new(FakeKiwoom {
        calls: Mutex::new(Vec::new()),
    });
    state.kiwoom_override = Some(fake_kw.clone());

    let app = build_router(state.clone());
    let mut c = Client::new(app);

    // 1. Admin login + OTP setup
    let (st, v) = c.req("POST", "/api/auth/google", Some(json!({ "credential": "admin" }))).await;
    assert_eq!(st, StatusCode::OK);
    let uid = v["user"]["id"].as_str().unwrap().to_string();
    let (st, enroll) = c.req("POST", "/api/auth/otp/setup", None).await;
    assert_eq!(st, StatusCode::OK);
    let secret = enroll["secret"].as_str().unwrap().to_string();
    let step0 = current_step(Utc::now());
    let code_login = generate_totp_code(&secret, step0 - 1).unwrap();
    let code_unlock = generate_totp_code(&secret, step0).unwrap();
    let (st, _) = c.req("POST", "/api/auth/otp/verify", Some(json!({ "code": code_login }))).await;
    assert_eq!(st, StatusCode::OK);

    // 2. Save Kiwoom mock credentials + verify overview & active broker switching
    credentials::save_kiwoom(&state, &uid, "kw_app_1234567890", "kw_sec_secret", "5012345610", true, true);
    let (st, ov) = c.req("GET", "/api/users/me/brokers", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ov["active_broker"], json!("kiwoom"));
    assert_eq!(ov["kiwoom"]["configured"], json!(true));
    assert_eq!(ov["kiwoom"]["is_mock"], json!(true));

    // Switching to unconfigured Toss should fail cleanly
    let (st, _) = c.req("PUT", "/api/users/me/broker/active", Some(json!({ "broker": "toss" }))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 3. Market candles, quote, orderbook, search, investor flow via Kiwoom
    let (st, candles) = c.req("GET", "/api/market/candles?market=KR&symbol=005930&interval=1d&limit=10", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(candles["provider"], json!("kiwoom"));
    assert_eq!(candles["candles"].as_array().unwrap().len(), 2);

    let (st, quote) = c.req("GET", "/api/market/quote?market=KR&symbol=005930", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(quote["quote"]["price"], json!(72000.0));

    let (st, book) = c.req("GET", "/api/market/orderbook?market=KR&symbol=005930", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(book["orderbook"]["asks"][0]["price"], json!(72100.0));
    assert_eq!(book["orderbook"]["bids"][0]["price"], json!(72000.0));
    assert_eq!(book["trades"][0]["volume"], json!(25.0));
    assert_eq!(book["trades"][0]["timestamp"], "110500");

    let (st, srch) = c.req("GET", "/api/market/search?market=KR&q=삼성", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(srch["items"][0]["symbol"], json!("005930"));

    // A broker reply cannot be relabelled as the requested symbol.
    let (st, _) = c.req("GET", "/api/market/quote?market=KR&symbol=000111", None).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    let (st, _) = c.req("GET", "/api/market/quote?market=US&symbol=NOPX", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "a previous close cannot stand in for a current price");
    let (st, mixed) = c.req("GET", "/api/market/quote?market=KR&symbol=0123A0", None).await;
    assert_eq!(st, StatusCode::OK, "an explicit market overrides a digits-only guess: {mixed}");
    assert_eq!(mixed["quote"]["currency"], "KRW");
    let (st, mixed) = c.req("GET", "/api/market/candles?market=KR&symbol=0123A0&interval=1d&limit=2", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mixed["candles"][1]["close"], 72000.);
    let (st, mixed) = c.req("GET", "/api/market/orderbook?market=KR&symbol=0123A0", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mixed["orderbook"]["asks"][0]["price"],72100.);

    // 3b. Official Kiwoom US stock candles (usa06012 daily + usa06011 minute), quote (usa20100), orderbook (usa20101), search (usa10099)
    let (st, us_candles) = c.req("GET", "/api/market/candles?market=US&symbol=AAPL&interval=1d&limit=10", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(us_candles["provider"], json!("kiwoom"));
    assert_eq!(us_candles["candles"].as_array().unwrap().len(), 2);
    assert_eq!(us_candles["candles"][1]["volume"], json!(45000000.0));

    let (st, us_min) = c.req("GET", "/api/market/candles?market=US&symbol=AAPL&interval=1m&limit=10", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(us_min["candles"].as_array().unwrap().len(), 2);
    assert_eq!(us_min["candles"][1]["close"], json!(230.5));

    let (st, us_quote) = c.req("GET", "/api/market/quote?market=US&symbol=AAPL", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(us_quote["quote"]["price"], json!(230.5));
    assert_eq!(us_quote["quote"]["change"], json!(2.5));
    assert_eq!(us_quote["quote"]["currency"], json!("USD"));

    let (st, us_book) = c.req("GET", "/api/market/orderbook?market=US&symbol=AAPL", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(us_book["orderbook"]["asks"][0]["price"], json!(230.55));
    assert_eq!(us_book["orderbook"]["bids"][0]["price"], json!(230.48));
    assert_eq!(us_book["trades"], json!([]), "a daily accumulated volume is not an individual trade");
    assert_eq!(us_book["provider"], "kiwoom");
    assert_eq!(us_book["market"], "US");
    assert_eq!(us_book["symbol"], "AAPL");

    let (st, us_srch) = c.req("GET", "/api/market/search?market=US&q=NVDA", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(us_srch["items"][0]["symbol"], json!("NVDA"));

    // 4. Account summary (KR + US holdings + USD buying power) & OCO graceful notice
    let (st, acc) = c.req("GET", "/api/account/summary", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(acc["broker"], json!("kiwoom"));
    assert_eq!(acc["kiwoom_mock"], json!(true));
    assert_eq!(acc["buying_power"]["KRW"], json!(15000000.0));
    assert_eq!(acc["buying_power"]["USD"], json!(8500.25));
    assert_eq!(acc["holdings"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(acc["holdings"]["items"][0]["symbol"], json!("005930"));
    assert_eq!(acc["holdings"]["items"][1]["symbol"], json!("AAPL"));

    let before = fake_kw.calls.lock().len();
    let (st, positions) = c.req("GET", "/api/account/positions", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(positions["broker"], "kiwoom");
    assert_eq!(positions["kiwoom_mock"], true);
    assert_eq!(positions["holdings"]["items"], json!([]));
    assert_eq!(fake_kw.calls.lock().len(), before);

    let (st, cond) = c.req("GET", "/api/account/conditional-orders?status=OPEN", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cond["items"].as_array().unwrap().len(), 0);

    // 5. Direct trading preview + OTP unlock + KR Buy + US Buy + Cancel via Kiwoom
    let (st, _) = c.req("POST", "/api/trading/unlock", Some(json!({ "otp_code": code_unlock }))).await;
    assert_eq!(st, StatusCode::OK);

    for (symbol, tif) in [("0012A0", "DAY"), ("005930", "OPG")] {
        let (st, _) = c.req("POST", "/api/trading/orders", Some(json!({
            "market":"KR","symbol":symbol,"side":"BUY","order_type":"LIMIT","time_in_force":tif,
            "quantity":1,"price":72000,"dry_run":false
        }))).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }
    assert!(!fake_kw.calls.lock().iter().any(|(_, path, _, _)| path.ends_with("/ordr")));
    let (st, ord_kr) = c.req(
        "POST",
        "/api/trading/orders",
        Some(json!({
            "market": "KR",
            "symbol": "005930",
            "side": "BUY",
            "order_type": "LIMIT",
            "quantity": 5,
            "price": 72000,
            "dry_run": false
        })),
    ).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ord_kr["result"]["orderId"], json!("KW-KR-001"));
    assert_eq!(ord_kr["destination"], "kiwoom_mock");

    let (st, ord_us) = c.req(
        "POST",
        "/api/trading/orders",
        Some(json!({
            "market": "US",
            "symbol": "AAPL",
            "side": "BUY",
            "order_type": "LIMIT",
            "quantity": 2,
            "price": 230.5,
            "dry_run": false
        })),
    ).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ord_us["result"]["orderId"], json!("KW-US-001"));

    let (st, open) = c.req("GET", "/api/trading/orders?status=OPEN", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(open["items"].as_array().unwrap().len(), 2);
    assert_eq!(open["items"][0]["orderId"], json!("KW-KR-001"));
    assert_eq!(open["items"][0]["destination"], "kiwoom_mock");
    let (st, sent) = c.req("GET", "/api/trading/submissions", None).await;
    assert_eq!(st, StatusCode::OK);
    let submissions = sent["items"].as_array().unwrap();
    assert_eq!(submissions.len(), 2);
    assert!(submissions.iter().all(|r| r["destination"] == "kiwoom_mock"));
    assert_eq!(open["items"][1]["orderId"], json!("KW-US-001"));

    // The order was for five shares. Two have already traded.
    assert_eq!(open["items"][0]["filledQuantity"], 2.0);
    assert!(open["items"][0]["execution"]["averageFilledPrice"].is_null());
    let edit_token = &open["items"][0]["edit_token"];
    assert!(edit_token.is_string());
    let (st, invalid) = c.req("POST", "/api/trading/orders/KW-US-001/cancel", Some(json!({"edit_token":edit_token}))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(invalid["error"], "stale_order");
    let (st, changed) = c.req("POST", "/api/trading/orders/KW-KR-001/modify", Some(json!({"price":72100, "edit_token":edit_token}))).await;
    assert_eq!(st, StatusCode::OK, "{changed}");
    let sent_qty = fake_kw.calls.lock().iter().find(|(_, _, id, _)| id == "kt10002")
        .map(|(_, _, _, req)| req["mdfy_qty"].clone()).unwrap();
    assert_eq!(sent_qty, "3", "never increase the order by re-adding filled shares");
    for (id, body) in [
        ("KW-KR-001", json!({"price":72100,"quantity":4})),
        ("KW-US-001", json!({"price":231.5,"quantity":1})),
        ("KW-KR-FILLED-1", json!({"price":72100})),
    ] {
        let (st, _) = c.req("POST", &format!("/api/trading/orders/{id}/modify"), Some(body)).await;
        assert!(st.is_client_error(), "unexpected result {st}");
    }
    assert_eq!(fake_kw.calls.lock().iter().filter(|(_, _, id, _)| id == "kt10002" || id == "ust20002").count(), 1);
    let (st, missing) = c.req("POST", "/api/trading/orders/KW-KR-001/modify", Some(json!({"price":73000}))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(missing["error"], "order_unconfirmed");
    for id in ["missing", "KW-KR-FILLED-1"] {
        let (st, _) = c.req("POST", &format!("/api/trading/orders/{id}/cancel"), None).await;
        assert!(st.is_client_error());
    }
    assert!(!fake_kw.calls.lock().iter().any(|(_, _, id, _)| id == "kt10003" || id == "ust20003"));

    let (st, canceled) = c.req("POST", "/api/trading/orders/KW-KR-001/cancel", Some(json!({"edit_token": edit_token}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(canceled["result"]["status"], json!("CANCELED"));

    let (st, canceled_us) = c.req("POST", "/api/trading/orders/KW-US-001/cancel", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(canceled_us["result"]["status"], json!("CANCELED"));

    // 6. Phase 3: Kiwoom HTS Condition Search (CNSRLST / CNSRREQ)
    let (st, clist) = c.req("GET", "/api/kiwoom/conditions", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(clist["count"], json!(2));
    assert_eq!(clist["items"][0]["name"], json!("단기돌파검색"));

    let (st, cmatches) = c.req("GET", "/api/kiwoom/conditions/0/matches", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cmatches["count"], json!(2));
    assert_eq!(cmatches["items"][0]["symbol"], json!("005930"));
    assert_eq!(cmatches["items"][0]["price"], json!(72000.0));

    // 7. Pro daytrade bots: Kiwoom condition + strength scalping bot & pro strategies
    let (st, scalp_created) = c.req(
        "POST",
        "/api/autotrade/bots",
        Some(json!({
            "kind": "scalp",
            "market": "KR",
            "source": "kiwoom_condition",
            "condition_seq": "0",
            "condition_name": "단기돌파검색",
            "min_strength": 110,
            "min_gain_pct": 0.5,
            "max_gain_pct": 22.0,
            "above_vwap": false,
            "take_profit_pct": 2.0,
            "stop_loss_pct": 1.0,
            "trailing_stop_pct": 0.8,
            "max_positions": 1,
            "max_trades_per_day": 5,
            "entry_window_mins": 0,
            "capital": 3000000
        })),
    ).await;
    assert_eq!(st, StatusCode::OK, "scalp create failed: {scalp_created}");
    assert_eq!(scalp_created["bot"]["kind"], json!("scalp"));
    assert_eq!(scalp_created["bot"]["category"], json!("scalp"));
    let scalp_id = scalp_created["bot"]["id"].as_str().unwrap().to_string();

    let (st, scalp_eval) = c.req("POST", &format!("/api/autotrade/bots/{scalp_id}/evaluate"), None).await;
    assert_eq!(st, StatusCode::OK, "scalp evaluate failed: {scalp_eval}");
    let cands = scalp_eval["candidates"].as_array().unwrap();
    assert!(!cands.is_empty(), "scalp candidates should include condition matches");
    assert_eq!(cands[0]["qualified"], json!(true));
    assert!(!scalp_eval["orders"].as_array().unwrap().is_empty());

    // Execute 1 paper scalp tick directly (even outside real KST market hours)
    let mut scalp_bot = mighty_trade_server::autotrade::bots::get(&state, &uid, &scalp_id).unwrap();
    let now_u = Utc::now();
    let run_res = mighty_trade_server::autotrade::scalp::run_intraday(
        &state,
        &mut scalp_bot,
        &now_u.date_naive().to_string(),
        now_u,
        now_u - chrono::Duration::minutes(15),
        now_u + chrono::Duration::hours(4),
    )
    .await
    .unwrap();
    assert_eq!(run_res["entries"], json!(1));
    assert!(mighty_trade_server::autotrade::bots::has_open_position(&scalp_bot, Some("paper")));

    // Pro single-stock daytrade bot creation (vwap_pullback & closing_bet)
    for sid in ["vwap_pullback", "hod_breakout", "red_to_green", "closing_bet"] {
        let (st, b) = c.req(
            "POST",
            "/api/autotrade/bots",
            Some(json!({
                "kind": "single",
                "market": "KR",
                "symbol": "005930",
                "strategy": sid,
                "capital": 2000000
            })),
        ).await;
        assert_eq!(st, StatusCode::OK, "create bot {sid} failed: {b}");
        assert_eq!(b["bot"]["category"], json!("daytrade"));
    }

    // Verify overview includes scalp & daytrade bots cleanly
    let (st, ov_auto) = c.req("GET", "/api/autotrade/overview", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ov_auto["total_bots"], json!(5));

    // MT-33: Kiwoom CLOSED orders expose nested `execution` AND reconcile_live syncs fills properly
    let (st, closed_orders) = c.req("GET", "/api/trading/orders?status=CLOSED", None).await;
    assert_eq!(st, StatusCode::OK);
    let kw_filled = closed_orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["orderId"] == json!("KW-KR-FILLED-1"))
        .expect("expected KW-KR-FILLED-1 in closed orders");
    assert_eq!(kw_filled["execution"]["filledQuantity"], json!(10.0));
    assert_eq!(kw_filled["execution"]["averageFilledPrice"], json!(72500.0));

    let single_bots = mighty_trade_server::autotrade::bots::list_for(&state, &uid);
    let mut single_bot = single_bots
        .into_iter()
        .find(|b| b["kind"] == json!("single"))
        .unwrap();
    single_bot["mode"] = json!("live");
    single_bot["state"]["live"]["pending"] = json!([{
        "kind": "order",
        "id": "KW-KR-FILLED-1",
        "symbol": "005930",
        "side": "BUY",
        "qty": 10,
        "date": "2026-12-03",
        "synced": 0.0,
        "signal_price": 72000.0
    }]);
    let changed = mighty_trade_server::autotrade::executor::reconcile_live(
        &state,
        &mut single_bot,
        "2026-12-03",
    )
    .await
    .unwrap();
    assert!(changed, "Kiwoom filled order must reconcile into single bot live state");
    assert_eq!(single_bot["state"]["live"]["position"]["qty"], json!(10.0));
    assert_eq!(single_bot["state"]["live"]["position"]["entry_price"], json!(72500.0));
    assert_eq!(single_bot["state"]["live"]["last_price"], json!(72500.0));
    assert!(single_bot["state"]["live"]["pending"].as_array().unwrap().is_empty());

    // Verify all TR calls used mock mode as configured and hit official KR + US TR IDs
    let before = {
        let calls = fake_kw.calls.lock();
        assert!(calls.iter().all(|(is_mock, _, _, _)| *is_mock));
        for tr in [
            "kt10000", "kt10003", "usa10098", "usa10099", "usa20100", "usa20101", "usa20151",
            "usa06011", "usa06012", "ust21070", "ust21110", "ust21510", "ust20000", "ust20003",
        ] {
            assert!(calls.iter().any(|(_, _, id, _)| id == tr), "missing expected TR {tr}");
        }
        calls.len()
    };

    // The HTTP override also models switching to a real account. Only read its positions.
    credentials::save_kiwoom(&state, &uid, "fixture-live", "fixture-secret", "1234", false, true);
    let (st, live) = c.req("GET", "/api/account/positions", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(live["kiwoom_mock"], false);
    assert_eq!(live["warnings"], json!([]));
    let items = &live["holdings"]["items"];
    assert_eq!(items[0]["lastPrice"], 72000.0);
    assert_eq!(items[1]["currency"], "USD");
    assert_eq!(items[1]["averagePurchasePrice"], 220.0);
    assert_eq!(items[1]["lastPrice"], 230.5);
    let calls = fake_kw.calls.lock();
    let reads: Vec<_> = calls[before..].iter().map(|r| (r.0, r.2.as_str())).collect();
    assert_eq!(reads, [(false, "kt00018"), (false, "ust21070")]);
}
