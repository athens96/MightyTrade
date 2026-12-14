//! Synthetic broker clock and prices only. The read-only fixture rejects any order.
//! The dispatch tests use a separate in-memory recorder that never makes network requests.
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use mighty_trade_server::autotrade::{bots, executor, multi_daytrade, semi};
use mighty_trade_server::config::Config;
use mighty_trade_server::errors::ApiResult;
use mighty_trade_server::integrations::toss::TossHttpOverride;
use mighty_trade_server::market::models::Market;
use mighty_trade_server::state::AppState;
use mighty_trade_server::users::credentials;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
};

const SYMBOL: &str = "005930";
const STEP: i64 = 900;
const UID: &str = "sample-owner";
struct Feed {
    start: DateTime<Utc>,
    elapsed: i64,
    missing_closing_bars: Option<i64>,
    price: AtomicI64,
    delay: AtomicI64,
    historical_only: std::sync::atomic::AtomicBool,
}
impl Feed {
    fn today(&self) -> String {
        Market::KR.local_date(self.start).to_string()
    }
    fn end(&self) -> DateTime<Utc> {
        self.start + Duration::minutes(390)
    }
    fn set(&self, price: i64) {
        self.price.store(price, Ordering::Relaxed)
    }
    async fn multi(&self, state: &AppState, bot: &mut Value) -> Value {
        multi_daytrade::run_step(
            state,
            bot,
            &self.today(),
            Utc::now(),
            self.start,
            self.end(),
            false,
        )
        .await
        .unwrap()
    }
    async fn single(&self, state: &AppState, bot: &mut Value) -> Value {
        executor::run_intraday(
            state,
            bot,
            &self.today(),
            Utc::now(),
            self.start,
            self.end(),
        )
        .await
        .unwrap()
    }
}

#[async_trait]
impl TossHttpOverride for Feed {
    async fn request(
        &self,
        method: &str,
        path: &str,
        _params: Option<&HashMap<String, String>>,
        _body: Option<&Value>,
        _seq: Option<i64>,
    ) -> ApiResult<Option<Value>> {
        assert_eq!(method, "GET", "unexpected broker write {path}");
        let price = self.price.load(Ordering::Relaxed);
        let time = match self.delay.load(Ordering::Relaxed) {
            -1 => self.start + Duration::seconds(self.elapsed * STEP - 1),
            delay => Utc::now() - Duration::seconds(delay),
        };
        Ok(Some(match path {
            "/api/v1/market-calendar/KR" => json!({
                "previousBusinessDay": {
                    "date":Market::KR.local_date(self.start - Duration::days(1)).to_string(),
                    "integrated":{"regularMarket":{
                        "startTime":(self.start-Duration::days(1)).to_rfc3339(),
                        "endTime":(self.end()-Duration::days(1)).to_rfc3339()
                    }}
                }, "today":{"date":self.today(),"integrated":{
                "regularMarket":{"startTime":self.start.to_rfc3339(),"endTime":self.end().to_rfc3339()}}}}),
            "/api/v1/prices" => json!([{"symbol":SYMBOL,"lastPrice":price,"name":"가상 종목",
                "prevClose":10100,"openPrice":10100,"lowPrice":9800,"highPrice":10600,"timestamp":time.to_rfc3339()}]),
            "/api/v1/commissions" | "/api/v1/stocks" => json!([]),
            "/api/v1/candles" if self.missing_closing_bars.is_some() => {
                let gap = self.missing_closing_bars.unwrap();
                let row = |t: DateTime<Utc>, [o, h, l, c, v]: [i64; 5]| {
                    json!({"timestamp":t.to_rfc3339(),"openPrice":o,
                    "highPrice":h,"lowPrice":l,"closePrice":c,"volume":v})
                };
                let mut rows: Vec<_> = (0..=78 - gap)
                    .map(|i| {
                        row(
                            self.start - Duration::days(1) + Duration::seconds(i * 300),
                            [10000, 10000, 10000, 10000, 10000],
                        )
                    })
                    .collect();
                rows.push(row(
                    self.end() - Duration::days(1) + Duration::hours(1),
                    [12000, 12000, 12000, 12000, 10000],
                ));
                for (i, values) in [
                    [9940, 9960, 9880, 9910, 15000],
                    [9910, 9950, 9890, 9940, 14000],
                    [9950, 10120, 9940, 10100, 28000],
                    [10100, 10100, 10100, 10100, 1000],
                ]
                .into_iter()
                .enumerate()
                {
                    rows.push(row(self.start + Duration::seconds(i as i64 * 300), values));
                }
                json!({"symbol":SYMBOL,"candles":rows})
            }
            "/api/v1/candles" => {
                let row = |t: DateTime<Utc>| {
                    json!({"timestamp":t.to_rfc3339(),"openPrice":10100,
                    "highPrice":10500,"lowPrice":9900,"closePrice":10100,"volume":50000})
                };
                let mut rows: Vec<_> = (0..26)
                    .map(|i| row(self.start - Duration::days(1) + Duration::seconds(i * STEP)))
                    .collect();
                if self.historical_only.load(Ordering::Relaxed) {
                    return Ok(Some(json!({"symbol":SYMBOL,"candles":rows})));
                }
                rows.extend(
                    (0..self.elapsed).map(|i| row(self.start + Duration::seconds(i * STEP))),
                );
                rows.push(json!({"timestamp":(self.start+Duration::seconds(self.elapsed*STEP)).to_rfc3339(),
                    "openPrice":price,"highPrice":price,"lowPrice":price,"closePrice":price,"volume":1000}));
                json!({"symbol":SYMBOL,"candles":rows})
            }
            _ => panic!("unexpected broker read {path}"),
        }))
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    state: AppState,
    feed: Arc<Feed>,
}
fn fixture(elapsed: i64, price: i64) -> Fixture {
    fixture_with_history(elapsed, price, None)
}
fn fixture_with_history(elapsed: i64, price: i64, missing_closing_bars: Option<i64>) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let mut cfg = Config::test_default(tmp.path().to_path_buf());
    cfg.market_providers.insert("KR".into(), "toss".into());
    let mut state = AppState::new(cfg).unwrap();
    let step = if missing_closing_bars.is_some() {
        300
    } else {
        STEP
    };
    let start =
        DateTime::from_timestamp((Utc::now().timestamp() / step - elapsed) * step, 0).unwrap();
    let feed = Arc::new(Feed {
        start,
        elapsed,
        missing_closing_bars,
        price: price.into(),
        delay: 0.into(),
        historical_only: false.into(),
    });
    state.toss_override = Some(feed.clone());
    credentials::save_toss(&state, UID, "sample", "dummy-test-key", Some(1));
    Fixture {
        _dir: tmp,
        state,
        feed,
    }
}
fn bot(multi: bool) -> Value {
    let empty = if multi {
        multi_daytrade::empty_state
    } else {
        bots::empty_state
    };
    json!({"id":"testbot","name":"가상 개장 범위","user_id":UID,"mode":"paper","enabled":true,"market":"KR",
        "kind":if multi{"multi_daytrade"}else{"single"},"strategy":"orb_breakout","symbol":SYMBOL,
        "capital":1_000_000,"extractor":"custom_list","custom_symbols":[SYMBOL],"max_positions":1,
        "state":{"paper":empty(1_000_000.),"live":empty(1_000_000.)}})
}
fn hold(bot: &mut Value, multi: bool) {
    let pos = json!({"qty":10,"entry_price":10500.,"peak_price":10500.,"entry_date":"previous"});
    if multi {
        bot["state"]["paper"]["positions"][SYMBOL] = pos
    } else {
        bot["state"]["paper"]["position"] = pos
    }
}

#[tokio::test]
async fn price_changes_within_the_same_candle_gate_entries_and_exits() {
    let Fixture { state, feed, _dir } = fixture(2, 10100);
    let mut b = bot(true);
    let tick = feed.multi(&state, &mut b).await;
    assert_eq!(tick["entries"], 0);
    assert_eq!(b["state"]["paper"]["last_candidates"][0]["signal"], "watch");
    feed.set(10600);
    let tick = feed.multi(&state, &mut b).await;
    assert_eq!(tick["entries"], 1, "{tick}");
    assert!(bots::has_open_position(&b, Some("paper")));
    assert!(
        b["state"]["paper"]["positions"][SYMBOL]["entry_price"]
            .as_f64()
            .unwrap()
            >= 10600.
    );
    feed.set(10200);
    assert_eq!(feed.multi(&state, &mut b).await["exits"], 0);
    assert!(bots::has_open_position(&b, Some("paper")));
    feed.set(9900);
    assert_eq!(feed.multi(&state, &mut b).await["exits"], 1);
    assert!(!bots::has_open_position(&b, Some("paper")));
    feed.set(11000);
    assert_eq!(feed.multi(&state, &mut b).await["entries"], 0);
}

#[tokio::test]
async fn carried_positions_get_opening_protection_while_flat_bots_ignore_yesterday() {
    let Fixture { state, feed, _dir } = fixture(0, 10600);
    for multi in [true, false] {
        let mut flat = bot(multi);
        if multi {
            feed.multi(&state, &mut flat).await;
        } else {
            flat["state"]["paper"]["pending"] =
                json!([{"side":"buy","kind":"stop","active_date":"previous","level":10100.}]);
            feed.single(&state, &mut flat).await;
        }
        assert!(!bots::has_open_position(&flat, None));
        assert_eq!(flat["state"]["paper"]["pending"], json!([]));
    }
    // New process and opening tick with a gap through common stop.
    let Fixture { state, feed, _dir } = fixture(0, 9800);
    for multi in [true, false] {
        let mut b = bot(multi);
        hold(&mut b, multi);
        b["risk"] = json!({"stop_loss_pct":2.});
        if multi {
            feed.multi(&state, &mut b).await;
        } else {
            feed.single(&state, &mut b).await;
        }
        assert!(!bots::has_open_position(&b, None), "{multi}");
    }
}

#[tokio::test]
async fn stale_quotes_and_missing_prices_cannot_trigger_a_trade() {
    let Fixture { state, feed, _dir } = fixture(2, 10600);
    let mut b = bot(true);
    feed.delay.store(86400, Ordering::Relaxed);
    assert_eq!(feed.multi(&state, &mut b).await["entries"], 0);
    feed.set(0);
    feed.delay.store(0, Ordering::Relaxed);
    assert_eq!(feed.multi(&state, &mut b).await["entries"], 0);
    assert_eq!(b["state"]["paper"]["cash"], 1_000_000.);
}

#[tokio::test]
async fn pending_stops_are_not_filled_at_the_unreached_price_and_flatten_is_idempotent() {
    let Fixture { state, feed, _dir } = fixture(2, 10100);
    let mut single = bot(false);
    feed.single(&state, &mut single).await;
    let pending = &single["state"]["paper"]["pending"];
    assert_eq!(pending[0]["level"], 10500.);
    assert!(!bots::has_open_position(&single, None));
    feed.single(&state, &mut single).await;
    assert_eq!(
        single["state"]["paper"]["pending"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for multi in [true, false] {
        let mut b = bot(multi);
        hold(&mut b, multi);
        let close = feed.end();
        for _ in 0..2 {
            let now = close - Duration::minutes(10);
            if multi {
                multi_daytrade::run_step(
                    &state,
                    &mut b,
                    &feed.today(),
                    now,
                    feed.start,
                    close,
                    false,
                )
                .await
                .unwrap();
            } else {
                executor::run_intraday(&state, &mut b, &feed.today(), now, feed.start, close)
                    .await
                    .unwrap();
            }
            assert!(!bots::has_open_position(&b, None));
        }
        assert_eq!(b["state"]["paper"]["intraday_closed_date"], feed.today());
    }
}

#[tokio::test]
async fn semi_approval_at_a_receded_price_cannot_submit_or_reuse_the_proposal() {
    let Fixture { state, feed, _dir } = fixture(2, 10499);
    let mut b = bot(true);
    b["mode"] = json!("semi");
    b["state"]["live"]["pending_approval"] = json!({
        "id":"approval1","date":feed.today(),"intraday_step":STEP,"expires_at":feed.end().to_rfc3339(),
        "orders":[{"side":"BUY","symbol":SYMBOL,"kind":"market","qty":1,
            "signal_price":10600,"signal_bar_time":feed.start.timestamp()+STEP,
            "price_trigger":{"direction":"at_or_above","level":10500.}}]
    });
    let receipt = semi::approve_proposal(&state, &mut b, None).await.unwrap();
    assert_eq!(receipt["sent"], 0);
    assert_eq!(
        semi::approve_proposal(&state, &mut b, None)
            .await
            .unwrap_err()
            .code,
        "no_pending_approval"
    );
}

#[tokio::test]
async fn quotes_can_protect_a_carried_position_before_the_first_candle_is_published() {
    let Fixture { state, feed, _dir } = fixture(0, 9800);
    feed.historical_only.store(true, Ordering::Relaxed);
    let mut b = bot(false);
    hold(&mut b, false);
    b["risk"] = json!({"stop_loss_pct":2.});
    feed.single(&state, &mut b).await;
    assert!(!bots::has_open_position(&b, None));
    assert!(b["state"]["paper"]["last_bar_time"].is_null());
    feed.set(10700);
    let mut flat = bot(false);
    assert_eq!(
        feed.single(&state, &mut flat).await["skipped"],
        "waiting_for_opening_bar"
    );
    assert!(!bots::has_open_position(&flat, None));
}

#[tokio::test]
async fn a_print_from_before_the_signal_cannot_trigger_a_new_market_entry() {
    let Fixture { state, feed, _dir } = fixture(2, 10600);
    let mut b = bot(true);
    feed.delay.store(-1, Ordering::Relaxed);
    assert_eq!(feed.multi(&state, &mut b).await["entries"], 0);
}

#[tokio::test]
async fn pending_paper_buy_cannot_fill_against_a_later_unrelated_bar() {
    let Fixture { state, feed, _dir } = fixture(4, 10100);
    for kind in ["stop", "limit"] {
        for (offset, fills) in [(1, true), (2, false)] {
            let mut b = bot(false);
            let signal = feed.start.timestamp() + (feed.elapsed - 1 - offset) * STEP;
            let paper = &mut b["state"]["paper"];
            paper["last_bar_time"] = json!(signal);
            paper["pending"] = json!([{
                "active_date":feed.today(), "side":"buy", "kind":kind,
                "level": if kind == "stop" { 10400. } else { 9950. },
                "active_bar_time":signal+STEP, "qty":1., "reason":"issued before a pause"
            }]);
            feed.single(&state, &mut b).await;
            assert_eq!(
                bots::has_open_position(&b, None),
                fills,
                "kind={kind}, offset={offset}"
            );
        }
    }
}

#[tokio::test]
async fn red_to_green_needs_the_previous_regular_close_not_an_earlier_or_later_print() {
    for gap in [0, 2] {
        for multi in [false, true] {
            let Fixture { state, feed, _dir } = fixture_with_history(3, 10100, Some(gap));
            let mut b = bot(multi);
            b["strategy"] = json!("red_to_green");
            if multi {
                feed.multi(&state, &mut b).await;
            } else {
                feed.single(&state, &mut b).await;
            }
            assert_eq!(
                bots::has_open_position(&b, None),
                gap == 0,
                "multi={multi} gap={gap}"
            );
        }
    }
}

// The signal is selected before the buying power read. Change the price at that
// boundary to ensure dispatch rechecks the condition with a second quote.
struct Recorder {
    feed: Arc<Feed>,
    price_after_check: AtomicI64,
    sent: std::sync::Mutex<Vec<Value>>,
    acknowledge: bool,
    previous_canceled: std::sync::atomic::AtomicBool,
}
#[async_trait]
impl TossHttpOverride for Recorder {
    async fn request(
        &self,
        method: &str,
        path: &str,
        params: Option<&HashMap<String, String>>,
        body: Option<&Value>,
        seq: Option<i64>,
    ) -> ApiResult<Option<Value>> {
        match (method, path) {
            ("GET", "/api/v1/buying-power") => {
                self.feed.set(self.price_after_check.load(Ordering::SeqCst));
                Ok(Some(json!({"cashBuyingPower":"1000000"})))
            }
            ("GET", "/api/v1/orders/test-order") => Ok(Some(json!({
                "orderId":"test-order", "status": if self.previous_canceled.load(Ordering::SeqCst) { "CANCELED" } else { "OPEN" }, "filledQuantity":"0"
            }))),
            ("POST", "/api/v1/orders/test-order/cancel") => {
                Err(mighty_trade_server::errors::ApiError::bad_gateway(
                    "timeout",
                    "simulated cancel timeout",
                ))
            }
            ("GET", "/api/v1/sellable-quantity") => Ok(Some(json!({"sellableQuantity":"20"}))),
            ("POST", "/api/v1/orders") => {
                let payload = body.unwrap();
                assert_eq!(payload["symbol"], SYMBOL);
                assert_eq!(payload["orderType"], "MARKET");
                assert_eq!(payload["clientOrderId"].as_str().unwrap().len(), 32);
                self.sent.lock().unwrap().push(payload.clone());
                if self.acknowledge {
                    Ok(Some(
                        json!({"orderId":"test-order","clientOrderId":payload["clientOrderId"]}),
                    ))
                } else {
                    Ok(None)
                }
            }
            _ => self.feed.request(method, path, params, body, seq).await,
        }
    }
}
fn record_orders(
    state: &mut AppState,
    feed: &Arc<Feed>,
    new_price: i64,
    acknowledge: bool,
) -> Arc<Recorder> {
    let recorder = Arc::new(Recorder {
        feed: feed.clone(),
        price_after_check: new_price.into(),
        sent: std::sync::Mutex::new(Vec::new()),
        acknowledge,
        previous_canceled: false.into(),
    });
    state.toss_override = Some(recorder.clone());
    recorder
}

#[tokio::test]
async fn selected_breakout_must_still_hold_at_submission_and_pending_is_not_duplicated() {
    let Fixture {
        mut state,
        feed,
        _dir,
    } = fixture(2, 10600);
    let recorder = record_orders(&mut state, &feed, 10100, true);
    let mut b = bot(true);
    b["mode"] = json!("live");
    assert_eq!(feed.multi(&state, &mut b).await["entries"], 0);
    let checked = &b["state"]["live"]["last_candidates"][0];
    assert_eq!(checked["signal"], "watch");
    assert_eq!(checked["price"], 10100.);
    assert_eq!(checked["qualified"], false);
    assert!(checked["signal_reason"]
        .as_str()
        .unwrap()
        .contains("주문 직전"));
    assert!(recorder.sent.lock().unwrap().is_empty());
    feed.set(10600);
    recorder.price_after_check.store(10800, Ordering::SeqCst);
    assert_eq!(feed.multi(&state, &mut b).await["entries"], 1);
    assert_eq!(b["state"]["live"]["pending"][0]["signal_price"], 10800.);
    assert_eq!(b["state"]["live"]["last_candidates"][0]["price"], 10800.);
    assert_eq!(feed.multi(&state, &mut b).await["entries"], 0);
    assert_eq!(recorder.sent.lock().unwrap().len(), 1);
    assert_eq!(b["state"]["live"]["last_candidates"][0]["signal"], "watch");
    assert!(b["state"]["paper"]["entry_sample_date"].is_null());
}

#[tokio::test]
async fn an_unconfirmed_breakout_must_not_resend_on_the_next_quote() {
    let Fixture {
        mut state,
        feed,
        _dir,
    } = fixture(2, 10600);
    let recorder = record_orders(&mut state, &feed, 10600, false);
    let mut b = bot(true);
    b["mode"] = json!("live");
    for _ in 0..2 {
        let _ = multi_daytrade::run_step(
            &state,
            &mut b,
            &feed.today(),
            Utc::now(),
            feed.start,
            feed.end(),
            false,
        )
        .await;
        b = bots::get(&state, UID, "testbot").unwrap();
    }
    assert_eq!(recorder.sent.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn closing_waits_for_the_outstanding_sell_and_flattens_once_after_cancellation() {
    for multi in [true, false] {
        let Fixture {
            mut state,
            feed,
            _dir,
        } = fixture(2, 10100);
        let recorder = record_orders(&mut state, &feed, 10100, true);
        let mut b = bot(multi);
        hold(&mut b, multi);
        b["state"]["live"] = b["state"]["paper"].clone();
        b["mode"] = json!("live");
        b["state"]["live"]["pending"] = json!([{
            "id":"test-order","kind":"order","side":"SELL","symbol":SYMBOL,"qty":10,
            "synced":0.,"date":feed.today()
        }]);
        for (index, expected_sends) in [0, 1, 1].into_iter().enumerate() {
            recorder
                .previous_canceled
                .store(index == 1, Ordering::SeqCst);
            let now = feed.end() - Duration::minutes(10);
            if multi {
                multi_daytrade::run_step(
                    &state,
                    &mut b,
                    &feed.today(),
                    now,
                    feed.start,
                    feed.end(),
                    false,
                )
                .await
                .unwrap();
            } else {
                executor::run_intraday(&state, &mut b, &feed.today(), now, feed.start, feed.end())
                    .await
                    .unwrap();
            }
            assert_eq!(
                recorder.sent.lock().unwrap().len(),
                expected_sends,
                "multi={multi}, tick={index}"
            );
            assert_eq!(b["state"]["live"]["pending"].as_array().unwrap().len(), 1);
            if index == 0 {
                assert!(b["state"]["live"]["intraday_closed_date"].is_null());
            }
        }
        assert_eq!(recorder.sent.lock().unwrap()[0]["side"], "SELL");
    }
}
