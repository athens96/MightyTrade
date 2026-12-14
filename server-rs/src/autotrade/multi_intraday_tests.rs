use super::*;

const OPEN: i64 = 1_796_860_800; // 2026-12-10 09:00 KST

fn stock(price: f64) -> ExtractedStock {
    ExtractedStock {
        symbol: "TEST".into(),
        name: "가상 종목".into(),
        price,
        change_pct: 0.0,
        gap_pct: None,
        vol_ratio: None,
        atr_pct: None,
        rsi2: None,
        ibs: None,
        noise_ratio: None,
        strength_hint: None,
        score: 50.,
        qualified: true,
        reason: String::new(),
        tags: vec![],
    }
}

fn held() -> HeldPos {
    HeldPos {
        symbol: "TEST".into(),
        name: "가상 종목".into(),
        qty: 1.,
        entry_price: 10500.,
        peak_price: 10600.,
        entry_date: "2026-12-10".into(),
        entry_bar_time: Some(OPEN + 1800),
        entry_atr: None,
    }
}

fn history(n: i64, start: i64, px: f64) -> Vec<Candle> {
    let make = |time| Candle {
        time,
        open: 10100.,
        high: 10500.,
        low: 9900.,
        close: 10100.,
        volume: 50_000.,
    };
    let mut rows: Vec<_> = (0..26).map(|j| make(OPEN - 86400 + j * 900)).collect();
    rows.extend((0..n).map(|j| make(start + j * 900)));
    rows.push(Candle {
        time: start + n * 900,
        open: px,
        high: px,
        low: px,
        close: px,
        volume: 1000.,
    });
    rows
}

fn orb(n: i64, px: f64, holding: bool) -> MultiCandidateEval {
    let stock = stock(px);
    let hp = held();
    let mut strat = (get_spec("orb_breakout").unwrap().build)(&json!({})).unwrap();
    let input = IntradayInput {
        cand: &stock,
        held_pos: holding.then_some(&hp),
        live_px: px,
        live_chg: 0.,
        slot_cash: 500000.,
        session: Some(Session {
            start: OPEN,
            end: OPEN + 23400,
            now: OPEN + n * 900 + 60,
        }),
    };
    evaluate_intraday(input, &history(n, OPEN, px), strat.as_mut())
}

#[test]
fn opening_tick_does_not_trade_yesterdays_range() {
    let ev = orb(0, 10600., false);
    assert_eq!(ev.signal, "watch");
}
#[test]
fn unreached_breakout_is_not_a_market_buy() {
    assert_eq!(orb(2, 10100., false).signal, "watch");
}
#[test]
fn stop_above_the_loss_threshold_does_not_liquidate() {
    assert_eq!(orb(3, 10200., true).signal, "watch");
}
#[test]
fn touch_and_gap_through_the_stop_are_actionable() {
    assert_eq!(orb(2, 10500., false).signal, "buy");
    assert_eq!(orb(2, 10600., false).signal, "buy");
    assert_eq!(orb(3, 9900., true).signal, "sell");
    assert_eq!(orb(3, 9800., true).signal, "sell");
}

#[test]
fn opening_tick_still_checks_the_stop_on_a_carried_position() {
    assert_eq!(orb(0, 9800., true).signal, "sell");
    assert_eq!(orb(0, 10400., true).signal, "watch");
}

#[test]
fn invalid_or_missing_prices_cannot_buy_or_sell() {
    for px in [f64::NAN, f64::INFINITY, -1., 0.] {
        assert_eq!(orb(2, px, false).signal, "skip");
        assert_eq!(orb(3, px, true).signal, "skip");
    }
}
