//! Paired, single-instrument replay. This module has no account or order submission code.
use crate::autotrade::executor::risk_levels;
use crate::autotrade::intraday::{valid_previous_close, Trigger, FLATTEN_MINUTES};
use crate::market::models::Candle;
use crate::quant::engine::{Bars, Context, Costs, Position, RiskRules};
use crate::quant::strategies::{get_spec, Strategy};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayConfig {
    pub strategy: String,
    pub params: Value,
    pub costs: Costs,
    #[serde(default)]
    pub risk: RiskRules,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TradingDay {
    pub previous_open: i64,
    pub previous_close: i64,
    pub open: i64,
    pub close: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataGap {
    NotClosed,
    Calendar,
    Strategy,
    Costs,
    History,
    Missing,
    Invalid,
    Unavailable,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Leg {
    pub net_pct: f64,
    pub trades: u32,
    pub wins: u32,
    pub forced: u32,
    pub before_30: u32,
    pub first_entry_minute: Option<u32>,
    pub last_exit_minute: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Comparison {
    pub baseline: Leg,
    pub delayed: Leg,
}

const STEP: i64 = 300;
pub(super) const WAIT_MINUTES: u32 = 30;

pub(super) fn first_decision(strategy: &str) -> Option<i64> {
    match strategy {
        "red_to_green" => Some(3 * STEP),
        "vwap_pullback" => Some(4 * STEP),
        _ => None,
    }
}

struct Trial {
    wait: u32,
    position: Position,
    peak: f64,
    growth: f64,
    stats: Leg,
}

impl Trial {
    fn new(wait: u32) -> Self {
        Self {
            wait,
            position: Position::flat(),
            peak: 0.,
            growth: 1.,
            stats: Leg::default(),
        }
    }

    fn close(&mut self, price: f64, minute: u32, c: Costs) {
        let proceeds =
            price * (1. - c.slippage_pct / 100.) * (1. - (c.commission_pct + c.tax_pct) / 100.);
        let paid = self.position.entry_price * (1. + c.commission_pct / 100.);
        self.growth *= proceeds / paid;
        self.stats.net_pct = (self.growth - 1.) * 100.;
        self.stats.trades += 1;
        self.stats.wins += u32::from(proceeds > paid);
        self.stats.last_exit_minute = Some(minute);
        self.position = Position::flat();
    }

    // A known opening gap executes first. If both price limits are touched later
    // within one OHLC bar and the order is unknowable, use the loss side first.
    fn exit(&mut self, bar: &Candle, order: Option<Trigger>, minute: u32, config: &ReplayConfig) {
        let (mut stop, _, mut target) =
            risk_levels(&config.risk, self.position.entry_price, self.peak);
        match order {
            Some(Trigger::Market) => return self.close(bar.open, minute, config.costs),
            Some(Trigger::AtOrBelow(p)) => stop = Some(stop.unwrap_or(p).max(p)),
            Some(Trigger::AtOrAbove(p)) => target = Some(target.unwrap_or(p).min(p)),
            None => {}
        }
        if target.is_some_and(|p| bar.open >= p) {
            return self.close(bar.open, minute, config.costs);
        }
        let px = stop
            .and_then(|p| Trigger::AtOrBelow(p).fill(bar))
            .or_else(|| target.and_then(|p| Trigger::AtOrAbove(p).fill(bar)));
        if let Some(price) = px {
            self.close(price, minute, config.costs);
        } else {
            self.peak = self.peak.max(bar.high);
        }
    }

    fn step(
        &mut self,
        strat: &dyn Strategy,
        index: usize,
        bar: &Candle,
        minute: u32,
        config: &ReplayConfig,
    ) -> Result<(), DataGap> {
        let held = self.position.is_open();
        if !held && minute < self.wait {
            return Ok(());
        }
        let side = if held { "sell" } else { "buy" };
        let orders = strat.on_bar(
            index,
            &Context {
                position: self.position.clone(),
                cash: if held { 0. } else { 1. },
                equity: 1.,
            },
        );
        let trigger = orders
            .iter()
            .find(|o| o.side == side)
            .map(|o| Trigger::from_order(o, None).ok_or(DataGap::Strategy))
            .transpose()?;
        if held {
            self.exit(bar, trigger, minute, config);
        } else if let Some(order) = trigger {
            if let Some(px) = order.fill(bar) {
                let price = px * (1. + config.costs.slippage_pct / 100.);
                self.position = Position {
                    qty: 1.,
                    entry_price: price,
                    entry_index: (index + usize::from(order != Trigger::Market)) as isize,
                    entry_atr: None,
                };
                self.peak = price;
                self.stats.first_entry_minute.get_or_insert(minute);
                self.stats.before_30 += u32::from(minute < WAIT_MINUTES);
            }
        }
        Ok(())
    }
}

/// Replay the same five-minute regular session twice. Both trials begin flat and
/// use equal notional. Historical context is confined to the prior regular session.
/// Only time, not any field of the execution bar, is known when orders are selected.
pub fn replay(
    config: &ReplayConfig,
    day: TradingDay,
    as_of: i64,
    rows: &[Candle],
) -> Result<Comparison, DataGap> {
    if day.open <= 0
        || day.previous_open <= 0
        || day.previous_open >= day.previous_close
        || day.previous_close >= day.open
        || day.close <= day.open
        || !(3600..=86400).contains(&(day.close - day.open))
        || (day.close - day.open) % STEP != 0
    {
        return Err(DataGap::Calendar);
    }
    if as_of < day.close {
        return Err(DataGap::NotClosed);
    }
    let c = config.costs;
    if ![c.commission_pct, c.slippage_pct, c.tax_pct]
        .into_iter()
        .all(|v| (0.0..100.0).contains(&v))
        || c.commission_pct + c.tax_pct >= 100.
    {
        return Err(DataGap::Costs);
    }
    first_decision(&config.strategy).ok_or(DataGap::Strategy)?;
    let spec = get_spec(&config.strategy)
        .filter(|s| s.timeframe == "5m")
        .ok_or(DataGap::Strategy)?;
    let mut strategy = (spec.build)(&config.params).map_err(|_| DataGap::Strategy)?;
    let cutoff = day.close - FLATTEN_MINUTES * 60;
    // Some feeds timestamp the closing auction at the regular close.
    let history: Vec<_> = rows
        .iter()
        .filter(|r| r.time >= day.previous_open && r.time <= day.previous_close)
        .cloned()
        .collect();
    if history.len() < strategy.warmup()
        || history
            .last()
            .is_none_or(|p| !valid_previous_close(p, day.previous_open, day.previous_close, STEP))
        || history.windows(2).any(|w| w[0].time >= w[1].time)
        || history
            .iter()
            .any(|r| !r.valid() || (r.time - day.previous_open) % STEP != 0)
    {
        return Err(DataGap::History);
    }
    let today: Vec<_> = rows
        .iter()
        .filter(|r| r.time >= day.open && r.time < cutoff)
        .collect();
    if today.len() as i64 != (cutoff - day.open) / STEP
        || today
            .iter()
            .enumerate()
            .any(|(i, r)| r.time != day.open + i as i64 * STEP)
    {
        return Err(DataGap::Missing);
    }
    if today.iter().any(|r| !r.valid() || r.volume <= 0.) {
        return Err(DataGap::Invalid);
    }

    let mut prefix = Bars::from_candles(&history);
    let mut trials = [Trial::new(0), Trial::new(WAIT_MINUTES)];
    for (i, bar) in today.iter().enumerate() {
        if i > 0 {
            strategy.prepare(&prefix);
            for trial in &mut trials {
                trial.step(
                    strategy.as_ref(),
                    prefix.len() - 1,
                    bar,
                    (i * 5) as u32,
                    config,
                )?;
            }
        }
        prefix.time.push(bar.time);
        prefix.open.push(bar.open);
        prefix.high.push(bar.high);
        prefix.low.push(bar.low);
        prefix.close.push(bar.close);
        prefix.volume.push(bar.volume);
    }
    for trial in &mut trials {
        if trial.position.is_open() {
            let last = today.last().ok_or(DataGap::Missing)?;
            trial.close(last.close, ((cutoff - day.open) / 60) as u32, c);
            trial.stats.forced += 1;
        }
        if !trial.stats.net_pct.is_finite() {
            return Err(DataGap::Invalid);
        }
    }
    let [baseline, delayed] = trials;
    Ok(Comparison {
        baseline: baseline.stats,
        delayed: delayed.stats,
    })
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
