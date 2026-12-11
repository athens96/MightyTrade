//! Automated Look-Ahead Bias & Point-in-Time Causality Audit (MT-41).
//!
//! Verifies that:
//! 1. All built-in strategies (swing + quant151 + daytrade) are strictly causal with respect to
//!    future OHLCV data (wildly mutating bars `> t` does not alter `on_bar(t, ctx)` by even 1 bit).
//! 2. All daily strategies are additionally invariant to hard suffix truncation (`bars.slice(t + 1)`).
//! 3. All algorithmic daytrade extractors & screener feature calculators depend only on bars `<= t`.
//! 4. The backtest execution engine never fills an order on the same bar its signal was emitted.

use serde::Serialize;
use serde_json::json;

use crate::autotrade::extractors::{score_bars_for_extractor, ALGORITHMIC_EXTRACTOR_IDS};
use crate::quant::engine::{run_backtest_with_execution, Bars, Context, Costs, ExecutionModel, Order, Position, RiskRules};
use crate::quant::screener;
use crate::quant::strategies::{all_specs, Strategy, StrategySpec};

#[derive(Debug, Clone, Serialize)]
pub struct AuditItem {
    pub id: String,
    pub category: String,
    pub passed: bool,
    pub checked_points: usize,
    pub violations: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LookaheadAuditReport {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub items: Vec<AuditItem>,
}

/// Deterministic synthetic daily or intraday bar series with rich trends, pullbacks, gaps, and swings
/// so every strategy triggers both flat-entry and open-position exit logic during auditing.
pub fn synthetic_audit_bars(len: usize, intraday: bool) -> Bars {
    let mut time = Vec::with_capacity(len);
    let mut open = Vec::with_capacity(len);
    let mut high = Vec::with_capacity(len);
    let mut low = Vec::with_capacity(len);
    let mut close = Vec::with_capacity(len);
    let mut volume = Vec::with_capacity(len);

    // Start on a clean Monday UTC timestamp (2024-01-01 00:00:00 UTC)
    let mut px = 50_000.0_f64;

    for i in 0..len {
        let ts: i64 = if intraday {
            let day = (i / 24) as i64;
            let bar_in_day = (i % 24) as i64;
            1_704_067_200 + day * 86_400 + bar_in_day * 900
        } else {
            1_704_067_200 + (i as i64) * 86_400
        };
        let wave1 = ((i as f64) * 0.17).sin() * 0.025;
        let wave2 = ((i as f64) * 0.53).cos() * 0.014;
        let shock = if i % 29 == 7 {
            0.045
        } else if i % 31 == 13 {
            -0.042
        } else {
            0.0
        };
        let gap = if i % 11 == 3 { 0.012 } else if i % 13 == 5 { -0.011 } else { 0.0 };
        let o = (px * (1.0 + gap)).max(100.0);
        let c = (o * (1.0 + wave1 + wave2 + shock)).max(100.0);
        let spread = (0.008 + ((i % 7) as f64) * 0.003) * o.max(c);
        let h = o.max(c) + spread;
        let l = (o.min(c) - spread).max(50.0);
        let v = 100_000.0 + ((i * 7919) % 450_000) as f64;

        time.push(ts);
        open.push(o);
        high.push(h);
        low.push(l);
        close.push(c);
        volume.push(v);
        px = c;
    }

    Bars {
        time,
        open,
        high,
        low,
        close,
        volume,
    }
}

/// Perturbs all OHLCV values strictly after index `t` (`k > t`) while keeping timestamps intact
/// (calendar session schedules are known in advance, whereas future prices & volumes are unknown).
pub fn mutate_future_ohlcv(bars: &Bars, t: usize, spike: bool) -> Bars {
    let mut out = bars.clone();
    let mult = if spike { 8.5 } else { 0.12 };
    let vmult = if spike { 40.0 } else { 0.02 };
    for k in (t + 1)..out.len() {
        out.open[k] = (out.open[k] * mult).max(1.0);
        out.high[k] = (out.high[k] * mult * 1.15).max(out.open[k]);
        out.low[k] = (out.low[k] * mult * 0.85).max(0.5);
        out.close[k] = (out.close[k] * mult * (if k % 2 == 0 { 1.07 } else { 0.93 })).max(1.0);
        out.high[k] = out.high[k].max(out.open[k]).max(out.close[k]);
        out.low[k] = out.low[k].min(out.open[k]).min(out.close[k]);
        out.volume[k] = (out.volume[k] * vmult).max(1.0);
    }
    out
}

fn orders_signature(orders: &[Order]) -> Vec<String> {
    orders
        .iter()
        .map(|o| {
            let fmt_opt = |x: Option<f64>| match x {
                Some(v) => format!("{v:.10}"),
                None => "None".to_string(),
            };
            format!(
                "{}|{}|{}|{}|{}|{}|{}",
                o.side,
                o.kind,
                fmt_opt(o.stop),
                fmt_opt(o.stop_from_open),
                fmt_opt(o.limit),
                fmt_opt(o.qty),
                o.reason
            )
        })
        .collect()
}

/// Audits a single `StrategySpec` for future OHLCV leakage (and suffix-truncation invariance for daily specs).
pub fn audit_strategy_spec(spec: &'static StrategySpec) -> AuditItem {
    let intraday = spec.timeframe != "1d";
    let base_bars = synthetic_audit_bars(if intraday { 360 } else { 420 }, intraday);

    let build = || -> Result<Box<dyn Strategy>, String> { (spec.build)(&json!({})) };
    let Ok(mut base_strat) = build() else {
        return AuditItem {
            id: spec.id.to_string(),
            category: spec.category.to_string(),
            passed: false,
            checked_points: 0,
            violations: vec!["failed to construct default strategy".to_string()],
        };
    };

    let warmup = base_strat.warmup();
    base_strat.prepare(&base_bars);

    let start = warmup.max(10);
    let end = base_bars.len().saturating_sub(15);
    let step = ((end.saturating_sub(start)) / 10).max(1);
    let mut probe_indices: Vec<usize> = (start..end).step_by(step).collect();
    if probe_indices.is_empty() && start < base_bars.len() - 1 {
        probe_indices.push(start);
    }

    let mut violations = Vec::new();
    let mut checked = 0usize;

    for &t in &probe_indices {
        let flat_ctx = Context {
            position: Position::flat(),
            cash: 10_000_000.0,
            equity: 10_000_000.0,
        };
        let entry_idx = t.saturating_sub(3);
        let open_ctx = Context {
            position: Position {
                qty: 100.0,
                entry_price: base_bars.close[entry_idx],
                entry_index: entry_idx as isize,
                entry_atr: Some(base_bars.close[entry_idx] * 0.02),
            },
            cash: 5_000_000.0,
            equity: 5_000_000.0 + 100.0 * base_bars.close[t],
        };

        let ref_flat = orders_signature(&base_strat.on_bar(t, &flat_ctx));
        let ref_open = orders_signature(&base_strat.on_bar(t, &open_ctx));

        // 1. Future OHLCV spike + crash mutation test
        for &(label, spike) in &[("spike", true), ("crash", false)] {
            let mutated = mutate_future_ohlcv(&base_bars, t, spike);
            if let Ok(mut s2) = build() {
                s2.prepare(&mutated);
                let got_flat = orders_signature(&s2.on_bar(t, &flat_ctx));
                let got_open = orders_signature(&s2.on_bar(t, &open_ctx));
                if got_flat != ref_flat {
                    violations.push(format!(
                        "t={t} ({label}, flat): expected {ref_flat:?}, got {got_flat:?}"
                    ));
                }
                if got_open != ref_open {
                    violations.push(format!(
                        "t={t} ({label}, open): expected {ref_open:?}, got {got_open:?}"
                    ));
                }
            }
            checked += 2;
        }

        // 2. Hard prefix truncation test for daily strategies (no future bars exist at all)
        if !intraday {
            let truncated = base_bars.slice(t + 1);
            if let Ok(mut s3) = build() {
                s3.prepare(&truncated);
                let got_flat = orders_signature(&s3.on_bar(t, &flat_ctx));
                let got_open = orders_signature(&s3.on_bar(t, &open_ctx));
                if got_flat != ref_flat {
                    violations.push(format!(
                        "t={t} (truncated, flat): expected {ref_flat:?}, got {got_flat:?}"
                    ));
                }
                if got_open != ref_open {
                    violations.push(format!(
                        "t={t} (truncated, open): expected {ref_open:?}, got {got_open:?}"
                    ));
                }
            }
            checked += 2;
        }
    }

    AuditItem {
        id: spec.id.to_string(),
        category: spec.category.to_string(),
        passed: violations.is_empty(),
        checked_points: checked,
        violations,
    }
}

/// Runs look-ahead bias audits across all registered built-in strategies.
pub fn audit_all_strategies() -> LookaheadAuditReport {
    let items: Vec<AuditItem> = all_specs().into_iter().map(audit_strategy_spec).collect();
    let passed = items.iter().filter(|i| i.passed).count();
    let total = items.len();
    LookaheadAuditReport {
        total,
        passed,
        failed: total - passed,
        items,
    }
}

/// Audits all algorithmic daytrade extractors & screener bar-stat calculators for point-in-time causality.
pub fn audit_all_extractors_and_screener() -> LookaheadAuditReport {
    let base_bars = synthetic_audit_bars(320, false);
    let probe_t = 220usize;
    let prefix = base_bars.slice(probe_t + 1);
    let mutated_spike = mutate_future_ohlcv(&base_bars, probe_t, true).slice(probe_t + 1);
    let mutated_crash = mutate_future_ohlcv(&base_bars, probe_t, false).slice(probe_t + 1);

    let mut items = Vec::new();
    for &eid in ALGORITHMIC_EXTRACTOR_IDS {
        let mut violations = Vec::new();
        let ref_s = score_bars_for_extractor(eid, "005930", "삼성전자", &prefix, None);
        let spk_s = score_bars_for_extractor(eid, "005930", "삼성전자", &mutated_spike, None);
        let crh_s = score_bars_for_extractor(eid, "005930", "삼성전자", &mutated_crash, None);
        match (ref_s, spk_s, crh_s) {
            (Some(a), Some(b), Some(c)) => {
                if a.score.to_bits() != b.score.to_bits() || a.qualified != b.qualified {
                    violations.push(format!("spike mismatch: ref={} got={}", a.score, b.score));
                }
                if a.score.to_bits() != c.score.to_bits() || a.qualified != c.qualified {
                    violations.push(format!("crash mismatch: ref={} got={}", a.score, c.score));
                }
            }
            _ => violations.push("extractor returned None on 221-bar prefix".to_string()),
        }
        items.push(AuditItem {
            id: format!("extractor:{eid}"),
            category: "extractor".to_string(),
            passed: violations.is_empty(),
            checked_points: 2,
            violations,
        });
    }

    // Screener row-stats prefix check
    let costs = Costs::default();
    let ref_row = screener::compute_row_stats(&prefix, None, 10_000_000.0, costs);
    let spk_row = screener::compute_row_stats(&mutated_spike, None, 10_000_000.0, costs);
    let mut sc_violations = Vec::new();
    if ref_row != spk_row {
        sc_violations.push("compute_row_stats diverged on future-mutated bars".to_string());
    }
    items.push(AuditItem {
        id: "screener:compute_row_stats".to_string(),
        category: "screener".to_string(),
        passed: sc_violations.is_empty(),
        checked_points: 1,
        violations: sc_violations,
    });

    let passed = items.iter().filter(|i| i.passed).count();
    let total = items.len();
    LookaheadAuditReport {
        total,
        passed,
        failed: total - passed,
        items,
    }
}

/// Verifies that the backtest engine never fills an order on the signal bar itself,
/// and that mutating bars strictly after `cutoff` never changes any trade entered on or before `cutoff`.
pub fn audit_engine_causality() -> Result<(), String> {
    struct SingleSignalAt {
        target: usize,
    }
    impl Strategy for SingleSignalAt {
        fn id(&self) -> &'static str {
            "audit_single_signal"
        }
        fn params_json(&self) -> serde_json::Value {
            json!({})
        }
        fn warmup(&self) -> usize {
            5
        }
        fn prepare(&mut self, _bars: &Bars) {}
        fn on_bar(&self, i: usize, ctx: &Context) -> Vec<Order> {
            if i == self.target && !ctx.position.is_open() {
                vec![Order::market("buy", "audit buy")]
            } else if i == self.target + 5 && ctx.position.is_open() {
                vec![Order::market("sell", "audit sell")]
            } else {
                vec![]
            }
        }
    }

    let bars = synthetic_audit_bars(120, false);
    let signal_idx = 30usize;
    let exec = ExecutionModel::realistic_for("KR");
    let costs = Costs {
        commission_pct: 0.015,
        tax_pct: 0.20,
        slippage_pct: 0.05,
    };

    let mut s1 = SingleSignalAt { target: signal_idx };
    let res1 = run_backtest_with_execution(
        &bars,
        &mut s1,
        10_000_000.0,
        costs,
        10,
        true,
        RiskRules::default(),
        None,
        "off",
        &exec,
    )?;
    let trades1 = res1["trades"]
        .as_array()
        .ok_or("missing trades array")?;
    if trades1.len() != 1 {
        return Err(format!("expected 1 trade, got {}", trades1.len()));
    }
    let entry_t = trades1[0]["entry_time"].as_i64().unwrap_or(0);
    let exit_t = trades1[0]["exit_time"].as_i64().unwrap_or(0);
    // Signal emitted at bar 30 -> MUST fill on bar 31 (never bar 30!)
    if entry_t != bars.time[signal_idx + 1] {
        return Err(format!(
            "entry filled at {entry_t}, expected next bar {} (signal bar {})",
            bars.time[signal_idx + 1],
            bars.time[signal_idx]
        ));
    }
    // Exit signal emitted at bar 35 -> MUST fill on bar 36
    if exit_t != bars.time[signal_idx + 6] {
        return Err(format!(
            "exit filled at {exit_t}, expected next bar {}",
            bars.time[signal_idx + 6]
        ));
    }

    // Mutate bars strictly after exit fill bar (signal_idx + 6) -> trade entry & exit & pnl MUST be identical!
    let mutated = mutate_future_ohlcv(&bars, signal_idx + 6, true);
    let mut s2 = SingleSignalAt { target: signal_idx };
    let res2 = run_backtest_with_execution(
        &mutated,
        &mut s2,
        10_000_000.0,
        costs,
        10,
        true,
        RiskRules::default(),
        None,
        "off",
        &exec,
    )?;
    let trades2 = res2["trades"].as_array().ok_or("missing trades2")?;
    if trades1 != trades2 {
        return Err("mutating bars after exit changed prior trade execution".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_18_strategies_have_zero_lookahead_bias() {
        let rep = audit_all_strategies();
        assert_eq!(rep.total, 18, "expected all 18 strategies audited");
        let failed: Vec<_> = rep
            .items
            .iter()
            .filter(|i| !i.passed)
            .map(|i| format!("{}: {:?}", i.id, i.violations))
            .collect();
        assert!(
            failed.is_empty(),
            "Look-ahead bias detected in strategies:\n{}",
            failed.join("\n")
        );
    }

    #[test]
    fn all_extractors_and_screener_are_point_in_time() {
        let rep = audit_all_extractors_and_screener();
        let failed: Vec<_> = rep
            .items
            .iter()
            .filter(|i| !i.passed)
            .map(|i| format!("{}: {:?}", i.id, i.violations))
            .collect();
        assert!(
            failed.is_empty(),
            "Look-ahead bias detected in extractors/screener:\n{}",
            failed.join("\n")
        );
    }

    #[test]
    fn backtest_engine_never_fills_on_signal_bar() {
        audit_engine_causality().expect("backtest engine must be strictly causal");
    }
}

