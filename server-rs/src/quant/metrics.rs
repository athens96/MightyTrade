use chrono::{Datelike, DateTime};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

const PERIODS_PER_YEAR: f64 = 252.0;

fn clean(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

fn round4(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn day_str(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|d| d.date_naive().to_string())
        .unwrap_or_else(|| "1970-01-01".to_string())
}

fn percentile_sorted(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let q = q.clamp(0.0, 1.0);
    let idx = q * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    if lo == hi {
        Some(sorted[lo])
    } else {
        let frac = idx - lo as f64;
        Some(sorted[lo] * (1.0 - frac) + sorted[hi] * frac)
    }
}

pub fn drawdown_series(equity: &[f64]) -> Vec<f64> {
    let mut peak = f64::NEG_INFINITY;
    let mut out = Vec::with_capacity(equity.len());
    for &e in equity {
        if e > peak {
            peak = e;
        }
        out.push(if peak > 0.0 { e / peak - 1.0 } else { 0.0 });
    }
    out
}

fn periods_per_year(times: &[i64]) -> f64 {
    if times.len() < 2 {
        return PERIODS_PER_YEAR;
    }
    let mut diffs: Vec<i64> = (1..times.len())
        .map(|i| times[i] - times[i - 1])
        .filter(|&d| d > 0)
        .collect();
    if diffs.is_empty() {
        return PERIODS_PER_YEAR;
    }
    diffs.sort_unstable();
    let step = diffs[diffs.len() / 2];
    if step >= 43200 {
        PERIODS_PER_YEAR
    } else {
        PERIODS_PER_YEAR * (6.5 * 3600.0 / step as f64)
    }
}

pub fn performance(times: &[i64], equity: &[f64]) -> Value {
    if times.is_empty() || equity.is_empty() {
        return json!({});
    }
    let n = times.len().min(equity.len());
    let times = &times[..n];
    let equity = &equity[..n];
    let start = equity[0];
    let end = equity[n - 1];
    let years = (times[n - 1] - times[0]) as f64 / 86400.0 / 365.25;
    let ppy = periods_per_year(times);
    let rets: Vec<f64> = (1..n)
        .filter(|&i| equity[i - 1] > 0.0)
        .map(|i| equity[i] / equity[i - 1] - 1.0)
        .filter(|r| r.is_finite())
        .collect();
    let mean = if rets.is_empty() {
        0.0
    } else {
        rets.iter().sum::<f64>() / rets.len() as f64
    };
    let sd = if rets.len() > 1 {
        let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (rets.len() - 1) as f64;
        var.sqrt()
    } else {
        0.0
    };
    let downside = if !rets.is_empty() {
        (rets.iter().map(|r| r.min(0.0).powi(2)).sum::<f64>() / rets.len() as f64).sqrt()
    } else {
        0.0
    };
    let dd = drawdown_series(equity);
    let mdd = dd.iter().copied().fold(0.0f64, f64::min);

    let mut longest = 0i64;
    let mut peak = f64::NEG_INFINITY;
    let mut peak_t = times[0];
    let mut underwater = false;
    for (&t, &e) in times.iter().zip(equity.iter()) {
        if e >= peak {
            if underwater {
                longest = longest.max(t - peak_t);
                underwater = false;
            }
            peak = e;
            peak_t = t;
        } else {
            underwater = true;
            longest = longest.max(t - peak_t);
        }
    }

    let cagr = if years > 0.05 && start > 0.0 && end > 0.0 {
        Some((end / start).powf(1.0 / years) - 1.0)
    } else {
        None
    };

    // QuantStats risk / tail analytics
    let mut sorted_rets = rets.clone();
    sorted_rets.sort_by(|a, b| a.total_cmp(b));
    let p05 = percentile_sorted(&sorted_rets, 0.05);
    let p95 = percentile_sorted(&sorted_rets, 0.95);
    let var_95_pct = p05.and_then(|v| clean(Some(v * 100.0)));
    let cvar_95_pct = p05.and_then(|cut| {
        let tail: Vec<f64> = sorted_rets.iter().copied().filter(|&r| r <= cut).collect();
        if tail.is_empty() {
            clean(Some(cut * 100.0))
        } else {
            clean(Some(tail.iter().sum::<f64>() / tail.len() as f64 * 100.0))
        }
    });
    let tail_ratio = match (p95, p05) {
        (Some(hi), Some(lo)) if lo.abs() > 1e-12 => clean(Some((hi / lo).abs())),
        _ => None,
    };
    let ulcer_index = if !dd.is_empty() {
        let sq_mean = dd.iter().map(|&d| (d * 100.0).powi(2)).sum::<f64>() / dd.len() as f64;
        clean(Some(sq_mean.sqrt()))
    } else {
        None
    };
    let kelly_pct = {
        let wins: Vec<f64> = rets.iter().copied().filter(|&r| r > 0.0).collect();
        let losses: Vec<f64> = rets.iter().copied().filter(|&r| r < 0.0).collect();
        if !wins.is_empty() && !losses.is_empty() {
            let total = (wins.len() + losses.len()) as f64;
            let p = wins.len() as f64 / total;
            let avg_w = wins.iter().sum::<f64>() / wins.len() as f64;
            let avg_l = losses.iter().map(|r| r.abs()).sum::<f64>() / losses.len() as f64;
            if avg_l > 1e-12 && avg_w > 0.0 {
                let payoff = avg_w / avg_l;
                clean(Some(((p - (1.0 - p) / payoff) * 100.0).clamp(-100.0, 100.0)))
            } else {
                None
            }
        } else {
            None
        }
    };
    let omega = {
        let gains: f64 = rets.iter().copied().filter(|&r| r > 0.0).sum();
        let losses: f64 = rets.iter().copied().filter(|&r| r < 0.0).map(|r| -r).sum();
        if losses > 1e-12 {
            clean(Some(gains / losses))
        } else {
            None
        }
    };
    let (skew, kurtosis) = if rets.len() >= 4 && sd > 1e-12 {
        let m = rets.len() as f64;
        let m3 = rets.iter().map(|r| ((r - mean) / sd).powi(3)).sum::<f64>() / m;
        let m4 = rets.iter().map(|r| ((r - mean) / sd).powi(4)).sum::<f64>() / m - 3.0;
        (clean(Some(m3)), clean(Some(m4)))
    } else {
        (None, None)
    };

    json!({
        "start_equity": start,
        "final_equity": end,
        "total_return_pct": if start != 0.0 { clean(Some((end / start - 1.0) * 100.0)) } else { None },
        "cagr_pct": cagr.and_then(|c| clean(Some(c * 100.0))),
        "mdd_pct": mdd * 100.0,
        "max_dd_days": (longest as f64 / 86400.0).round() as i64,
        "volatility_pct": clean(Some(sd * ppy.sqrt() * 100.0)),
        "sharpe": if sd > 0.0 { clean(Some(mean / sd * ppy.sqrt())) } else { None },
        "sortino": if downside > 0.0 { clean(Some(mean / downside * ppy.sqrt())) } else { None },
        "calmar": cagr.and_then(|c| if mdd < 0.0 { clean(Some(c / mdd.abs())) } else { None }),
        "var_95_pct": var_95_pct,
        "cvar_95_pct": cvar_95_pct,
        "tail_ratio": tail_ratio,
        "ulcer_index": ulcer_index,
        "kelly_pct": kelly_pct,
        "omega": omega,
        "skew": skew,
        "kurtosis": kurtosis,
    })
}

pub fn benchmark_relative(times: &[i64], equity: &[f64], bench: &[f64]) -> Value {
    let n = times.len().min(equity.len()).min(bench.len());
    if n < 3 {
        return json!({
            "alpha_pct": null,
            "beta": null,
            "up_capture_pct": null,
            "down_capture_pct": null,
            "correlation": null,
            "info_ratio": null,
        });
    }
    let ppy = periods_per_year(&times[..n]);
    let mut rs = Vec::with_capacity(n - 1);
    let mut rb = Vec::with_capacity(n - 1);
    for i in 1..n {
        if equity[i - 1] > 0.0 && bench[i - 1] > 0.0 {
            let s = equity[i] / equity[i - 1] - 1.0;
            let b = bench[i] / bench[i - 1] - 1.0;
            if s.is_finite() && b.is_finite() {
                rs.push(s);
                rb.push(b);
            }
        }
    }
    let m = rs.len();
    if m < 2 {
        return json!({
            "alpha_pct": null,
            "beta": null,
            "up_capture_pct": null,
            "down_capture_pct": null,
            "correlation": null,
            "info_ratio": null,
        });
    }
    let mean_s = rs.iter().sum::<f64>() / m as f64;
    let mean_b = rb.iter().sum::<f64>() / m as f64;
    let cov = rs
        .iter()
        .zip(rb.iter())
        .map(|(&s, &b)| (s - mean_s) * (b - mean_b))
        .sum::<f64>()
        / (m - 1) as f64;
    let var_s = rs.iter().map(|&s| (s - mean_s).powi(2)).sum::<f64>() / (m - 1) as f64;
    let var_b = rb.iter().map(|&b| (b - mean_b).powi(2)).sum::<f64>() / (m - 1) as f64;

    let beta = if var_b > 1e-15 {
        clean(Some(cov / var_b))
    } else {
        None
    };
    let alpha_pct = beta.and_then(|b| clean(Some((mean_s - b * mean_b) * ppy * 100.0)));
    let correlation = if var_s > 1e-15 && var_b > 1e-15 {
        clean(Some((cov / (var_s.sqrt() * var_b.sqrt())).clamp(-1.0, 1.0)))
    } else {
        None
    };

    let mut up_s = 0.0;
    let mut up_b = 0.0;
    let mut down_s = 0.0;
    let mut down_b = 0.0;
    for (&s, &b) in rs.iter().zip(rb.iter()) {
        if b > 0.0 {
            up_s += s;
            up_b += b;
        } else if b < 0.0 {
            down_s += s;
            down_b += b;
        }
    }
    let up_capture_pct = if up_b > 1e-12 {
        clean(Some(up_s / up_b * 100.0))
    } else {
        None
    };
    let down_capture_pct = if down_b < -1e-12 {
        clean(Some(down_s / down_b * 100.0))
    } else {
        None
    };

    let diffs: Vec<f64> = rs.iter().zip(rb.iter()).map(|(&s, &b)| s - b).collect();
    let mean_d = diffs.iter().sum::<f64>() / m as f64;
    let sd_d = (diffs.iter().map(|&d| (d - mean_d).powi(2)).sum::<f64>() / (m - 1) as f64).sqrt();
    let info_ratio = if sd_d > 1e-12 {
        clean(Some(mean_d / sd_d * ppy.sqrt()))
    } else {
        None
    };

    json!({
        "alpha_pct": alpha_pct,
        "beta": beta,
        "up_capture_pct": up_capture_pct,
        "down_capture_pct": down_capture_pct,
        "correlation": correlation,
        "info_ratio": info_ratio,
    })
}

pub fn monthly_returns(times: &[i64], equity: &[f64]) -> Value {
    let n = times.len().min(equity.len());
    if n < 2 {
        return json!({
            "years": [],
            "best_month": null,
            "worst_month": null,
            "positive_months": 0,
            "total_months": 0,
        });
    }

    // Track last equity value for each (year, month)
    let mut ym_last: BTreeMap<(i32, u32), f64> = BTreeMap::new();
    for i in 0..n {
        if let Some(dt) = DateTime::from_timestamp(times[i], 0) {
            let d = dt.date_naive();
            ym_last.insert((d.year(), d.month()), equity[i]);
        }
    }

    let mut year_months: BTreeMap<i32, [Option<f64>; 12]> = BTreeMap::new();
    let mut year_end_eq: BTreeMap<i32, f64> = BTreeMap::new();
    let mut prev_eq = equity[0];
    let mut best: Option<(String, f64)> = None;
    let mut worst: Option<(String, f64)> = None;
    let mut pos_months = 0usize;
    let mut total_months = 0usize;

    for (&(y, m), &end_eq) in &ym_last {
        if prev_eq > 0.0 && end_eq.is_finite() {
            let pct = round2((end_eq / prev_eq - 1.0) * 100.0);
            let slot = year_months.entry(y).or_insert([None; 12]);
            if (1..=12).contains(&m) {
                slot[(m - 1) as usize] = Some(pct);
            }
            let ym = format!("{y:04}-{m:02}");
            if pct > 0.0 {
                pos_months += 1;
            }
            total_months += 1;
            if best.as_ref().is_none_or(|b| pct > b.1) {
                best = Some((ym.clone(), pct));
            }
            if worst.as_ref().is_none_or(|w| pct < w.1) {
                worst = Some((ym, pct));
            }
        }
        year_end_eq.insert(y, end_eq);
        prev_eq = end_eq;
    }

    let mut years_out = Vec::new();
    let mut prev_year_eq = equity[0];
    for (y, months) in year_months {
        let end_eq = year_end_eq.get(&y).copied().unwrap_or(prev_year_eq);
        let ytd_pct = if prev_year_eq > 0.0 && end_eq.is_finite() {
            Some(round2((end_eq / prev_year_eq - 1.0) * 100.0))
        } else {
            None
        };
        prev_year_eq = end_eq;
        years_out.push(json!({
            "year": y,
            "months": months,
            "ytd_pct": ytd_pct,
        }));
    }

    json!({
        "years": years_out,
        "best_month": best.map(|(ym, pct)| json!({ "ym": ym, "pct": pct })),
        "worst_month": worst.map(|(ym, pct)| json!({ "ym": ym, "pct": pct })),
        "positive_months": pos_months,
        "total_months": total_months,
    })
}

pub fn top_drawdowns(times: &[i64], equity: &[f64], limit: usize) -> Vec<Value> {
    let n = times.len().min(equity.len());
    if n < 2 || limit == 0 {
        return Vec::new();
    }

    struct Episode {
        start_idx: usize,
        valley_idx: usize,
        recovery_idx: Option<usize>,
        depth_pct: f64,
    }

    let mut episodes: Vec<Episode> = Vec::new();
    let mut peak_val = equity[0];
    let mut peak_idx = 0usize;
    let mut in_dd = false;
    let mut valley_val = equity[0];
    let mut valley_idx = 0usize;

    for i in 1..n {
        let e = equity[i];
        if e >= peak_val {
            if in_dd && peak_val > 0.0 {
                let depth_pct = (valley_val / peak_val - 1.0) * 100.0;
                if depth_pct < -1e-6 {
                    episodes.push(Episode {
                        start_idx: peak_idx,
                        valley_idx,
                        recovery_idx: Some(i),
                        depth_pct,
                    });
                }
                in_dd = false;
            }
            peak_val = e;
            peak_idx = i;
        } else if !in_dd {
            in_dd = true;
            valley_val = e;
            valley_idx = i;
        } else if e < valley_val {
            valley_val = e;
            valley_idx = i;
        }
    }

    if in_dd && peak_val > 0.0 {
        let depth_pct = (valley_val / peak_val - 1.0) * 100.0;
        if depth_pct < -1e-6 {
            episodes.push(Episode {
                start_idx: peak_idx,
                valley_idx,
                recovery_idx: None,
                depth_pct,
            });
        }
    }

    episodes.sort_by(|a, b| a.depth_pct.total_cmp(&b.depth_pct));
    episodes.truncate(limit);

    let last_t = times[n - 1];
    episodes
        .into_iter()
        .enumerate()
        .map(|(idx, ep)| {
            let st = times[ep.start_idx];
            let vt = times[ep.valley_idx];
            let rt = ep.recovery_idx.map(|i| times[i]);
            let days_to_valley = ((vt - st) as f64 / 86400.0).round().max(0.0) as i64;
            let days_total = ((rt.unwrap_or(last_t) - st) as f64 / 86400.0)
                .round()
                .max(0.0) as i64;
            json!({
                "rank": idx + 1,
                "start_time": st,
                "start_date": day_str(st),
                "valley_time": vt,
                "valley_date": day_str(vt),
                "recovery_time": rt,
                "recovery_date": rt.map(day_str),
                "recovered": rt.is_some(),
                "depth_pct": round2(ep.depth_pct),
                "days_to_valley": days_to_valley,
                "days_total": days_total,
            })
        })
        .collect()
}

fn rolling_stats_with_dd(
    times: &[i64],
    equity: &[f64],
    dd: &[f64],
    requested_window: Option<usize>,
) -> Value {
    let n = times.len().min(equity.len()).min(dd.len());
    if n < 6 {
        return json!({ "window": 0, "series": [] });
    }
    let window = requested_window.unwrap_or_else(|| {
        if n >= 80 {
            60
        } else if n >= 30 {
            20
        } else {
            5
        }
    });
    if window < 2 || n <= window {
        return json!({ "window": window, "series": [] });
    }

    let ppy = periods_per_year(&times[..n]);
    let mut rets = vec![0.0; n];
    for i in 1..n {
        if equity[i - 1] > 0.0 {
            let r = equity[i] / equity[i - 1] - 1.0;
            rets[i] = if r.is_finite() { r } else { 0.0 };
        }
    }

    let total_pts = n - window;
    let stride = (total_pts / 240).max(1);
    let mut series = Vec::with_capacity((total_pts / stride) + 2);
    for i in (window..n).step_by(stride) {
        let slice = &rets[i + 1 - window..=i];
        let mean = slice.iter().sum::<f64>() / window as f64;
        let var = slice.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (window - 1) as f64;
        let sd = var.sqrt();
        let vol_pct = clean(Some(sd * ppy.sqrt() * 100.0)).map(round2);
        let sharpe = if sd > 1e-12 {
            clean(Some((mean / sd * ppy.sqrt()).clamp(-10.0, 10.0))).map(round2)
        } else {
            None
        };
        series.push(json!({
            "time": times[i],
            "date": day_str(times[i]),
            "sharpe": sharpe,
            "volatility_pct": vol_pct,
            "drawdown_pct": round2(dd[i] * 100.0),
        }));
    }
    // Always include final point if stride skipped it
    if let Some(last) = series.last() {
        if last["time"].as_i64() != Some(times[n - 1]) {
            let i = n - 1;
            let slice = &rets[i + 1 - window..=i];
            let mean = slice.iter().sum::<f64>() / window as f64;
            let var = slice.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (window - 1) as f64;
            let sd = var.sqrt();
            series.push(json!({
                "time": times[i],
                "date": day_str(times[i]),
                "sharpe": if sd > 1e-12 { clean(Some((mean / sd * ppy.sqrt()).clamp(-10.0, 10.0))).map(round2) } else { None },
                "volatility_pct": clean(Some(sd * ppy.sqrt() * 100.0)).map(round2),
                "drawdown_pct": round2(dd[i] * 100.0),
            }));
        }
    }

    json!({
        "window": window,
        "series": series,
    })
}

pub fn rolling_stats(times: &[i64], equity: &[f64], requested_window: Option<usize>) -> Value {
    let n = times.len().min(equity.len());
    if n < 6 {
        return json!({ "window": 0, "series": [] });
    }
    let dd = drawdown_series(&equity[..n]);
    rolling_stats_with_dd(&times[..n], &equity[..n], &dd, requested_window)
}

fn underwater_series_with_dd(times: &[i64], dd: &[f64]) -> Vec<Value> {
    let n = times.len().min(dd.len());
    if n == 0 {
        return Vec::new();
    }
    let stride = (n / 300).max(1);
    let mut out = Vec::with_capacity((n / stride) + 2);
    for i in (0..n).step_by(stride) {
        out.push(json!({
            "time": times[i],
            "date": day_str(times[i]),
            "drawdown_pct": round4(dd[i] * 100.0),
        }));
    }
    if out.last().and_then(|v| v["time"].as_i64()) != Some(times[n - 1]) {
        out.push(json!({
            "time": times[n - 1],
            "date": day_str(times[n - 1]),
            "drawdown_pct": round4(dd[n - 1] * 100.0),
        }));
    }
    out
}

pub fn underwater_series(times: &[i64], equity: &[f64]) -> Vec<Value> {
    let n = times.len().min(equity.len());
    if n == 0 {
        return Vec::new();
    }
    let dd = drawdown_series(&equity[..n]);
    underwater_series_with_dd(&times[..n], &dd)
}

/// Internal fast path for callers that already computed `metrics` (and optionally `drawdown_series`)
/// on a strictly sorted series, avoiding redundant `performance` / `benchmark_relative` / `trade_stats` / `drawdown_series` passes.
pub(crate) fn build_tearsheet_with_metrics(
    times: &[i64],
    equity: &[f64],
    precomputed_dd: Option<&[f64]>,
    precomputed_metrics: Value,
) -> Value {
    let n = times.len().min(equity.len());
    let ts_slice = &times[..n];
    let eq_slice = &equity[..n];
    let owned_dd;
    let dd_slice: &[f64] = match precomputed_dd {
        Some(d) if d.len() >= n => &d[..n],
        _ => {
            owned_dd = drawdown_series(eq_slice);
            &owned_dd
        }
    };
    let mut root = Map::new();
    root.insert("metrics".to_string(), precomputed_metrics);
    root.insert("monthly_returns".to_string(), monthly_returns(ts_slice, eq_slice));
    root.insert(
        "top_drawdowns".to_string(),
        Value::Array(top_drawdowns(ts_slice, eq_slice, 5)),
    );
    root.insert(
        "rolling".to_string(),
        rolling_stats_with_dd(ts_slice, eq_slice, dd_slice, None),
    );
    root.insert(
        "underwater".to_string(),
        Value::Array(underwater_series_with_dd(ts_slice, dd_slice)),
    );
    Value::Object(root)
}

pub fn build_tearsheet(
    times: &[i64],
    equity: &[f64],
    bench: Option<&[f64]>,
    trades: Option<&[Value]>,
) -> Value {
    let n = times.len().min(equity.len());
    let needs_norm = n >= 2 && !times[..n].windows(2).all(|w| w[0] < w[1]);
    let (owned_t, owned_e, owned_b);
    let (ts_slice, eq_slice, bench_slice): (&[i64], &[f64], Option<&[f64]>) = if needs_norm {
        let mut rows: Vec<(i64, usize, f64, Option<f64>)> = (0..n)
            .map(|i| (times[i], i, equity[i], bench.and_then(|b| b.get(i).copied())))
            .collect();
        rows.sort_by_key(|r| (r.0, r.1));
        let mut dedup: Vec<(i64, f64, Option<f64>)> = Vec::with_capacity(rows.len());
        for (t, _idx, e, b) in rows {
            if let Some(last) = dedup.last_mut() {
                if last.0 == t {
                    last.1 = e;
                    last.2 = b;
                    continue;
                }
            }
            dedup.push((t, e, b));
        }
        owned_t = dedup.iter().map(|r| r.0).collect::<Vec<_>>();
        owned_e = dedup.iter().map(|r| r.1).collect::<Vec<_>>();
        owned_b = if bench.is_some() && dedup.iter().all(|r| r.2.is_some()) {
            Some(dedup.iter().filter_map(|r| r.2).collect::<Vec<_>>())
        } else {
            None
        };
        (&owned_t, &owned_e, owned_b.as_deref())
    } else {
        (
            &times[..n],
            &equity[..n],
            bench.map(|b| &b[..n.min(b.len())]),
        )
    };

    let mut m = performance(ts_slice, eq_slice);
    if let Some(obj) = m.as_object_mut() {
        if let Some(b) = bench_slice {
            if let Some(rel) = benchmark_relative(ts_slice, eq_slice, b).as_object() {
                for (k, v) in rel {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
        if let Some(ts) = trades {
            if let Some(tmap) = trade_stats(ts).as_object() {
                for (k, v) in tmap {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
    }
    build_tearsheet_with_metrics(ts_slice, eq_slice, None, m)
}

pub fn trade_stats(trades: &[Value]) -> Value {
    let closed: Vec<&Value> = trades
        .iter()
        .filter(|t| !t.get("open").and_then(|v| v.as_bool()).unwrap_or(true))
        .collect();
    let wins: Vec<&Value> = closed
        .iter()
        .copied()
        .filter(|t| t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) > 0.0)
        .collect();
    let losses: Vec<&Value> = closed
        .iter()
        .copied()
        .filter(|t| t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) <= 0.0)
        .collect();

    let gross_win: f64 = wins
        .iter()
        .map(|t| t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0))
        .sum();
    let gross_loss: f64 = -losses
        .iter()
        .map(|t| t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0))
        .sum::<f64>();

    let avg = |xs: Vec<f64>| -> Option<f64> {
        if xs.is_empty() {
            None
        } else {
            Some(xs.iter().sum::<f64>() / xs.len() as f64)
        }
    };
    let ret_of = |ts: &[&Value]| -> Vec<f64> {
        ts.iter()
            .filter_map(|t| t.get("return_pct").and_then(|v| v.as_f64()))
            .collect()
    };
    let closed_rets = ret_of(&closed);
    let best = closed_rets.iter().copied().reduce(f64::max);
    let worst = closed_rets.iter().copied().reduce(f64::min);
    let bars_list: Vec<f64> = closed
        .iter()
        .filter_map(|t| t.get("bars").and_then(|v| v.as_f64()))
        .collect();

    json!({
        "trades": closed.len(),
        "win_rate_pct": if closed.is_empty() { None } else { Some(wins.len() as f64 / closed.len() as f64 * 100.0) },
        "avg_return_pct": avg(closed_rets),
        "avg_win_pct": avg(ret_of(&wins)),
        "avg_loss_pct": avg(ret_of(&losses)),
        "best_pct": best,
        "worst_pct": worst,
        "profit_factor": if gross_loss > 0.0 { clean(Some(gross_win / gross_loss)) } else { None },
        "avg_bars": avg(bars_list),
    })
}
