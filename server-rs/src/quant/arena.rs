//! Strategy Arena (MT-36): VectorBT-inspired parallel multi-strategy tournament using `rayon`.

use chrono::DateTime;
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::quant::engine::{buy_and_hold, run_backtest_for_arena, Bars, Costs, RiskRules};
use crate::quant::metrics::performance;
use crate::quant::risk_audit;
use crate::quant::strategies::{all_specs, StrategySpec};

#[derive(Debug, Clone)]
pub struct TimeframeData {
    pub bars: Bars,
    pub base_start: usize,
}

fn day_str(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|d| d.date_naive().to_string())
        .unwrap_or_else(|| "1970-01-01".to_string())
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn downsample_equity_slices(times: &[i64], equity: &[f64], max_pts: usize) -> Vec<Value> {
    let n = times.len().min(equity.len());
    if n == 0 {
        return Vec::new();
    }
    let r4 = |x: f64| (x * 10000.0).round() / 10000.0;
    let start_eq = r4(equity[0]);
    if start_eq <= 0.0 {
        return Vec::new();
    }
    let stride = (n / max_pts.max(2)).max(1);
    let mut out = Vec::with_capacity((n / stride) + 2);
    for i in (0..n).step_by(stride) {
        let eq = r4(equity[i]);
        out.push(json!({
            "time": times[i],
            "date": day_str(times[i]),
            "return_pct": round2((eq / start_eq - 1.0) * 100.0),
        }));
    }
    if out.last().and_then(|v| v["time"].as_i64()) != Some(times[n - 1]) {
        let eq = r4(equity[n - 1]);
        out.push(json!({
            "time": times[n - 1],
            "date": day_str(times[n - 1]),
            "return_pct": round2((eq / start_eq - 1.0) * 100.0),
        }));
    }
    out
}

fn downsample_bench_curve(times: &[i64], bench: &[f64], max_pts: usize) -> Vec<Value> {
    let n = times.len().min(bench.len());
    if n == 0 || bench[0] <= 0.0 {
        return Vec::new();
    }
    let start_b = bench[0];
    let stride = (n / max_pts.max(2)).max(1);
    let mut out = Vec::new();
    for i in (0..n).step_by(stride) {
        out.push(json!({
            "time": times[i],
            "date": day_str(times[i]),
            "return_pct": round2((bench[i] / start_b - 1.0) * 100.0),
        }));
    }
    if out.last().and_then(|v| v["time"].as_i64()) != Some(times[n - 1]) {
        out.push(json!({
            "time": times[n - 1],
            "date": day_str(times[n - 1]),
            "return_pct": round2((bench[n - 1] / start_b - 1.0) * 100.0),
        }));
    }
    out
}

fn grade_from_verdict(verdict: &str) -> (&'static str, &'static str) {
    match verdict {
        "PASS" => ("KEEP", "통과 (KEEP)"),
        "CAUTION" => ("CAUTION", "주의"),
        _ => ("KILL", "탈락 (KILL)"),
    }
}

fn metric_sort_key(row: &Value, sort_by: &str) -> f64 {
    if row.get("error").is_some_and(|v| !v.is_null()) {
        return f64::NEG_INFINITY;
    }
    let m = &row["metrics"];
    match sort_by {
        "total_return_pct" => m["total_return_pct"].as_f64().unwrap_or(f64::NEG_INFINITY),
        "cagr_pct" => m["cagr_pct"]
            .as_f64()
            .or_else(|| m["total_return_pct"].as_f64())
            .unwrap_or(f64::NEG_INFINITY),
        "calmar" => m["calmar"].as_f64().unwrap_or(f64::NEG_INFINITY),
        "sortino" => m["sortino"].as_f64().unwrap_or(f64::NEG_INFINITY),
        "profit_factor" => m["profit_factor"].as_f64().unwrap_or(f64::NEG_INFINITY),
        "win_rate_pct" => m["win_rate_pct"].as_f64().unwrap_or(f64::NEG_INFINITY),
        "mdd_pct" => m["mdd_pct"].as_f64().unwrap_or(f64::NEG_INFINITY), // less negative = higher
        _ => m["sharpe"].as_f64().unwrap_or(f64::NEG_INFINITY),
    }
}

pub fn filter_specs(category: &str) -> Vec<&'static StrategySpec> {
    all_specs()
        .into_iter()
        .filter(|s| match category {
            "swing" => s.category == "swing",
            "daytrade" => s.category == "daytrade",
            "daily" => s.timeframe == "1d",
            _ => true,
        })
        .collect()
}

pub fn run_arena(
    tf_data: &HashMap<String, TimeframeData>,
    specs: &[&'static StrategySpec],
    capital: f64,
    costs: Costs,
    risk: RiskRules,
    daily_regimes: Option<&[String]>,
    market_timing_mode: &str,
    sort_by: &str,
) -> Value {
    // Precompute buy-and-hold benchmark once per timeframe at base_start so strategies sharing
    // the same (timeframe, base_start) avoid repeating buy_and_hold + performance() work.
    let base_benchmarks: HashMap<&str, (usize, Vec<f64>, Value)> = tf_data
        .iter()
        .filter_map(|(tf, data)| {
            let s = data.base_start.min(data.bars.len().saturating_sub(1));
            if data.bars.len() >= 2 && s < data.bars.len() - 1 {
                let bh = buy_and_hold(&data.bars, s, data.bars.len(), capital, costs, true);
                let bm = performance(&data.bars.time[s..], &bh);
                Some((tf.as_str(), (s, bh, bm)))
            } else {
                None
            }
        })
        .collect();

    let mut rows: Vec<Value> = specs
        .par_iter()
        .map(|spec| {
            let empty_params = json!({});
            let mut strat = match (spec.build)(&empty_params) {
                Ok(s) => s,
                Err(e) => {
                    return json!({
                        "strategy": spec.id,
                        "name": spec.name,
                        "category": spec.category,
                        "timeframe": spec.timeframe,
                        "theory": spec.theory,
                        "summary": spec.summary,
                        "params": {},
                        "error": e,
                    });
                }
            };
            let params_json = strat.params_json();
            let Some(data) = tf_data.get(spec.timeframe) else {
                return json!({
                    "strategy": spec.id,
                    "name": spec.name,
                    "category": spec.category,
                    "timeframe": spec.timeframe,
                    "theory": spec.theory,
                    "summary": spec.summary,
                    "params": params_json,
                    "error": format!("{} 캔들 데이터를 불러올 수 없습니다", spec.timeframe),
                });
            };

            let start = data.base_start.max(strat.warmup());
            if data.bars.len() < 2 || start >= data.bars.len() - 1 {
                return json!({
                    "strategy": spec.id,
                    "name": spec.name,
                    "category": spec.category,
                    "timeframe": spec.timeframe,
                    "theory": spec.theory,
                    "summary": spec.summary,
                    "params": params_json,
                    "error": "전략 워밍업 기간에 비해 데이터가 부족합니다",
                });
            }

            let reg = if spec.timeframe == "1d" {
                daily_regimes
            } else {
                None
            };
            let mt = if spec.timeframe == "1d" {
                market_timing_mode
            } else {
                "off"
            };
            let pre_bench = base_benchmarks
                .get(spec.timeframe)
                .filter(|(bs, _, _)| *bs == start)
                .map(|(_, bh, bm)| (bh.as_slice(), bm));

            match run_backtest_for_arena(
                &data.bars,
                strat.as_mut(),
                capital,
                costs,
                start,
                true,
                risk.clone(),
                reg,
                mt,
                pre_bench,
            ) {
                Ok(bt) => {
                    let audit = risk_audit::audit_backtest(
                        &bt.metrics,
                        &bt.benchmark,
                        &bt.trades,
                        spec.timeframe,
                    );
                    let verdict = audit["verdict"].as_str().unwrap_or("FAIL");
                    let (grade, grade_label) = grade_from_verdict(verdict);
                    let curve = downsample_equity_slices(&data.bars.time[start..], &bt.equity, 120);
                    json!({
                        "strategy": spec.id,
                        "name": spec.name,
                        "category": spec.category,
                        "timeframe": spec.timeframe,
                        "theory": spec.theory,
                        "summary": spec.summary,
                        "params": params_json,
                        "metrics": bt.metrics,
                        "benchmark": bt.benchmark,
                        "risk_audit": {
                            "verdict": verdict,
                            "grade": grade,
                            "grade_label": grade_label,
                            "passed": audit["passed"],
                            "warned": audit["warned"],
                            "failed": audit["failed"],
                            "summary": audit["summary"],
                        },
                        "curve": curve,
                        "error": Value::Null,
                    })
                }
                Err(e) => json!({
                    "strategy": spec.id,
                    "name": spec.name,
                    "category": spec.category,
                    "timeframe": spec.timeframe,
                    "theory": spec.theory,
                    "summary": spec.summary,
                    "params": params_json,
                    "error": e,
                }),
            }
        })
        .collect();

    // Sort descending by objective (ties broken by total_return_pct then strategy id for determinism)
    rows.sort_by(|a, b| {
        let ka = metric_sort_key(a, sort_by);
        let kb = metric_sort_key(b, sort_by);
        kb.total_cmp(&ka)
            .then_with(|| {
                let ra = metric_sort_key(a, "total_return_pct");
                let rb = metric_sort_key(b, "total_return_pct");
                rb.total_cmp(&ra)
            })
            .then_with(|| {
                let sa = a["strategy"].as_str().unwrap_or("");
                let sb = b["strategy"].as_str().unwrap_or("");
                sa.cmp(sb)
            })
    });

    let mut pass_cnt = 0usize;
    let mut caution_cnt = 0usize;
    let mut fail_cnt = 0usize;
    let mut err_cnt = 0usize;

    for (idx, row) in rows.iter_mut().enumerate() {
        if let Some(obj) = row.as_object_mut() {
            obj.insert("rank".to_string(), json!(idx + 1));
            if obj.get("error").is_some_and(|v| !v.is_null()) {
                err_cnt += 1;
            } else {
                match obj
                    .get("risk_audit")
                    .and_then(|v| v.get("verdict"))
                    .and_then(|v| v.as_str())
                {
                    Some("PASS") => pass_cnt += 1,
                    Some("CAUTION") => caution_cnt += 1,
                    _ => fail_cnt += 1,
                }
            }
        }
    }

    let (benchmark_metrics, benchmark_curve, period_obj) =
        if let (Some(d1), Some((s, bh, bm))) = (tf_data.get("1d"), base_benchmarks.get("1d")) {
            let times = &d1.bars.time[*s..];
            (
                bm.clone(),
                downsample_bench_curve(times, bh, 120),
                json!({ "start": times[0], "end": times[times.len() - 1] }),
            )
        } else {
            (json!({}), vec![], json!(null))
        };

    json!({
        "total": rows.len(),
        "completed": rows.len().saturating_sub(err_cnt),
        "failed_runs": err_cnt,
        "summary": {
            "keep": pass_cnt,
            "caution": caution_cnt,
            "kill": fail_cnt,
        },
        "sort_by": sort_by,
        "benchmark": benchmark_metrics,
        "benchmark_curve": benchmark_curve,
        "period": period_obj,
        "items": rows,
    })
}
