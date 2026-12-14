use async_trait::async_trait;
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::{ApiError, ApiResult};
use mighty_trade_server::integrations::toss::TossHttpOverride;
use mighty_trade_server::market::models::Market;
use mighty_trade_server::state::AppState;
use mighty_trade_server::trading::orders;
use mighty_trade_server::users::credentials;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[derive(Clone, Copy)]
enum Reply {
    Accepted,
    Unknown,
    Empty,
    Rejected,
    WrongId,
}

struct Broker {
    sent: AtomicUsize,
    reply: Reply,
}

#[async_trait]
impl TossHttpOverride for Broker {
    async fn request(
        &self,
        method: &str,
        path: &str,
        _params: Option<&HashMap<String, String>>,
        payload: Option<&Value>,
        _seq: Option<i64>,
    ) -> ApiResult<Option<Value>> {
        assert_eq!(method, "POST");
        assert!(matches!(
            path,
            "/api/v1/orders" | "/api/v1/conditional-orders"
        ));
        let id = self.sent.fetch_add(1, Ordering::SeqCst);
        tokio::task::yield_now().await;
        let client_id = &payload.unwrap()["clientOrderId"];
        match self.reply {
            Reply::Accepted => Ok(Some(
                json!({"orderId": format!("ack-{id}"), "clientOrderId": client_id, "conditionalOrderId": format!("cond-{id}")}),
            )),
            Reply::Unknown => Err(ApiError::bad_gateway(
                "network",
                "simulated transport interruption",
            )),
            Reply::Rejected => Err(ApiError::bad_request(
                "order_invalid",
                "simulated rejection",
            )),
            Reply::Empty => Ok(None),
            Reply::WrongId => Ok(Some(json!({"orderId": "wrong", "clientOrderId": "other"}))),
        }
    }
}

const UID: &str = "test-trader";
const SOURCE: &str = "bot:test";
const CID: &str = "55663344998877665544332211001122";
const SECOND: &str = "55663344998877665544332211001123";

fn fixture(
    limit: usize,
    reply: Reply,
    storage: &str,
) -> (tempfile::TempDir, AppState, Arc<Broker>) {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = Config::test_default(tmp.path().to_path_buf());
    config.trading_max_orders_per_day = limit;
    config.storage_backend = storage.to_owned();
    let mut state = AppState::new(config).unwrap();
    let broker = Arc::new(Broker {
        sent: AtomicUsize::new(0),
        reply,
    });
    state.toss_override = Some(broker.clone());
    credentials::save_toss(&state, UID, "fixture", "fixture", Some(17));
    (tmp, state, broker)
}

fn order(id: &str) -> Value {
    json!({"market":"US","payload":{"symbol":"SPY","quantity":"2","side":"BUY","orderType":"LIMIT",
        "timeInForce":"DAY","price":"500","clientOrderId":id},"checks":{"estimated_value":1000.0}})
}

#[tokio::test]
async fn simultaneous_submissions_share_one_daily_slot() {
    for storage in ["sqlite", "json"] {
        let (_tmp, state, broker) = fixture(1, Reply::Accepted, storage);
        let (a, b) = (order(CID), order(SECOND));
        let (a, b) = tokio::join!(
            orders::submit(&state, &a, UID, SOURCE),
            orders::submit(&state, &b, UID, SOURCE)
        );
        assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
        let results = [a, b];
        assert_eq!(results.iter().filter(|v| v.is_ok()).count(), 1);
        assert_eq!(
            results.into_iter().find_map(Result::err).unwrap().code,
            "daily_order_limit"
        );
        assert_eq!(orders::today_order_count(&state, UID), 1);
    }
}

#[tokio::test]
async fn one_client_id_has_one_dispatch_even_in_flight_or_after_success() {
    let (_tmp, state, broker) = fixture(5, Reply::Accepted, "sqlite");
    let built = order(CID);
    let (a, b) = tokio::join!(
        orders::submit(&state, &built, UID, SOURCE),
        orders::submit(&state, &built, UID, SOURCE)
    );
    assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
    assert_ne!(a.is_ok(), b.is_ok());
    let duplicate = orders::submit(&state, &built, UID, SOURCE)
        .await
        .unwrap_err();
    assert_eq!(duplicate.code, "order_already_submitted");
    let mut conflict = built.clone();
    conflict["payload"]["side"] = json!("SELL");
    assert_eq!(
        orders::submit(&state, &conflict, UID, SOURCE)
            .await
            .unwrap_err()
            .code,
        "order_id_conflict"
    );
    assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn ambiguous_reply_never_means_success_or_automatic_resubmission() {
    for reply in [Reply::Unknown, Reply::Empty, Reply::WrongId] {
        let (_tmp, state, broker) = fixture(5, reply, "sqlite");
        let built = order(CID);
        let err = orders::submit(&state, &built, UID, SOURCE)
            .await
            .unwrap_err();
        assert_eq!(err.code, "order_unconfirmed");
        assert_eq!(
            state.store.get("orders", CID).unwrap()["submission"],
            "unconfirmed"
        );
        assert_eq!(orders::today_order_count(&state, UID), 1);
        let err = orders::submit(&state, &built, UID, SOURCE)
            .await
            .unwrap_err();
        assert_eq!(err.code, "order_unconfirmed");
        assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn explicit_rejection_releases_the_daily_slot_without_reusing_the_intent() {
    let (_tmp, state, broker) = fixture(1, Reply::Rejected, "sqlite");
    let built = order(CID);
    assert_eq!(
        orders::submit(&state, &built, UID, SOURCE)
            .await
            .unwrap_err()
            .code,
        "order_invalid"
    );
    assert_eq!(orders::today_order_count(&state, UID), 0);
    assert!(orders::submit(&state, &built, UID, SOURCE).await.is_err());
    assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn invalid_order_value_or_quantity_and_understated_limit_do_not_reach_broker() {
    let (_tmp, state, broker) = fixture(5, Reply::Accepted, "sqlite");
    for value in [0.0, f64::NAN, -1.0, f64::INFINITY] {
        assert!(orders::check_order_value(&state, Market::US, value).is_err());
    }
    for (path, value) in [
        ("/checks/estimated_value", json!(null)),
        ("/payload/quantity", json!("0")),
        ("/payload/quantity", json!("1.5")),
        ("/payload/clientOrderId", json!("")),
        ("/payload/price", json!("60000")),
    ] {
        let mut bad = order(CID);
        *bad.pointer_mut(path).unwrap() = value;
        assert!(
            orders::submit(&state, &bad, UID, SOURCE).await.is_err(),
            "{path}"
        );
    }
    assert_eq!(broker.sent.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn manual_reservation_and_bot_orders_share_the_exact_same_quota() {
    use mighty_trade_server::account::toss_account::submit_oco;
    use mighty_trade_server::autotrade::executor::send_conditional;
    let (_tmp, state, broker) = fixture(1, Reply::Accepted, "sqlite");
    let oco = json!({
        "market":"US", "checks":{"order_value":1000.0},
        "payload":{"clientOrderId":CID, "type":"OCO", "symbol":"SPY", "quantity":"2", "orderType":"LIMIT",
        "first":{"orderSide":"SELL","triggerPrice":"510","orderPrice":"510"},
        "second":{"orderSide":"SELL","triggerPrice":"480","orderPrice":"479"}}
    });
    let bot = json!({"id":"test","market":"US","user_id":UID,"symbol":"SPY"});
    let regular = order("12121212121212121212121212121212");
    let (a, b, c) = tokio::join!(
        submit_oco(&state, UID, &oco),
        send_conditional(&state, &bot, "SELL", 2, 480.0, "2030-01-01", SECOND),
        orders::submit(&state, &regular, UID, SOURCE)
    );
    assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
    assert_eq!([a, b, c].iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(orders::today_order_count(&state, UID), 1);
}

#[tokio::test]
async fn unreadable_journal_preserves_existing_data_and_refuses_to_send() {
    let (tmp, state, broker) = fixture(5, Reply::Accepted, "json");
    let file = tmp.path().join("orders.json");
    std::fs::write(&file, "{").unwrap();
    let e = orders::submit(&state, &order(CID), UID, SOURCE)
        .await
        .unwrap_err();
    assert_eq!(e.code, "order_storage_unavailable");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "{");
    assert_eq!(broker.sent.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn an_in_flight_reservation_survives_a_dropped_request_and_restart() {
    for storage in ["json", "sqlite"] {
        let (_tmp, state, broker) = fixture(4, Reply::Accepted, storage);
        let built = order(CID);
        {
            let mut pending = Box::pin(orders::submit(&state, &built, UID, SOURCE));
            assert!(futures_util::poll!(&mut pending).is_pending());
        }
        let mut reopened = AppState::new((*state.config).clone()).unwrap();
        reopened.toss_override = Some(broker.clone());
        let retry = orders::submit(&reopened, &built, UID, SOURCE)
            .await
            .unwrap_err();
        assert_eq!(retry.code, "order_unconfirmed");
        assert_eq!(orders::today_order_count(&reopened, UID), 1);
        assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn existing_journal_counts_only_this_user_and_this_day() {
    for storage in ["json", "sqlite"] {
        let (_tmp, state, broker) = fixture(2, Reply::Accepted, storage);
        for (id, user, date) in [
            ("old", UID, "2021-05-03".to_owned()),
            ("other", "another", orders::kst_today()),
            ("legacy", UID, orders::kst_today()),
        ] {
            state.store.put(
                "orders",
                id,
                json!({"user_id":user,"date":date,"kind":"order"}),
            );
        }
        assert_eq!(orders::today_order_count(&state, UID), 1);
        orders::submit(&state, &order(CID), UID, SOURCE)
            .await
            .unwrap();
        assert_eq!(
            orders::submit(&state, &order(SECOND), UID, SOURCE)
                .await
                .unwrap_err()
                .code,
            "daily_order_limit"
        );
        assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
    }
}

struct IncompleteQuote {
    quotes: Value,
    current: Value,
    sent: AtomicUsize,
}

#[async_trait]
impl TossHttpOverride for IncompleteQuote {
    async fn request(
        &self,
        method: &str,
        path: &str,
        _params: Option<&HashMap<String, String>>,
        _body: Option<&Value>,
        _seq: Option<i64>,
    ) -> ApiResult<Option<Value>> {
        if method == "POST" {
            self.sent.fetch_add(1, Ordering::SeqCst);
            return Ok(Some(json!({"orderId":"changed"})));
        }
        Ok(Some(match path {
            "/api/v1/prices" => self.quotes.clone(),
            "/api/v1/buying-power" => json!({"cashBuyingPower":999999}),
            "/api/v1/sellable-quantity" => json!({"sellableQuantity":3}),
            "/api/v1/orders/base" => self.current.clone(),
            _ => json!({}),
        }))
    }
}

#[tokio::test]
async fn mismatched_or_invalid_prices_cannot_be_order_references() {
    let (_tmp, mut state, _) = fixture(4, Reply::Accepted, "sqlite");
    for quotes in [
        json!([{"symbol":"QQQ","lastPrice":100}]),
        json!([{"symbol":"SPY","currency":"KRW","lastPrice":110}]),
        json!([{"symbol":"SPY","market":"KR","lastPrice":110}]),
        json!([{"symbol":"SPY","lastPrice":"NaN"}]),
        json!([{"symbol":"SPY","lastPrice":0}]),
    ] {
        state.toss_override = Some(Arc::new(IncompleteQuote {
            quotes: quotes.clone(),
            current: Value::Null,
            sent: AtomicUsize::new(0),
        }));
        state.toss_clients.clear();
        let body =
            json!({"market":"US","symbol":"SPY","side":"BUY","order_type":"MARKET","quantity":1});
        assert!(
            orders::build_order(&state, UID, &body).await.is_err(),
            "{quotes}"
        );
    }
}

#[tokio::test]
async fn an_unpriced_market_modification_cannot_skip_the_value_limit() {
    let (_tmp, mut state, _) = fixture(5, Reply::Accepted, "sqlite");
    let current = json!({"orderId":"base","status":"PENDING","side":"BUY","currency":"USD","orderType":"LIMIT","symbol":"SPY","price":1,"quantity":10});
    let broker = Arc::new(IncompleteQuote {
        quotes: json!([]),
        current,
        sent: AtomicUsize::new(0),
    });
    state.toss_override = Some(broker.clone());
    let result = orders::modify(&state, UID, "base", &json!({"order_type":"MARKET"})).await;
    assert_eq!(result.unwrap_err().code, "invalid_reference_price");
    assert_eq!(broker.sent.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn toss_does_not_replay_orders_on_expired_token_or_rate_limit() {
    use axum::{http::StatusCode, routing::post, Json, Router};
    use mighty_trade_server::integrations::toss::TossClient;
    let (_tmp, state, _) = fixture(3, Reply::Accepted, "sqlite");
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let app = Router::new()
        .route(
            "/oauth2/token",
            post(|| async { Json(json!({"access_token":"fixture", "expires_in":3600})) }),
        )
        .route(
            "/api/v1/orders",
            post(move || {
                let n = count.fetch_add(1, Ordering::SeqCst);
                async move {
                    if n == 0 {
                        (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({"error":{"code":"expired-token"}})),
                        )
                    } else {
                        (StatusCode::TOO_MANY_REQUESTS, Json(json!({})))
                    }
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = TossClient::new(
        format!("http://{addr}"),
        "fixture".into(),
        "fixture".into(),
        state.store.clone(),
        state.crypto.clone(),
        state.http.clone(),
        None,
    )
    .unwrap();
    for expected in [1, 2] {
        let result = client
            .request("POST", "/api/v1/orders", None, Some(&json!({})), Some(1))
            .await;
        assert!(result.is_err());
        assert_eq!(requests.load(Ordering::SeqCst), expected);
    }
    server.abort();
}

fn intraday_entry(id: &str) -> Value {
    let mut built = order(id);
    built["checks"]["intraday"] = json!(true);
    built
}

#[tokio::test]
async fn one_unresolved_bot_entry_blocks_new_ids_but_not_sells_or_other_instruments() {
    for backend in ["json", "sqlite"] {
        let (_tmp, state, broker) = fixture(10, Reply::Unknown, backend);
        let first = intraday_entry(CID);
        let second = intraday_entry(SECOND);
        for built in [&first, &second] {
            let error = orders::submit(&state, built, UID, SOURCE)
                .await
                .unwrap_err();
            assert_eq!(error.code, "order_unconfirmed");
        }
        assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
        assert_eq!(orders::today_order_count(&state, UID), 1);
        assert!(state.store.get("orders", SECOND).is_none());
        for (id, side, sym, source) in [
            (32, "SELL", "SPY", SOURCE),
            (33, "BUY", "QQQ", SOURCE),
            (34, "BUY", "SPY", "bot:other"),
        ] {
            let mut free = intraday_entry(&format!("{id:032x}"));
            free["payload"]["side"] = json!(side);
            free["payload"]["symbol"] = json!(sym);
            let _ = orders::submit(&state, &free, UID, source).await;
        }
        assert_eq!(broker.sent.load(Ordering::SeqCst), 4);
    }
}

#[tokio::test]
async fn racing_entries_with_different_ids_share_the_guard_until_submission_is_confirmed() {
    for backend in ["json", "sqlite"] {
        let (_tmp, state, broker) = fixture(5, Reply::Accepted, backend);
        let a = intraday_entry(CID);
        let b = intraday_entry(SECOND);
        let (first, other) = tokio::join!(
            orders::submit(&state, &a, UID, SOURCE),
            orders::submit(&state, &b, UID, SOURCE)
        );
        assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
        assert_ne!(first.is_ok(), other.is_ok());
        let fresh = intraday_entry("75663344998877665544332211001124");
        orders::submit(&state, &fresh, UID, SOURCE).await.unwrap();
        assert_eq!(broker.sent.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test]
async fn unresolved_entry_survives_a_server_restart_and_a_new_order_size() {
    for backend in ["sqlite", "json"] {
        let (_tmp, state, broker) = fixture(3, Reply::Empty, backend);
        let first = intraday_entry(CID);
        let _ = orders::submit(&state, &first, UID, SOURCE).await;
        let config = (*state.config).clone();
        drop(state);
        let mut restarted = AppState::new(config).unwrap();
        restarted.toss_override = Some(broker.clone());
        let mut later = intraday_entry(SECOND);
        later["payload"]["quantity"] = json!("1");
        let error = orders::submit(&restarted, &later, UID, SOURCE)
            .await
            .unwrap_err();
        assert_eq!(error.code, "order_unconfirmed");
        assert_eq!(broker.sent.load(Ordering::SeqCst), 1);
        assert_eq!(orders::today_order_count(&restarted, UID), 1);
    }
}

#[tokio::test]
async fn a_definitive_rejection_releases_the_intraday_entry_guard() {
    for backend in ["sqlite", "json"] {
        let (_tmp, state, broker) = fixture(1, Reply::Rejected, backend);
        for id in [CID, SECOND] {
            let result = orders::submit(&state, &intraday_entry(id), UID, SOURCE).await;
            assert_eq!(result.unwrap_err().code, "order_invalid");
        }
        assert_eq!(broker.sent.load(Ordering::SeqCst), 2);
        assert_eq!(orders::today_order_count(&state, UID), 0);
    }
}
