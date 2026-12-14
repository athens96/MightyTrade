//! Keep only paired fills and their assumptions. No market history or account balance is stored.
use super::replay::{first_decision, WAIT_MINUTES};
use super::{Comparison, DataGap, Leg, ReplayConfig};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) const LIMIT: usize = 60;
pub(super) const RETRIES: u8 = 3;
pub(super) const FINISH_MINUTES: i64 = 40;

#[derive(Default)]
struct Totals {
    sum: f64,
    worst: Option<f64>,
    trades: u32,
    wins: u32,
    forced: u32,
    early: u32,
}

impl Totals {
    fn include<'a>(&mut self, legs: impl Iterator<Item = &'a Leg>, n: usize) -> f64 {
        let mut day = 0.;
        for leg in legs {
            day += leg.net_pct;
            self.trades += leg.trades;
            self.wins += leg.wins;
            self.forced += leg.forced;
            self.early += leg.before_30;
        }
        day /= n as f64;
        self.worst = Some(self.worst.unwrap_or(day).min(day));
        self.sum += day;
        day
    }
    fn report(&self, n: usize) -> Value {
        json!({"mean_pct":(n>0).then(||self.sum/n as f64),"worst_pct":self.worst,
            "trades":self.trades,"wins":self.wins,"forced":self.forced,"before_30":self.early})
    }
}

#[derive(Default)]
pub(super) struct Summary {
    baseline: Totals,
    delayed: Totals,
    included: usize,
    symbol_days: usize,
    quiet: usize,
    early: usize,
    better: usize,
    worse: usize,
}

impl Summary {
    pub fn include(&mut self, rows: &[Comparison]) {
        if rows.is_empty() {
            return;
        }
        self.included += 1;
        self.symbol_days += rows.len();
        let a = self
            .baseline
            .include(rows.iter().map(|r| &r.baseline), rows.len());
        let b = self
            .delayed
            .include(rows.iter().map(|r| &r.delayed), rows.len());
        self.quiet += usize::from(
            rows.iter()
                .all(|r| r.baseline.trades == 0 && r.delayed.trades == 0),
        );
        self.early += usize::from(rows.iter().any(|r| r.baseline.before_30 > 0));
        self.better += usize::from(b - a > 1e-9);
        self.worse += usize::from(a - b > 1e-9);
    }
    pub fn report(&self) -> Value {
        let n = self.included;
        json!({
            "included_days":n, "symbol_days":self.symbol_days, "no_trade_days":self.quiet,
            "early_days":self.early,
            "better_days":self.better, "worse_days":self.worse,"equal_days":n-self.better-self.worse,
            "baseline":self.baseline.report(n),"delayed":self.delayed.report(n),
            "delta_pp":(n>0).then(||(self.delayed.sum-self.baseline.sum)/n as f64)
        })
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Slot {
    pub attempts: u8,
    pub gap: Option<DataGap>,
    pub pair: Option<Comparison>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Sample {
    pub date: String,
    pub open: i64,
    pub close: i64,
    pub observed_at: i64,
    pub signature: String,
    pub config: ReplayConfig,
    pub symbols: BTreeMap<String, Slot>,
}

impl Sample {
    pub fn on_time(&self) -> bool {
        first_decision(&self.config.strategy).is_some_and(|first| {
            self.observed_at >= self.open && self.observed_at < self.open + first
        })
    }

    pub fn next_symbol(&self) -> Option<&str> {
        if !self.on_time() {
            return None;
        }
        self.symbols
            .iter()
            .filter(|(_, s)| s.pair.is_none() && s.attempts < RETRIES)
            .min_by_key(|(_, s)| s.attempts)
            .map(|(k, _)| k.as_str())
    }

    fn display(&self, now: i64, total: &mut Summary) -> Value {
        let rows: Vec<_> = self
            .symbols
            .values()
            .filter_map(|s| s.pair.clone())
            .collect();
        let status = if self.symbols.is_empty() {
            "no_candidates"
        } else if !self.on_time() {
            "late"
        } else if now < self.close {
            "collecting"
        } else if rows.len() == self.symbols.len() {
            "complete"
        } else if now >= self.close + FINISH_MINUTES * 60 || self.next_symbol().is_none() {
            "incomplete"
        } else {
            "processing"
        };
        // Require the entire frozen basket. A missing or suspended stock cannot disappear
        // from the sample and bias both returns towards the stocks that kept trading.
        let result = (status == "complete").then(|| {
            total.include(&rows);
            let mut daily = Summary::default();
            daily.include(&rows);
            daily.report()
        });
        json!({
            "date":self.date,"open":self.open,"close":self.close,"observed_at":self.observed_at,
            "status":status,"expected":self.symbols.len(),"matched":rows.len(),
            "symbols":self.symbols.keys().collect::<Vec<_>>(),
            "missing":self.symbols.iter().filter(|(_,s)|s.pair.is_none() && (s.attempts>0 || status=="incomplete"))
                .map(|(k,s)|json!({"symbol":k,"reason":s.gap})).collect::<Vec<_>>(),
            "costs":self.config.costs, "result":result
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Journal {
    pub days: Vec<Sample>,
}

impl Journal {
    pub fn insert(&mut self, sample: Sample) -> bool {
        if let Some(last) = self.days.last() {
            if last.open > sample.open
                || (last.date == sample.date
                    && (!last.symbols.is_empty() || sample.symbols.is_empty()))
            {
                return false;
            }
            // An empty first scan may be replaced before the first possible signal.
            if last.date == sample.date {
                self.days.pop();
            }
        }
        self.days.push(sample);
        if self.days.len() > LIMIT {
            self.days.remove(0);
        }
        true
    }

    pub fn report(&self, key: &str, now: i64) -> Value {
        let mut summary = Summary::default();
        let days: Vec<_> = self
            .days
            .iter()
            .rev()
            .filter(|d| d.signature == key)
            .map(|d| d.display(now, &mut summary))
            .collect();
        json!({
            "days":days,"summary":summary.report(),"wait_minutes":WAIT_MINUTES,
            "other_settings_days":self.days.len()-days.len(),"retention":LIMIT,
            "flatten_minutes":crate::autotrade::intraday::FLATTEN_MINUTES
        })
    }
}
