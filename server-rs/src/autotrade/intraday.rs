//! Common time and price checks for the intraday executors.
use super::{bots, scheduler};
use crate::market::models::{Candle, Interval, Market, Quote};
use crate::quant::engine::{Bars, Order};
use crate::state::AppState;
use chrono::{DateTime, Utc};
use serde_json::Value;

pub(super) const FLATTEN_MINUTES: i64 = 10;

/// Scalp and the daily strategies use different clocks.
pub(super) fn strategy_step(bot: &Value) -> Option<i64> {
    if !matches!(bots::bot_kind(bot), "single" | "multi_daytrade") {
        return None;
    }
    let tf = bots::bot_timeframe(bot);
    if tf == "1d" {
        return None;
    }
    Interval::parse(tf).ok().map(|i| i.seconds())
}

/// Private dispatch metadata, never part of the order payload sent to the broker.
pub(super) fn order_checks(bot: &Value, estimated_value: f64) -> Value {
    serde_json::json!({"estimated_value": estimated_value, "intraday": strategy_step(bot).is_some()})
}

/// Actual regular session from the broker calendar. All timestamps are UTC seconds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Session {
    pub start: i64,
    pub end: i64,
    pub now: i64,
}

impl Session {
    pub fn from_times(start: DateTime<Utc>, end: DateTime<Utc>, now: DateTime<Utc>) -> Self {
        Self {
            start: start.timestamp(),
            end: end.timestamp(),
            now: now.timestamp(),
        }
    }

    pub async fn for_preview(state: &AppState, bot: &Value, today: &str) -> Option<Self> {
        let uid = bot["user_id"].as_str()?;
        let market = bot["market"].as_str()?;
        let now = Utc::now();
        let (day, start, end) = scheduler::active_session(state, uid, market, now)
            .await
            .ok()??;
        (day == today).then(|| Self::from_times(start, end, now))
    }

    pub fn contains(&self, time: i64) -> bool {
        self.start <= time && time < self.end && time <= self.now
    }

    pub fn valid_quote(&self, quote: &Quote) -> bool {
        positive(quote.price)
            && quote
                .reported_time
                .is_none_or(|t| self.contains(t) && self.now - t <= 900)
    }

    /// A print predating the completed signal cannot establish a subsequent breakout.
    pub fn confirms_entry(&self, quote: &Quote, signal: i64, step: i64) -> bool {
        self.accepts_signal(signal, step)
            && self.valid_quote(quote)
            && quote.reported_time.is_none_or(|t| t >= signal + step)
    }

    pub fn waiting_for_first_bar(&self, bot: &Value, code: &str) -> bool {
        matches!(code, "stale_market_data" | "not_enough_data")
            && self.contains(self.now)
            && strategy_step(bot).is_some_and(|step| self.now < self.start + step)
    }

    /// Share the broker calendar used by the scheduler. The previous session's
    /// auction print is retained but pre-market, after-hours and future rows are not signals.
    pub async fn filter_candles(
        &self,
        state: &AppState,
        uid: &str,
        market: Market,
        rows: &mut Vec<Candle>,
        strategy: &str,
    ) -> bool {
        let previous = if market == Market::KR {
            scheduler::sessions(state, uid, market.as_str())
                .await
                .ok()
                .and_then(|all| scheduler::previous_regular(&all, self.start))
        } else {
            None
        };
        self.retain_regular(market, rows, previous);
        // Red-to-green uses the preceding row as its price reference. Withhold entries
        // if the calendar or closing print is missing, while allowing risk exits.
        market != Market::KR
            || strategy != "red_to_green"
            || previous.is_some_and(|(open, close)| {
                let last = rows.iter().rev().find(|r| r.time < self.start);
                last.is_some_and(|bar| valid_previous_close(bar, open, close, 300))
            })
    }

    fn retain_regular(&self, market: Market, rows: &mut Vec<Candle>, previous: Option<(i64, i64)>) {
        let first_open = previous.map_or(self.start, |(t, _)| t);
        let Some(start) = DateTime::from_timestamp(first_open, 0) else {
            return;
        };
        let earliest = market.local_date(start);
        rows.retain(|r| {
            self.contains(r.time)
                || previous.is_some_and(|(s, e)| s <= r.time && r.time <= e)
                || (r.time < first_open
                    && DateTime::from_timestamp(r.time, 0)
                        .is_some_and(|d| market.local_date(d) < earliest))
        });
    }

    /// The previous row must be the completed interval immediately before the current one.
    /// A quote from today does not by itself qualify the signal bar.
    pub fn accepts_signal(&self, completed: i64, step: i64) -> bool {
        step > 0
            && self.contains(completed)
            && self.now < self.end - FLATTEN_MINUTES * 60
            && (completed - self.start) % step == 0
            && (self.now - completed) / step == 1
    }

    /// Missing opening bars shift range and VWAP calculations. Wait instead of guessing.
    pub fn valid_signal(&self, bars: &Bars, current: &Candle, step: i64) -> bool {
        if !bars
            .time
            .last()
            .is_some_and(|&t| self.can_enter(t, current, step))
        {
            return false;
        }
        let start = bars.time.partition_point(|t| *t < self.start);
        bars.time[start..]
            .iter()
            .enumerate()
            .all(|(offset, &time)| {
                let i = start + offset;
                time == self.start + offset as i64 * step
                    && Candle {
                        time,
                        open: bars.open[i],
                        high: bars.high[i],
                        low: bars.low[i],
                        close: bars.close[i],
                        volume: bars.volume[i],
                    }
                    .valid()
            })
    }

    pub fn can_enter(&self, completed: i64, current: &Candle, step: i64) -> bool {
        self.accepts_signal(completed, step)
            && current.valid()
            && completed.checked_add(step) == Some(current.time)
    }
}

/// Vendors label the closing auction either by its own timestamp or by the
/// opening time of the last interval. Do not substitute an earlier intraday trade.
pub(super) fn valid_previous_close(bar: &Candle, open: i64, close: i64, step: i64) -> bool {
    bar.valid()
        && bar.time >= open
        && (bar.time == close || bar.time.checked_add(step) == Some(close))
}

pub(super) fn positive(price: f64) -> bool {
    price.is_finite() && price > 0.
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "direction", content = "level")]
pub(super) enum Trigger {
    Market,
    AtOrAbove(f64),
    AtOrBelow(f64),
}
impl Trigger {
    pub fn from_order(order: &Order, open: Option<f64>) -> Option<Self> {
        let buys = match order.side.as_str() {
            "buy" => true,
            "sell" => false,
            _ => return None,
        };
        let (level, above) = match order.kind.as_str() {
            "market" => return Some(Self::Market),
            "limit" => (order.limit?, !buys),
            "stop" => {
                let level = match (order.stop, order.stop_from_open) {
                    (Some(level), None) => level,
                    (None, Some(delta)) if delta.is_finite() => {
                        open.filter(|p| positive(*p))? + delta
                    }
                    _ => return None,
                };
                (level, buys)
            }
            _ => return None,
        };
        if !positive(level) {
            return None;
        }
        Some(if above {
            Self::AtOrAbove(level)
        } else {
            Self::AtOrBelow(level)
        })
    }
    /// When the open has crossed the threshold already, a fill exactly at the
    /// threshold would be fictitious. Use the first available price in that bar.
    pub fn fill(self, bar: &Candle) -> Option<f64> {
        match self {
            Self::Market => Some(bar.open),
            Self::AtOrAbove(level) => self.reached(bar.high).then_some(bar.open.max(level)),
            Self::AtOrBelow(level) => self.reached(bar.low).then_some(bar.open.min(level)),
        }
    }
    pub fn reached(&self, price: f64) -> bool {
        positive(price)
            && match self {
                Self::Market => true,
                Self::AtOrAbove(level) => positive(*level) && price >= *level,
                Self::AtOrBelow(level) => positive(*level) && price <= *level,
            }
    }
    pub fn level(&self) -> Option<f64> {
        match self {
            Self::Market => None,
            Self::AtOrAbove(v) | Self::AtOrBelow(v) => Some(*v),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OPEN: i64 = 1_796_860_800;
    fn bar(time: i64) -> Candle {
        Candle {
            time,
            open: 100.,
            high: 101.,
            low: 99.,
            close: 100.,
            volume: 200.,
        }
    }
    #[test]
    fn trading_clock_rejects_preopen_old_future_missing_and_incomplete_bars() {
        let start = OPEN + 3600;
        let mut s = Session {
            start,
            end: start + 23400,
            now: start + 310,
        };
        assert!(s.can_enter(start, &bar(start + 300), 300));
        assert!(!s.can_enter(start - 300, &bar(start), 300));
        assert!(!s.can_enter(start - 86400, &bar(start), 300));
        assert!(!s.can_enter(start + 300, &bar(start + 600), 300));
        s.now += 300;
        assert!(!s.can_enter(start, &bar(start + 300), 300));
        assert!(!s.can_enter(start, &bar(start + 600), 300));
        s.now = s.end - 600;
        assert!(!s.can_enter(s.now - 300, &bar(s.now), 300));
        let mut bars = vec![bar(OPEN - 86400), bar(OPEN), bar(start), bar(start + 300)];
        s.retain_regular(Market::KR, &mut bars, None);
        assert_eq!(
            bars.iter().map(|c| c.time).collect::<Vec<_>>(),
            [OPEN - 86400, start, start + 300]
        );
    }

    #[test]
    fn previous_auction_close_survives_after_hours_and_special_sessions() {
        let previous_start = OPEN - 86400 + 3600; // delayed regular opening
        let previous_end = previous_start + 23400;
        let s = Session {
            start: OPEN,
            end: OPEN + 23400,
            now: OPEN + 310,
        };
        let mut rows = vec![
            bar(previous_start - 600),
            bar(previous_start),
            bar(previous_end - 900),
            bar(previous_end),
            bar(previous_end + 600),
            bar(previous_end + 7200),
            bar(OPEN - 1800),
            bar(OPEN),
            bar(OPEN + 300),
            bar(OPEN + 900),
        ];
        s.retain_regular(Market::KR, &mut rows, Some((previous_start, previous_end)));
        assert_eq!(
            rows.iter().map(|r| r.time).collect::<Vec<_>>(),
            [
                previous_start,
                previous_end - 900,
                previous_end,
                OPEN,
                OPEN + 300,
            ]
        );
    }

    #[test]
    fn intraday_signals_need_a_valid_complete_opening_range() {
        let session = Session {
            start: OPEN,
            end: OPEN + 23400,
            now: OPEN + 1210,
        };
        let mut candles = vec![
            bar(OPEN - 86400),
            bar(OPEN),
            bar(OPEN + 300),
            bar(OPEN + 600),
            bar(OPEN + 900),
        ];
        let valid =
            |cs: &[Candle]| session.valid_signal(&Bars::from_candles(cs), &bar(OPEN + 1200), 300);
        assert!(valid(&candles));
        assert!(!valid(&candles[2..]));
        candles[1].time = OPEN + 1;
        assert!(!valid(&candles));
        candles[1].time = OPEN;
        candles[4].low = 0.;
        assert!(!valid(&candles));
        candles[4].low = 99.;
        candles.remove(2);
        assert!(!valid(&candles));
    }

    #[test]
    fn stop_limit_market_and_invalid_trigger_prices() {
        for (side, above) in [("buy", true), ("sell", false)] {
            let stop = Order::stop(side, 100., None, "");
            let limit = Order::limit(side, 100., None, "");
            let market = Order::market(side, "");
            for (o, up) in [(&stop, above), (&limit, !above)] {
                let t = Trigger::from_order(o, None).unwrap();
                assert!(t.reached(100.));
                assert_eq!(t.reached(110.), up);
                assert_eq!(t.reached(90.), !up);
            }
            assert!(Trigger::from_order(&market, None).unwrap().reached(110.));
            for p in [0., -1., f64::NAN, f64::INFINITY] {
                assert!(Trigger::from_order(&Order::stop(side, p, None, ""), None).is_none());
                assert!(Trigger::from_order(&Order::limit(side, p, None, ""), None).is_none());
                for o in [&market, &stop, &limit] {
                    assert!(!Trigger::from_order(o, None).unwrap().reached(p));
                }
            }
        }
        let mut o = Order::stop("buy", 100., None, "");
        o.stop = None;
        assert!(Trigger::from_order(&o, Some(95.)).is_none());
        o.stop_from_open = Some(5.);
        assert_eq!(
            Trigger::from_order(&o, Some(95.)),
            Some(Trigger::AtOrAbove(100.))
        );
        assert!(Trigger::from_order(&o, None).is_none());
        o.kind = "unknown".into();
        assert!(Trigger::from_order(&o, Some(95.)).is_none());
    }
}
