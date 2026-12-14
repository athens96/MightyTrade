use super::*;
use crate::config::Config;

const OPEN: i64 = 1_796_860_800; // 2026-12-10 09:00 in Seoul
const TODAY: &str = "2026-12-10";

fn candle(t: i64) -> Candle {
    Candle {
        time: t,
        open: 10_100.,
        high: 10_500.,
        low: 9_900.,
        close: 10_100.,
        volume: 50_000.,
    }
}

async fn single_orb(completed: usize, holding: bool) -> Decision {
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState::new(Config::test_default(tmp.path().to_path_buf())).unwrap();
    let mut candles: Vec<_> = (0..26).map(|j| candle(OPEN - 86400 + j * 900)).collect();
    candles.extend((0..completed).map(|j| candle(OPEN + j as i64 * 900)));
    let bars = Bars::from_candles(&candles);
    let mut strat = (get_spec("orb_breakout").unwrap().build)(&json!({})).unwrap();
    let pos = if holding {
        json!({"qty":1.0,"entry_price":10500.})
    } else {
        json!({})
    };
    let bot = json!({"mode":"paper","kind":"single","market":"KR","symbol":"TEST",
        "strategy":"orb_breakout","state":{"paper":{"position":pos,"cash":500000.}}});
    let latest = candle(OPEN + completed as i64 * 900);
    decide_with_loaded(
        &state,
        &bot,
        TODAY,
        &bars,
        Some(latest),
        strat.as_mut(),
        Some(Session {
            start: OPEN,
            end: OPEN + 23400,
            now: OPEN + completed as i64 * 900 + 60,
        }),
    )
    .await
}

#[tokio::test]
async fn no_previous_session_entry_when_today_only_has_an_unfinished_candle() {
    let d = single_orb(0, false).await;
    assert!(d.orders.is_empty(), "old bar created {:?}", d.orders);
}

#[tokio::test]
async fn opening_range_uses_two_completed_bars_and_retains_a_pending_stop() {
    assert!(single_orb(1, false).await.orders.is_empty());
    let o = single_orb(2, false).await.orders;
    assert_eq!(o.len(), 1);
    assert_eq!(
        (&*o[0].side, &*o[0].kind, o[0].stop),
        ("buy", "stop", Some(10500.))
    );
}

#[tokio::test]
async fn morning_entry_check_never_suppresses_protective_sells() {
    let d = single_orb(0, true).await;
    assert!(d
        .orders
        .iter()
        .any(|o| o.side == "sell" && o.stop == Some(9900.)));
}

#[test]
fn expiry_of_a_pending_entry_leaves_unrelated_exit_orders_alone() {
    let buy = json!({"kind":"conditional","side":"BUY"});
    let sell = json!({"kind":"conditional","side":"SELL","role":"protection"});
    assert!(should_replace_condition(&buy, &[]));
    assert!(!should_replace_condition(&sell, &[]));
    assert!(!should_replace_condition(
        &sell,
        &[Order::market("buy", "")]
    ));
    assert!(!should_replace_condition(
        &json!({"kind":"order","side":"BUY"}),
        &[]
    ));
}

#[tokio::test]
async fn repeated_opening_checks_never_trail_from_a_future_high() {
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState::new(Config::test_default(tmp.path().to_path_buf())).unwrap();
    let mut paper = bots::empty_state(500000.);
    paper["position"] = json!({"qty":1,"entry_price":10100.});
    let mut bot = json!({"mode":"paper","kind":"single","market":"KR","symbol":"TEST",
        "risk":{"trailing_stop_pct":3.},"strategy":"orb_breakout","state":{"paper":paper}});
    for complete in [false, false, true] {
        assert!(
            !settle_paper_risk_on_bar(
                &state,
                &mut bot,
                &candle(OPEN),
                TODAY,
                Costs::default(),
                complete
            )
            .await
        );
    }
    assert_eq!(bot["state"]["paper"]["peak_price"], 10500.);
    assert_eq!(bot["state"]["paper"]["position"]["qty"], 1);
}
