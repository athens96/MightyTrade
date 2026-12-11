use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::market::models::Candle;
use crate::quant::metrics::{
    benchmark_relative, build_tearsheet_with_metrics, drawdown_series, performance, trade_stats,
};
use crate::quant::strategies::Strategy;
use crate::trading::ticks;

#[derive(Debug, Clone)]
pub struct Bars {
    pub time: Vec<i64>,
    pub open: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub close: Vec<f64>,
    pub volume: Vec<f64>,
}

impl Bars {
    pub fn from_candles(candles: &[Candle]) -> Self {
        Self {
            time: candles.iter().map(|c| c.time).collect(),
            open: candles.iter().map(|c| c.open).collect(),
            high: candles.iter().map(|c| c.high).collect(),
            low: candles.iter().map(|c| c.low).collect(),
            close: candles.iter().map(|c| c.close).collect(),
            volume: candles.iter().map(|c| c.volume).collect(),
        }
    }

    pub fn to_candles(&self) -> Vec<Candle> {
        (0..self.len())
            .map(|i| Candle {
                time: self.time[i],
                open: self.open[i],
                high: self.high[i],
                low: self.low[i],
                close: self.close[i],
                volume: self.volume[i],
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.close.len()
    }

    pub fn is_empty(&self) -> bool {
        self.close.is_empty()
    }

    pub fn slice(&self, end: usize) -> Self {
        let e = end.min(self.len());
        Self {
            time: self.time[..e].to_vec(),
            open: self.open[..e].to_vec(),
            high: self.high[..e].to_vec(),
            low: self.low[..e].to_vec(),
            close: self.close[..e].to_vec(),
            volume: self.volume[..e].to_vec(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Order {
    pub side: String, // "buy" | "sell"
    pub kind: String, // "market" | "stop" | "limit"
    pub stop: Option<f64>,
    pub stop_from_open: Option<f64>,
    pub limit: Option<f64>,
    pub qty: Option<f64>,
    pub reason: String,
}

impl Order {
    pub fn market(side: &str, reason: impl Into<String>) -> Self {
        Self {
            side: side.to_string(),
            kind: "market".to_string(),
            stop: None,
            stop_from_open: None,
            limit: None,
            qty: None,
            reason: reason.into(),
        }
    }

    pub fn stop(side: &str, level: f64, qty: Option<f64>, reason: impl Into<String>) -> Self {
        Self {
            side: side.to_string(),
            kind: "stop".to_string(),
            stop: Some(level),
            stop_from_open: None,
            limit: None,
            qty,
            reason: reason.into(),
        }
    }

    pub fn limit(side: &str, level: f64, qty: Option<f64>, reason: impl Into<String>) -> Self {
        Self {
            side: side.to_string(),
            kind: "limit".to_string(),
            stop: None,
            stop_from_open: None,
            limit: Some(level),
            qty,
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Position {
    pub qty: f64,
    pub entry_price: f64,
    pub entry_index: isize,
    pub entry_atr: Option<f64>,
}

impl Position {
    pub fn flat() -> Self {
        Self {
            qty: 0.0,
            entry_price: 0.0,
            entry_index: -1,
            entry_atr: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.qty > 0.0
    }
}

#[derive(Debug, Clone)]
pub struct Context {
    pub position: Position,
    pub cash: f64,
    pub equity: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Costs {
    pub commission_pct: f64,
    pub tax_pct: f64,
    pub slippage_pct: f64,
}

impl Default for Costs {
    fn default() -> Self {
        Self {
            commission_pct: 0.015,
            tax_pct: 0.0,
            slippage_pct: 0.05,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoiStep {
    pub minutes: u64,
    pub target_pct: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RiskRules {
    pub stop_loss_pct: f64,
    pub take_profit_pct: f64,
    pub trailing_stop_pct: f64,
    #[serde(default)]
    pub roi_table: Vec<RoiStep>,
}

impl RiskRules {
    pub fn enabled(&self) -> bool {
        self.stop_loss_pct > 0.0
            || self.take_profit_pct > 0.0
            || self.trailing_stop_pct > 0.0
            || !self.roi_table.is_empty()
    }

    /// Freqtrade-style Minimal ROI: given elapsed minutes since entry, returns the active target profit %
    /// from the step with the largest `minutes <= elapsed_minutes`.
    pub fn roi_target_pct(&self, elapsed_minutes: u64) -> Option<f64> {
        let mut active: Option<f64> = None;
        for step in &self.roi_table {
            if step.minutes <= elapsed_minutes {
                active = Some(step.target_pct);
            } else {
                break;
            }
        }
        active
    }

    pub fn from_value(raw: Option<&Value>) -> Result<Self, String> {
        let Some(obj) = raw.and_then(|v| v.as_object()) else {
            return Ok(Self::default());
        };
        let parse_k = |k: &str| -> Result<f64, String> {
            let v = match obj.get(k) {
                None | Some(Value::Null) => 0.0,
                Some(Value::String(s)) if s.is_empty() => 0.0,
                Some(val) => val
                    .as_f64()
                    .or_else(|| val.as_str().and_then(|s| s.parse().ok()))
                    .ok_or_else(|| format!("{k} must be a number"))?,
            };
            if !(0.0..=80.0).contains(&v) {
                return Err(format!("{k} must be between 0 and 80"));
            }
            Ok((v * 10000.0).round() / 10000.0)
        };
        let mut roi_table = Vec::new();
        if let Some(arr) = obj.get("roi_table").and_then(|v| v.as_array()) {
            if arr.len() > 10 {
                return Err("roi_table supports at most 10 steps".to_string());
            }
            for item in arr {
                let Some(so) = item.as_object() else {
                    return Err("each roi_table item must be an object".to_string());
                };
                let mins = so
                    .get("minutes")
                    .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|x| x.max(0.0) as u64)))
                    .ok_or_else(|| "roi_table.minutes must be a non-negative integer".to_string())?;
                if mins > 432_000 {
                    return Err("roi_table.minutes must be <= 432000".to_string());
                }
                let pct = so
                    .get("target_pct")
                    .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                    .ok_or_else(|| "roi_table.target_pct must be a number".to_string())?;
                if !pct.is_finite() || !(-50.0..=200.0).contains(&pct) {
                    return Err("roi_table.target_pct must be between -50 and 200".to_string());
                }
                roi_table.push(RoiStep {
                    minutes: mins,
                    target_pct: (pct * 10000.0).round() / 10000.0,
                });
            }
            roi_table.sort_by_key(|s| s.minutes);
            roi_table.dedup_by(|a, b| a.minutes == b.minutes);
        }
        Ok(Self {
            stop_loss_pct: parse_k("stop_loss_pct")?,
            take_profit_pct: parse_k("take_profit_pct")?,
            trailing_stop_pct: parse_k("trailing_stop_pct")?,
            roi_table,
        })
    }

    pub fn to_value(&self) -> Value {
        json!({
            "stop_loss_pct": self.stop_loss_pct,
            "take_profit_pct": self.take_profit_pct,
            "trailing_stop_pct": self.trailing_stop_pct,
            "roi_table": self.roi_table,
        })
    }
}

#[derive(Debug, Clone)]
struct Trade {
    entry_time: i64,
    entry_price: f64,
    qty: f64,
    entry_reason: String,
    exit_time: Option<i64>,
    exit_price: Option<f64>,
    exit_reason: String,
    pnl: Option<f64>,
    return_pct: Option<f64>,
    bars: usize,
    open: bool,
    cost_basis: f64,
    entry_index: usize,
}

impl Trade {
    fn public(&self) -> Value {
        json!({
            "entry_time": self.entry_time,
            "entry_price": self.entry_price,
            "qty": self.qty,
            "entry_reason": self.entry_reason,
            "exit_time": self.exit_time,
            "exit_price": self.exit_price,
            "exit_reason": self.exit_reason,
            "pnl": self.pnl,
            "return_pct": self.return_pct,
            "bars": self.bars,
            "open": self.open,
        })
    }
}

pub fn buy_and_hold(
    bars: &Bars,
    start: usize,
    end: usize,
    capital: f64,
    costs: Costs,
    whole_shares: bool,
) -> Vec<f64> {
    let price = bars.close[start] * (1.0 + costs.slippage_pct / 100.0);
    let mut qty = capital / (price * (1.0 + costs.commission_pct / 100.0));
    if whole_shares {
        qty = qty.floor();
    }
    let cash = capital - qty * price * (1.0 + costs.commission_pct / 100.0);
    (start..end).map(|j| cash + qty * bars.close[j]).collect()
}

fn default_exec_market() -> String {
    "KR".to_string()
}

fn default_vol_impact_coeff() -> f64 {
    0.08
}

fn default_vol_spread_factor() -> f64 {
    0.03
}

fn default_max_participation_pct() -> f64 {
    10.0
}

fn default_limit_buffer_bps() -> f64 {
    5.0
}

fn default_true() -> bool {
    true
}

/// Realistic order execution & slippage simulation model (MT-41).
/// When `enabled()` is false (default / `legacy()`), the engine runs bit-for-bit identically
/// to the classic fixed-slippage simulator for full backward parity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionModel {
    /// Enable dynamic slippage (intraday volatility spread + volume participation impact).
    #[serde(default)]
    pub realistic: bool,
    /// Market code ("KR" or "US") used for tick-size rounding.
    #[serde(default = "default_exec_market")]
    pub market: String,
    /// Square-root market impact coefficient (`coeff * sqrt(order_value / bar_dollar_volume)`).
    #[serde(default = "default_vol_impact_coeff")]
    pub vol_impact_coeff: f64,
    /// Fraction of intraday bar range `(high - low) / open` added as volatility spread slip.
    #[serde(default = "default_vol_spread_factor")]
    pub vol_spread_factor: f64,
    /// Cap single-bar buy quantity to this % of bar volume (0 = disabled).
    #[serde(default = "default_max_participation_pct")]
    pub max_participation_pct: f64,
    /// Round fill prices adversely to exchange tick increments (KRX / US).
    #[serde(default = "default_true")]
    pub tick_round: bool,
    /// Require price penetration past limit price (queue buffer) instead of exact touch fill.
    #[serde(default = "default_true")]
    pub strict_limit_fill: bool,
    /// Extra penetration buffer in bps required for strict limit order fills.
    #[serde(default = "default_limit_buffer_bps")]
    pub limit_buffer_bps: f64,
}

impl Default for ExecutionModel {
    fn default() -> Self {
        Self::legacy()
    }
}

impl ExecutionModel {
    pub fn legacy() -> Self {
        Self {
            realistic: false,
            market: "KR".to_string(),
            vol_impact_coeff: 0.0,
            vol_spread_factor: 0.0,
            max_participation_pct: 0.0,
            tick_round: false,
            strict_limit_fill: false,
            limit_buffer_bps: 0.0,
        }
    }

    pub fn realistic_for(market: &str) -> Self {
        Self {
            realistic: true,
            market: market.to_uppercase(),
            vol_impact_coeff: default_vol_impact_coeff(),
            vol_spread_factor: default_vol_spread_factor(),
            max_participation_pct: default_max_participation_pct(),
            tick_round: true,
            strict_limit_fill: true,
            limit_buffer_bps: default_limit_buffer_bps(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.realistic || self.tick_round || self.strict_limit_fill || self.max_participation_pct > 0.0
    }

    pub fn from_value(v: Option<&Value>, market: &str) -> Result<Self, String> {
        let Some(val) = v else {
            return Ok(Self::legacy());
        };
        if val.is_null() {
            return Ok(Self::legacy());
        }
        let Some(obj) = val.as_object() else {
            return Err("execution must be an object".to_string());
        };
        let realistic = obj
            .get("realistic")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let base = if realistic {
            Self::realistic_for(market)
        } else {
            let mut m = Self::legacy();
            m.market = market.to_uppercase();
            m
        };
        let num = |k: &str, def: f64, lo: f64, hi: f64| -> Result<f64, String> {
            let Some(raw) = obj.get(k) else {
                return Ok(def);
            };
            if raw.is_null() {
                return Ok(def);
            }
            let x = raw
                .as_f64()
                .or_else(|| raw.as_str().and_then(|s| s.parse().ok()))
                .ok_or_else(|| format!("execution.{k} must be a number"))?;
            if !x.is_finite() || x < lo || x > hi {
                return Err(format!("execution.{k} must be between {lo} and {hi}"));
            }
            Ok(x)
        };
        let tick_round = obj
            .get("tick_round")
            .and_then(|x| x.as_bool())
            .unwrap_or(base.tick_round);
        let strict_limit_fill = obj
            .get("strict_limit_fill")
            .and_then(|x| x.as_bool())
            .unwrap_or(base.strict_limit_fill);
        Ok(Self {
            realistic,
            market: market.to_uppercase(),
            vol_impact_coeff: num("vol_impact_coeff", base.vol_impact_coeff, 0.0, 2.0)?,
            vol_spread_factor: num("vol_spread_factor", base.vol_spread_factor, 0.0, 0.5)?,
            max_participation_pct: num("max_participation_pct", base.max_participation_pct, 0.0, 100.0)?,
            tick_round,
            strict_limit_fill,
            limit_buffer_bps: num("limit_buffer_bps", base.limit_buffer_bps, 0.0, 200.0)?,
        })
    }

    pub fn to_value(&self) -> Value {
        json!({
            "realistic": self.realistic,
            "market": self.market,
            "vol_impact_coeff": self.vol_impact_coeff,
            "vol_spread_factor": self.vol_spread_factor,
            "max_participation_pct": self.max_participation_pct,
            "tick_round": self.tick_round,
            "strict_limit_fill": self.strict_limit_fill,
            "limit_buffer_bps": self.limit_buffer_bps,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExecutionStats {
    pub realistic: bool,
    pub tick_round: bool,
    pub strict_limit_fill: bool,
    pub fills_count: usize,
    pub avg_effective_slippage_bps: f64,
    pub max_effective_slippage_bps: f64,
    pub avg_tick_impact_bps: f64,
    pub unfilled_limit_orders: usize,
    pub volume_capped_fills: usize,
    pub max_volume_participation_pct: f64,
    pub total_slippage_cost: f64,
    pub summary_ko: String,
}

impl ExecutionStats {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

struct SimCore {
    equity: Vec<f64>,
    trades_pub: Vec<Value>,
    warnings: Vec<String>,
    in_market: usize,
    exec_stats: ExecutionStats,
}

#[allow(clippy::too_many_arguments)]
fn simulate_core(
    bars: &Bars,
    strategy: &mut dyn Strategy,
    capital: f64,
    costs: Costs,
    start_index: usize,
    whole_shares: bool,
    risk: RiskRules,
    regimes: Option<&[String]>,
    market_timing_mode: &str,
    exec: &ExecutionModel,
) -> Result<SimCore, String> {
    if bars.len() < 2 || start_index >= bars.len() - 1 {
        return Err("not enough bars for the backtest period".to_string());
    }
    strategy.prepare(bars);

    let mut cash = capital;
    let mut pos = Position::flat();
    let mut peak_price = 0.0f64;
    let mut trades: Vec<Trade> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut pending: Vec<Order> = Vec::new();
    let mut equity: Vec<f64> = Vec::with_capacity(bars.len() - start_index);
    let mut in_market = 0usize;
    let slip = costs.slippage_pct / 100.0;
    let comm = costs.commission_pct / 100.0;
    let tax_rate = costs.tax_pct / 100.0;
    let realistic_active = exec.enabled();

    let mut fills_count = 0usize;
    let mut slip_bps_sum = 0.0f64;
    let mut slip_bps_max = 0.0f64;
    let mut tick_bps_sum = 0.0f64;
    let mut unfilled_limit_orders = 0usize;
    let mut volume_capped_fills = 0usize;
    let mut max_participation_pct = 0.0f64;
    let mut total_slippage_cost = 0.0f64;

    let mut eval_fill = |o: &Order, j: usize, est_order_val: f64| -> Option<(f64, f64)> {
        let raw = match o.kind.as_str() {
            "market" => bars.open[j],
            "stop" => {
                let level = o.stop.unwrap_or_else(|| bars.open[j] + o.stop_from_open.unwrap_or(0.0));
                if o.side == "buy" {
                    if bars.high[j] < level {
                        return None;
                    }
                    bars.open[j].max(level)
                } else {
                    if bars.low[j] > level {
                        return None;
                    }
                    bars.open[j].min(level)
                }
            }
            "limit" => {
                let lim = o.limit?;
                if o.side == "buy" {
                    if bars.low[j] > lim {
                        return None;
                    }
                    if realistic_active && exec.strict_limit_fill {
                        let req_low = lim * (1.0 - exec.limit_buffer_bps / 10_000.0);
                        if bars.open[j] > lim && bars.low[j] >= req_low {
                            unfilled_limit_orders += 1;
                            return None;
                        }
                    }
                    bars.open[j].min(lim)
                } else {
                    if bars.high[j] < lim {
                        return None;
                    }
                    if realistic_active && exec.strict_limit_fill {
                        let req_high = lim * (1.0 + exec.limit_buffer_bps / 10_000.0);
                        if bars.open[j] < lim && bars.high[j] <= req_high {
                            unfilled_limit_orders += 1;
                            return None;
                        }
                    }
                    bars.open[j].max(lim)
                }
            }
            _ => return None,
        };

        if !realistic_active {
            let px = if o.side == "buy" {
                raw * (1.0 + slip)
            } else {
                raw * (1.0 - slip)
            };
            return Some((px, raw));
        }

        // Dynamic slippage for market / stop orders; passive limit orders execute at limit price without extra spread impact
        let is_passive_limit = o.kind == "limit";
        let mut eff_slip = if is_passive_limit { 0.0 } else { slip };

        if exec.realistic && !is_passive_limit {
            if exec.vol_spread_factor > 0.0 && bars.open[j] > 0.0 {
                let bar_range = ((bars.high[j] - bars.low[j]).max(0.0) / bars.open[j]).clamp(0.0, 0.30);
                eff_slip += (bar_range * exec.vol_spread_factor).min(0.015);
            }
            if exec.vol_impact_coeff > 0.0 && est_order_val > 0.0 {
                let bar_dollar_vol = (bars.volume[j].max(0.0) * bars.close[j].max(raw)).max(0.0);
                if bar_dollar_vol > 0.0 {
                    let participation = (est_order_val / bar_dollar_vol).min(1.0);
                    max_participation_pct = max_participation_pct.max(participation * 100.0);
                    eff_slip += (exec.vol_impact_coeff * participation.sqrt()).min(0.03);
                }
            }
        }

        let slipped = if o.side == "buy" {
            raw * (1.0 + eff_slip)
        } else {
            raw * (1.0 - eff_slip).max(0.01)
        };

        let final_px = if exec.tick_round && raw > 0.0 {
            let mode = if o.side == "buy" { "up" } else { "down" };
            let rounded = ticks::round_price(&exec.market, slipped, mode);
            if rounded > 0.0 { rounded } else { slipped }
        } else {
            slipped
        };

        if raw > 0.0 {
            let total_bps = ((final_px - raw).abs() / raw) * 10_000.0;
            let tick_bps = ((final_px - slipped).abs() / raw) * 10_000.0;
            fills_count += 1;
            slip_bps_sum += total_bps;
            if total_bps > slip_bps_max {
                slip_bps_max = total_bps;
            }
            tick_bps_sum += tick_bps;
        }
        Some((final_px, raw))
    };

    for j in start_index..bars.len() {
        let reg = regimes
            .and_then(|rs| rs.get(j))
            .map(|s| s.as_str())
            .unwrap_or("bull");
        let mt_scale: f64 = if (market_timing_mode == "block_buy" || market_timing_mode == "exit_all")
            && reg == "bear"
        {
            0.0
        } else if market_timing_mode == "half_size" {
            if reg == "bear" {
                0.5
            } else if reg == "caution" {
                0.75
            } else {
                1.0
            }
        } else {
            1.0
        };

        // Risk rules check
        let mut exited_by_risk = false;
        if pos.is_open() && risk.enabled() {
            let entry = pos.entry_price;
            let mut eff_stop: Option<f64> = None;
            let mut stop_reason = String::new();
            if risk.stop_loss_pct > 0.0 {
                eff_stop = Some(entry * (1.0 - risk.stop_loss_pct / 100.0));
                stop_reason = format!("공통 손절 (-{}%)", risk.stop_loss_pct);
            }
            if risk.trailing_stop_pct > 0.0 && peak_price > 0.0 {
                let tr_level = peak_price * (1.0 - risk.trailing_stop_pct / 100.0);
                if eff_stop.is_none_or(|e| tr_level > e) {
                    eff_stop = Some(tr_level);
                    stop_reason = format!("트레일링 스톱 (고점 대비 -{}%)", risk.trailing_stop_pct);
                }
            }
            if let Some(st_lv) = eff_stop {
                if bars.low[j] <= st_lv {
                    let o = Order::stop("sell", st_lv, None, stop_reason);
                    let est_val = pos.qty * st_lv;
                    if let Some((px, raw_px)) = eval_fill(&o, j, est_val) {
                        total_slippage_cost += pos.qty * (raw_px - px).abs();
                        let val = pos.qty * px;
                        let fee = val * comm;
                        let tax = val * tax_rate;
                        cash += val - fee - tax;
                        if let Some(t) = trades.last_mut() {
                            t.exit_time = Some(bars.time[j]);
                            t.exit_price = Some(px);
                            t.exit_reason = o.reason;
                            t.open = false;
                            let pnl = val - fee - tax - t.cost_basis;
                            t.pnl = Some(pnl);
                            t.return_pct = Some(pnl / t.cost_basis * 100.0);
                            t.bars = j - t.entry_index;
                        }
                        pos = Position::flat();
                        peak_price = 0.0;
                        exited_by_risk = true;
                    }
                }
            }
            if !exited_by_risk && risk.take_profit_pct > 0.0 {
                let tp_level = entry * (1.0 + risk.take_profit_pct / 100.0);
                if bars.high[j] >= tp_level {
                    let o = Order::limit(
                        "sell",
                        tp_level,
                        None,
                        format!("공통 익절 (+{}%)", risk.take_profit_pct),
                    );
                    let est_val = pos.qty * tp_level;
                    if let Some((px, raw_px)) = eval_fill(&o, j, est_val) {
                        total_slippage_cost += pos.qty * (raw_px - px).abs();
                        let val = pos.qty * px;
                        let fee = val * comm;
                        let tax = val * tax_rate;
                        cash += val - fee - tax;
                        if let Some(t) = trades.last_mut() {
                            t.exit_time = Some(bars.time[j]);
                            t.exit_price = Some(px);
                            t.exit_reason = o.reason;
                            t.open = false;
                            let pnl = val - fee - tax - t.cost_basis;
                            t.pnl = Some(pnl);
                            t.return_pct = Some(pnl / t.cost_basis * 100.0);
                            t.bars = j - t.entry_index;
                        }
                        pos = Position::flat();
                        peak_price = 0.0;
                        exited_by_risk = true;
                    }
                }
            }
            if !exited_by_risk && !risk.roi_table.is_empty() {
                let entry_ts = trades.last().map(|t| t.entry_time).unwrap_or(bars.time[j]);
                let elapsed_mins = ((bars.time[j] - entry_ts).max(0) / 60) as u64;
                if let Some(roi_pct) = risk.roi_target_pct(elapsed_mins) {
                    let roi_level = entry * (1.0 + roi_pct / 100.0);
                    if bars.high[j] >= roi_level {
                        let o = Order::limit(
                            "sell",
                            roi_level,
                            None,
                            format!("시간별 목표 익절 (ROI {elapsed_mins}분 · {roi_pct:+.1}%)"),
                        );
                        let est_val = pos.qty * roi_level;
                        if let Some((px, raw_px)) = eval_fill(&o, j, est_val) {
                            total_slippage_cost += pos.qty * (raw_px - px).abs();
                            let val = pos.qty * px;
                            let fee = val * comm;
                            let tax = val * tax_rate;
                            cash += val - fee - tax;
                            if let Some(t) = trades.last_mut() {
                                t.exit_time = Some(bars.time[j]);
                                t.exit_price = Some(px);
                                t.exit_reason = o.reason;
                                t.open = false;
                                let pnl = val - fee - tax - t.cost_basis;
                                t.pnl = Some(pnl);
                                t.return_pct = Some(pnl / t.cost_basis * 100.0);
                                t.bars = j - t.entry_index;
                            }
                            pos = Position::flat();
                            peak_price = 0.0;
                            exited_by_risk = true;
                        }
                    }
                }
            }
        }

        if !exited_by_risk && market_timing_mode == "exit_all" && reg == "bear" && pos.is_open() {
            let o = Order::market("sell", "마켓 타이밍 하락장 현금 대피");
            let est_val = pos.qty * bars.open[j];
            if let Some((px, raw_px)) = eval_fill(&o, j, est_val) {
                total_slippage_cost += pos.qty * (raw_px - px).abs();
                let val = pos.qty * px;
                let fee = val * comm;
                let tax = val * tax_rate;
                cash += val - fee - tax;
                if let Some(t) = trades.last_mut() {
                    t.exit_time = Some(bars.time[j]);
                    t.exit_price = Some(px);
                    t.exit_reason = o.reason;
                    t.open = false;
                    let pnl = val - fee - tax - t.cost_basis;
                    t.pnl = Some(pnl);
                    t.return_pct = Some(pnl / t.cost_basis * 100.0);
                    t.bars = j - t.entry_index;
                }
                pos = Position::flat();
                peak_price = 0.0;
                exited_by_risk = true;
            }
        }

        for o in pending.drain(..) {
            if o.side == "sell" {
                if exited_by_risk || !pos.is_open() {
                    continue;
                }
                let est_val = pos.qty * bars.open[j];
                if let Some((px, raw_px)) = eval_fill(&o, j, est_val) {
                    total_slippage_cost += pos.qty * (raw_px - px).abs();
                    let val = pos.qty * px;
                    let fee = val * comm;
                    let tax = val * tax_rate;
                    cash += val - fee - tax;
                    if let Some(t) = trades.last_mut() {
                        t.exit_time = Some(bars.time[j]);
                        t.exit_price = Some(px);
                        t.exit_reason = o.reason;
                        t.open = false;
                        let pnl = val - fee - tax - t.cost_basis;
                        t.pnl = Some(pnl);
                        t.return_pct = Some(pnl / t.cost_basis * 100.0);
                        t.bars = j - t.entry_index;
                    }
                    pos = Position::flat();
                    peak_price = 0.0;
                }
            } else {
                if pos.is_open() || mt_scale <= 0.0 {
                    continue;
                }
                let est_budget = cash * mt_scale.min(1.0);
                if let Some((px, raw_px)) = eval_fill(&o, j, est_budget) {
                    let affordable = est_budget / (px * (1.0 + comm));
                    let mut qty = o.qty.map(|q| (q * mt_scale).min(affordable)).unwrap_or(affordable);
                    if realistic_active && exec.max_participation_pct > 0.0 && bars.volume[j] > 0.0 {
                        let vol_cap = bars.volume[j] * (exec.max_participation_pct / 100.0);
                        if qty > vol_cap {
                            qty = vol_cap;
                            volume_capped_fills += 1;
                        }
                    }
                    if whole_shares {
                        qty = qty.floor();
                    }
                    if qty <= 0.0 {
                        if !warnings.iter().any(|w| w == "insufficient_capital") {
                            warnings.push("insufficient_capital".to_string());
                        }
                        continue;
                    }
                    total_slippage_cost += qty * (px - raw_px).abs();
                    let val = qty * px;
                    let fee = val * comm;
                    cash -= val + fee;
                    pos = Position {
                        qty,
                        entry_price: px,
                        entry_index: j as isize,
                        entry_atr: None,
                    };
                    peak_price = px.max(bars.high[j]);
                    trades.push(Trade {
                        entry_time: bars.time[j],
                        entry_price: px,
                        qty,
                        entry_reason: o.reason,
                        exit_time: None,
                        exit_price: None,
                        exit_reason: String::new(),
                        pnl: None,
                        return_pct: None,
                        bars: 0,
                        open: true,
                        cost_basis: val + fee,
                        entry_index: j,
                    });
                }
            }
        }

        if pos.is_open() {
            peak_price = peak_price.max(bars.high[j]);
            in_market += 1;
        }
        let eq = cash + pos.qty * bars.close[j];
        equity.push(eq);
        pending = strategy.on_bar(
            j,
            &Context {
                position: pos.clone(),
                cash,
                equity: eq,
            },
        );
    }

    if pos.is_open() {
        let last = bars.len() - 1;
        if let Some(t) = trades.last_mut() {
            let val = pos.qty * bars.close[last];
            let pnl = val - t.cost_basis;
            t.pnl = Some(pnl);
            t.return_pct = Some(pnl / t.cost_basis * 100.0);
            t.bars = last - t.entry_index;
        }
    }

    let r2 = |x: f64| (x * 100.0).round() / 100.0;
    let avg_slip_bps = if fills_count > 0 {
        r2(slip_bps_sum / fills_count as f64)
    } else {
        r2(costs.slippage_pct * 100.0)
    };
    let avg_tick_bps = if fills_count > 0 {
        r2(tick_bps_sum / fills_count as f64)
    } else {
        0.0
    };
    let summary_ko = if !realistic_active {
        format!(
            "고정 슬리피지 {:.2}% ({:.1}bps) 기준 시뮬레이션",
            costs.slippage_pct,
            costs.slippage_pct * 100.0
        )
    } else {
        let mut parts = vec![format!(
            "현실적 체결 적용 · 체결 {fills_count}건 평균 실효 슬리피지 {avg_slip_bps:.1}bps (최대 {:.1}bps)",
            r2(slip_bps_max)
        )];
        if exec.tick_round {
            parts.push(format!("호가 단위 보정 평균 {avg_tick_bps:.1}bps"));
        }
        if unfilled_limit_orders > 0 {
            parts.push(format!("지정가 미체결 {unfilled_limit_orders}건"));
        }
        if volume_capped_fills > 0 {
            parts.push(format!("거래량 한도 축소 {volume_capped_fills}건"));
        }
        parts.join(" · ")
    };

    let trades_pub: Vec<Value> = trades.iter().map(|t| t.public()).collect();
    Ok(SimCore {
        equity,
        trades_pub,
        warnings,
        in_market,
        exec_stats: ExecutionStats {
            realistic: exec.realistic,
            tick_round: exec.tick_round,
            strict_limit_fill: exec.strict_limit_fill,
            fills_count,
            avg_effective_slippage_bps: avg_slip_bps,
            max_effective_slippage_bps: r2(slip_bps_max),
            avg_tick_impact_bps: avg_tick_bps,
            unfilled_limit_orders,
            volume_capped_fills,
            max_volume_participation_pct: r2(max_participation_pct),
            total_slippage_cost: r2(total_slippage_cost),
            summary_ko,
        },
    })
}

fn merge_strategy_metrics(
    times: &[i64],
    equity: &[f64],
    bench: &[f64],
    trades_pub: &[Value],
) -> Value {
    let mut metrics = performance(times, equity);
    let rel = benchmark_relative(times, equity, bench);
    let tstats = trade_stats(trades_pub);
    if let Some(m) = metrics.as_object_mut() {
        if let Some(rm) = rel.as_object() {
            for (k, v) in rm {
                m.insert(k.clone(), v.clone());
            }
        }
        if let Some(ts) = tstats.as_object() {
            for (k, v) in ts {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    metrics
}

#[allow(clippy::too_many_arguments)]
pub fn run_backtest(
    bars: &Bars,
    strategy: &mut dyn Strategy,
    capital: f64,
    costs: Costs,
    start_index: usize,
    whole_shares: bool,
    risk: RiskRules,
    regimes: Option<&[String]>,
    market_timing_mode: &str,
) -> Result<Value, String> {
    run_backtest_with_execution(
        bars,
        strategy,
        capital,
        costs,
        start_index,
        whole_shares,
        risk,
        regimes,
        market_timing_mode,
        &ExecutionModel::legacy(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_backtest_with_execution(
    bars: &Bars,
    strategy: &mut dyn Strategy,
    capital: f64,
    costs: Costs,
    start_index: usize,
    whole_shares: bool,
    risk: RiskRules,
    regimes: Option<&[String]>,
    market_timing_mode: &str,
    exec: &ExecutionModel,
) -> Result<Value, String> {
    let core = simulate_core(
        bars,
        strategy,
        capital,
        costs,
        start_index,
        whole_shares,
        risk,
        regimes,
        market_timing_mode,
        exec,
    )?;

    let times = &bars.time[start_index..];
    let bench = buy_and_hold(bars, start_index, bars.len(), capital, costs, whole_shares);
    let dd = drawdown_series(&core.equity);

    let mut metrics = merge_strategy_metrics(times, &core.equity, &bench, &core.trades_pub);
    let tearsheet_metrics = metrics.clone();
    if let Some(m) = metrics.as_object_mut() {
        m.insert(
            "exposure_pct".to_string(),
            json!(core.in_market as f64 / core.equity.len() as f64 * 100.0),
        );
    }
    let tearsheet = build_tearsheet_with_metrics(times, &core.equity, Some(&dd), tearsheet_metrics);
    let r4 = |x: f64| (x * 10000.0).round() / 10000.0;
    let eq_pts: Vec<Value> = times
        .iter()
        .enumerate()
        .map(|(i, &t)| {
            json!({
                "time": t,
                "equity": r4(core.equity[i]),
                "benchmark": r4(bench[i]),
                "drawdown": r4(dd[i] * 100.0),
            })
        })
        .collect();

    Ok(json!({
        "equity": eq_pts,
        "metrics": metrics,
        "benchmark": performance(times, &bench),
        "trades": core.trades_pub,
        "warnings": core.warnings,
        "tearsheet": tearsheet,
        "execution": exec.to_value(),
        "execution_stats": core.exec_stats.to_value(),
    }))
}

pub(crate) struct ArenaBacktestOutput {
    pub metrics: Value,
    pub benchmark: Value,
    pub trades: Vec<Value>,
    pub equity: Vec<f64>,
}

/// Lean backtest execution path for Strategy Arena: skips unused QuantStats tear-sheet construction
/// and full JSON equity point allocation, and reuses precomputed buy-and-hold benchmarks when possible.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_backtest_for_arena(
    bars: &Bars,
    strategy: &mut dyn Strategy,
    capital: f64,
    costs: Costs,
    start_index: usize,
    whole_shares: bool,
    risk: RiskRules,
    regimes: Option<&[String]>,
    market_timing_mode: &str,
    precomputed_bench: Option<(&[f64], &Value)>,
) -> Result<ArenaBacktestOutput, String> {
    let legacy = ExecutionModel::legacy();
    let core = simulate_core(
        bars,
        strategy,
        capital,
        costs,
        start_index,
        whole_shares,
        risk,
        regimes,
        market_timing_mode,
        &legacy,
    )?;
    let times = &bars.time[start_index..];
    let owned_bench;
    let (bench_slice, bench_metrics) = match precomputed_bench {
        Some((b_vec, b_val)) if b_vec.len() == times.len() => (b_vec, b_val.clone()),
        _ => {
            owned_bench = buy_and_hold(bars, start_index, bars.len(), capital, costs, whole_shares);
            let bm = performance(times, &owned_bench);
            (owned_bench.as_slice(), bm)
        }
    };
    let mut metrics = merge_strategy_metrics(times, &core.equity, bench_slice, &core.trades_pub);
    if let Some(m) = metrics.as_object_mut() {
        m.insert(
            "exposure_pct".to_string(),
            json!(core.in_market as f64 / core.equity.len() as f64 * 100.0),
        );
    }
    Ok(ArenaBacktestOutput {
        metrics,
        benchmark: bench_metrics,
        trades: core.trades_pub,
        equity: core.equity,
    })
}
