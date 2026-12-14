use super::*;
use serde_json::json;

const OPEN: i64 = 1_796_860_800;
const PRE: usize = 79;
fn config(strategy: &str) -> ReplayConfig {
    ReplayConfig {
        strategy: strategy.into(),
        params: json!({}),
        costs: Costs {
            tax_pct: 0.20,
            ..Costs::default()
        },
        risk: RiskRules::default(),
    }
}
fn day() -> TradingDay {
    TradingDay {
        previous_open: OPEN - 86400,
        previous_close: OPEN - 86400 + 23400,
        open: OPEN,
        close: OPEN + 23400,
    }
}
fn candle(time: i64, values: [f64; 5]) -> Candle {
    let [open, high, low, close, volume] = values;
    Candle {
        time,
        open,
        high,
        low,
        close,
        volume,
    }
}
fn flat() -> Vec<Candle> {
    let c = |t| candle(t, [100., 100., 100., 100., 10000.]);
    (0..PRE)
        .map(|i| c(day().previous_open + 300 * i as i64))
        .chain((0..76).map(|i| c(OPEN + 300 * i)))
        .collect()
}
fn impulse(k: usize) -> Vec<Candle> {
    let mut rows = flat();
    for (i, values) in [
        [99.4, 99.6, 98.8, 99.1, 15000.],
        [99.1, 99.5, 98.9, 99.4, 14000.],
        [99.5, 101.2, 99.4, 101., 28000.],
        [101., 102.5, 100.9, 102.3, 30000.],
        [102.3, 102.4, 101.4, 101.7, 9000.],
        [101.7, 101.9, 101.1, 101.4, 7000.],
        [101.5, 103.2, 101.4, 102.9, 32000.],
    ]
    .into_iter()
    .enumerate()
    {
        rows[PRE + k + i] = candle(OPEN + 300 * (k + i) as i64, values);
    }
    rows
}
fn run(id: &str, rows: &[Candle]) -> Comparison {
    replay(&config(id), day(), day().close, rows).unwrap()
}

#[test]
fn early_reclaim_is_dropped_and_its_stop_can_exit_before_0930() {
    let mut rows = impulse(0);
    rows[PRE + 4] = candle(OPEN + 1200, [97., 97., 95., 96., 12000.]);
    let pair = run("red_to_green", &rows);
    assert_eq!(pair.baseline.first_entry_minute, Some(15));
    assert_eq!(pair.baseline.last_exit_minute, Some(20));
    assert_eq!(pair.baseline.before_30, 1);
    assert_eq!(pair.delayed, Leg::default());
    let expected = 100. * (97. * 0.9995 * (1. - 0.002 - 0.00015) / (101. * 1.0005 * 1.00015) - 1.);
    assert!(
        (pair.baseline.net_pct - expected).abs() < 1e-9,
        "{:?}",
        pair
    );
}

#[test]
fn half_hour_is_inclusive_even_on_a_late_open() {
    let mut d = day();
    d.open += 3600;
    d.close += 3600;
    let mut rows = impulse(3);
    for row in &mut rows[PRE..] {
        row.time += 3600;
    }
    let pair = replay(&config("red_to_green"), d, d.close, &rows).unwrap();
    assert_eq!(pair.baseline.first_entry_minute, Some(30));
    assert_eq!(pair.delayed, pair.baseline);
}

#[test]
fn pullback_requires_an_actual_touch_of_the_next_bar() {
    let mut rows = impulse(0);
    let pair = run("vwap_pullback", &rows);
    assert_eq!(pair.delayed.first_entry_minute, Some(30));
    rows[PRE + 6] = candle(OPEN + 1800, [101.5, 101.8, 101.4, 101.6, 32000.]);
    assert_eq!(run("vwap_pullback", &rows).delayed.trades, 0);
}

#[test]
fn a_complete_zero_day_is_not_missing_data_or_an_unfinished_session() {
    let config = config("red_to_green");
    let mut rows = flat();
    let d = day();
    let check = |r: &[Candle]| replay(&config, d, d.close, r);
    assert_eq!(check(&rows), Ok(Comparison::default()));
    assert_eq!(
        replay(&config, d, d.close - 1, &rows),
        Err(DataGap::NotClosed)
    );
    assert_eq!(check(&rows[PRE..]), Err(DataGap::History));
    assert_eq!(check(&rows[..rows.len() - 1]), Err(DataGap::Missing));
    rows[PRE + 3].low = -1.;
    assert_eq!(check(&rows), Err(DataGap::Invalid));
    rows.remove(PRE + 3);
    assert_eq!(check(&rows), Err(DataGap::Missing));
}

#[test]
fn forced_exit_uses_last_completed_bar_before_close_buffer() {
    let mut rows = impulse(0);
    for i in 3..76 {
        rows[PRE + i] = candle(OPEN + 300 * i as i64, [101., 101., 101., 101., 10000.]);
    }
    let pair = run("red_to_green", &rows);
    assert_eq!(pair.baseline.forced, 1);
    assert_eq!(pair.baseline.last_exit_minute, Some(380));
    assert!(pair.baseline.net_pct < -0.32);
    rows.push(candle(OPEN + 22800, [200., 250., 100., 235., 1000.]));
    rows.push(candle(OPEN + 23400, [235., 235., 235., 235., 200.]));
    rows.insert(PRE, candle(OPEN - 300, [102., 150., 80., 150., 50000.]));
    assert_eq!(run("red_to_green", &rows), pair);
}
