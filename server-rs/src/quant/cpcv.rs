//! Combinatorial Purged Cross-Validation (CPCV) & Probability of Backtest Overfitting (PBO) (MT-40).
//!
//! Adapted from Bailey, Borwein, López de Prado & Zhu (2015) and `skfolio`:
//! 1. **Multi-Trial CPCV (`evaluate_multi_trial_cpcv`)**: Given `M` candidate parameter sets and their
//!    aligned return paths, splits time into `N` blocks, enumerates all `C(N, k)` combinations with
//!    purging & embargo around IS/OOS boundaries, and computes the exact Probability of Backtest
//!    Overfitting `PBO = P(OOS rank of IS winner < 0.5)` plus logit distribution.
//! 2. **Single-Series CPCV (`evaluate_single_equity_cpcv`)**: For a single backtest or portfolio equity
//!    curve, evaluates all `C(N, k)` purged combinatorial OOS folds to quantify regime-fragility and
//!    out-of-sample degradation risk, integrated into the 6-Gate Risk Manager audit.

use serde_json::{json, Value};

fn round_n(v: f64, digits: i32) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let f = 10f64.powi(digits);
    (v * f).round() / f
}

/// Annualized Sharpe ratio on a slice of per-bar returns (assuming ~252 bars/year).
fn sharpe_of(rets: &[f64]) -> f64 {
    let n = rets.len();
    if n < 5 {
        return 0.0;
    }
    let nf = n as f64;
    let mu = rets.iter().sum::<f64>() / nf;
    let var = rets.iter().map(|r| (r - mu).powi(2)).sum::<f64>() / (nf - 1.0);
    let sd = var.sqrt();
    if sd <= 1e-12 {
        return 0.0;
    }
    (mu / sd) * 252.0f64.sqrt()
}

/// Converts an equity curve `[e_0, e_1, ...]` into simple bar-by-bar returns.
pub fn equity_to_returns(equity: &[f64]) -> Vec<f64> {
    if equity.len() < 2 {
        return vec![];
    }
    (1..equity.len())
        .map(|i| {
            if equity[i - 1] > 0.0 && equity[i].is_finite() {
                equity[i] / equity[i - 1] - 1.0
            } else {
                0.0
            }
        })
        .collect()
}

/// Enumerates all `k`-combinations of `0..n` in lexicographic order.
fn combinations(n: usize, k: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    if k == 0 || k > n {
        return out;
    }
    let mut cur = Vec::with_capacity(k);
    fn rec(start: usize, n: usize, k: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        let need = k - cur.len();
        for i in start..=(n - need) {
            cur.push(i);
            rec(i + 1, n, k, cur, out);
            cur.pop();
        }
    }
    rec(0, n, k, &mut cur, &mut out);
    out
}

/// Builds `(is_indices, oos_indices)` for a given set of OOS block indices, applying
/// `purge` bars before each OOS block start and `embargo` bars after each OOS block end
/// so overlapping positions/autocorrelation cannot leak across split boundaries.
fn purged_split_indices(
    total_len: usize,
    n_groups: usize,
    oos_blocks: &[usize],
    purge: usize,
    embargo: usize,
) -> (Vec<usize>, Vec<usize>) {
    let mut is_oos_block = vec![false; n_groups];
    for &b in oos_blocks {
        if b < n_groups {
            is_oos_block[b] = true;
        }
    }
    let mut ranges = Vec::with_capacity(n_groups);
    for g in 0..n_groups {
        let s = g * total_len / n_groups;
        let e = (g + 1) * total_len / n_groups;
        ranges.push((s, e));
    }

    let mut mask = vec![0u8; total_len]; // 0 = IS, 1 = OOS, 2 = purged/embargoed
    for (g, &(s, e)) in ranges.iter().enumerate() {
        if is_oos_block[g] {
            for t in s..e {
                mask[t] = 1;
            }
            // Purge leading IS boundary immediately before OOS start
            if g > 0 && !is_oos_block[g - 1] {
                let p_start = s.saturating_sub(purge);
                for t in p_start..s {
                    if mask[t] == 0 {
                        mask[t] = 2;
                    }
                }
            }
            // Embargo trailing IS boundary immediately after OOS end
            if g + 1 < n_groups && !is_oos_block[g + 1] {
                let emb_end = (e + embargo).min(total_len);
                for t in e..emb_end {
                    if mask[t] == 0 {
                        mask[t] = 2;
                    }
                }
            }
        }
    }

    let mut is_idx = Vec::with_capacity(total_len);
    let mut oos_idx = Vec::with_capacity(total_len);
    for (t, &m) in mask.iter().enumerate() {
        if m == 0 {
            is_idx.push(t);
        } else if m == 1 {
            oos_idx.push(t);
        }
    }
    (is_idx, oos_idx)
}

fn gather(series: &[f64], idxs: &[usize]) -> Vec<f64> {
    idxs.iter().map(|&i| series[i]).collect()
}

/// Single-series Combinatorial Purged Cross-Validation (CPCV) stability & overfit-risk audit
/// for an equity curve (backtest or portfolio backtest).
pub fn evaluate_single_equity_cpcv(
    equity: &[f64],
    n_groups: usize,
    k_test: usize,
    purge: usize,
    embargo: usize,
) -> Value {
    let rets = equity_to_returns(equity);
    let total = rets.len();
    let eff_groups = if total >= 120 {
        n_groups.clamp(4, 8)
    } else if total >= 60 {
        4
    } else {
        return json!({
            "available": false,
            "mode": "single_series",
            "status": "warn",
            "pbo_pct": Value::Null,
            "label": "데이터 기간 부족",
            "summary_ko": "조합 교차검증(CPCV)을 수행하기엔 거래일 수가 부족합니다(최소 60거래일 이상 필요).",
        });
    };
    let eff_k = k_test.clamp(1, eff_groups - 1);
    let eff_purge = purge.min(total / (eff_groups * 4)).max(1);
    let eff_embargo = embargo.min(total / (eff_groups * 4)).max(1);

    let combos = combinations(eff_groups, eff_k);
    let mut is_sharpes = Vec::with_capacity(combos.len());
    let mut oos_sharpes = Vec::with_capacity(combos.len());
    let mut overfit_hits = 0usize;
    let mut oos_pos = 0usize;

    for oos_blocks in &combos {
        let (is_idx, oos_idx) =
            purged_split_indices(total, eff_groups, oos_blocks, eff_purge, eff_embargo);
        if is_idx.len() < 10 || oos_idx.len() < 10 {
            continue;
        }
        let s_is = sharpe_of(&gather(&rets, &is_idx));
        let s_oos = sharpe_of(&gather(&rets, &oos_idx));
        is_sharpes.push(s_is);
        oos_sharpes.push(s_oos);
        if s_oos > 0.0 {
            oos_pos += 1;
        }
        // Degradation / overfit event: OOS turns non-positive OR collapses below 25% of positive IS Sharpe
        let collapsed = s_oos <= 0.0 || (s_is > 0.2 && s_oos < s_is * 0.25);
        if collapsed {
            overfit_hits += 1;
        }
    }

    let splits = oos_sharpes.len();
    if splits == 0 {
        return json!({
            "available": false,
            "mode": "single_series",
            "status": "warn",
            "pbo_pct": Value::Null,
            "label": "유효 분할 없음",
            "summary_ko": "유효한 조합 분할을 생성하지 못했습니다.",
        });
    }

    let pbo_pct = (overfit_hits as f64 / splits as f64) * 100.0;
    let oos_pos_pct = (oos_pos as f64 / splits as f64) * 100.0;
    let mean_is = is_sharpes.iter().sum::<f64>() / splits as f64;
    let mean_oos = oos_sharpes.iter().sum::<f64>() / splits as f64;
    let mut sorted_oos = oos_sharpes.clone();
    sorted_oos.sort_by(|a, b| a.total_cmp(b));
    let median_oos = sorted_oos[splits / 2];
    let min_oos = sorted_oos[0];
    let max_oos = sorted_oos[splits - 1];
    let deg_ratio = if mean_is.abs() > 1e-6 {
        (mean_oos / mean_is).clamp(-3.0, 3.0)
    } else {
        0.0
    };

    let (status, label, summary_ko) = if pbo_pct <= 25.0 && oos_pos_pct >= 75.0 {
        (
            "pass",
            "견고함 · 과적합 위험 낮음",
            format!(
                "과거를 {eff_groups}개 구간으로 나누어 {splits}가지 조합으로 교차 검증(퍼지 {eff_purge}일·엠바고 {eff_embargo}일)한 결과, {oos_pos_pct:.0}% 구간에서 플러스 성과를 유지했고 과적합 위험(PBO 추정)은 {pbo_pct:.0}%로 낮았습니다."
            ),
        )
    } else if pbo_pct <= 50.0 && oos_pos_pct >= 50.0 {
        (
            "warn",
            "주의 · 특정 시기 편중 가능성",
            format!(
                "{splits}가지 조합 중 {oos_pos_pct:.0}% 구간이 플러스이나 과적합 위험(PBO 추정)이 {pbo_pct:.0}%입니다. 시장 국면에 따라 성과 편차(최저 샤프 {min_oos:.2} ~ 최고 {max_oos:.2})가 있으므로 보수적으로 운용하세요."
            ),
        )
    } else {
        (
            "fail",
            "위험 · 과적합·구간 붕괴 경보",
            format!(
                "{splits}가지 조합 검증 중 과적합·성과 붕괴 확률이 {pbo_pct:.0}%로 높습니다(OOS 플러스 비율 {oos_pos_pct:.0}%). 특정 상승기에만 우연히 잘 맞았을 가능성이 커 실거래 투입 전 재검증이 필요합니다."
            ),
        )
    };

    json!({
        "available": true,
        "mode": "single_series",
        "n_groups": eff_groups,
        "k_test": eff_k,
        "splits": splits,
        "purge_bars": eff_purge,
        "embargo_bars": eff_embargo,
        "pbo_pct": round_n(pbo_pct, 1),
        "oos_positive_pct": round_n(oos_pos_pct, 1),
        "mean_is_sharpe": round_n(mean_is, 2),
        "mean_oos_sharpe": round_n(mean_oos, 2),
        "median_oos_sharpe": round_n(median_oos, 2),
        "min_oos_sharpe": round_n(min_oos, 2),
        "max_oos_sharpe": round_n(max_oos, 2),
        "degradation_ratio": round_n(deg_ratio, 2),
        "status": status,
        "label": label,
        "summary_ko": summary_ko,
    })
}

/// Exact Multi-Trial Combinatorial Purged Cross-Validation (CPCV) & Probability of Backtest
/// Overfitting (PBO, Bailey-Borwein-López de Prado-Zhu 2015).
///
/// `trial_returns`: matrix `[M][T]` of aligned per-bar returns across `M >= 2` parameter trials.
pub fn evaluate_multi_trial_cpcv(
    trial_returns: &[Vec<f64>],
    n_groups: usize,
    k_test: usize,
    purge: usize,
    embargo: usize,
) -> Value {
    let m_trials = trial_returns.len();
    if m_trials < 2 {
        return json!({
            "available": false,
            "mode": "multi_trial",
            "status": "warn",
            "pbo_pct": Value::Null,
            "label": "비교 후보 부족",
            "summary_ko": "다중 후보 과적합 확률(PBO) 계산에는 최소 2개 이상의 파라미터 조합이 필요합니다.",
        });
    }
    let total = trial_returns.iter().map(|r| r.len()).min().unwrap_or(0);
    let eff_groups = if total >= 120 {
        n_groups.clamp(4, 8)
    } else if total >= 60 {
        4
    } else {
        return json!({
            "available": false,
            "mode": "multi_trial",
            "status": "warn",
            "pbo_pct": Value::Null,
            "label": "데이터 기간 부족",
            "summary_ko": "CPCV 다중 조합 검증에는 최소 60거래일 이상의 공통 기간이 필요합니다.",
        });
    };
    let eff_k = k_test.clamp(1, eff_groups - 1);
    let eff_purge = purge.min(total / (eff_groups * 4)).max(1);
    let eff_embargo = embargo.min(total / (eff_groups * 4)).max(1);

    let combos = combinations(eff_groups, eff_k);
    let mut overfit_count = 0usize;
    let mut oos_positive_count = 0usize;
    let mut logits: Vec<f64> = Vec::with_capacity(combos.len());
    let mut is_win_sharpes: Vec<f64> = Vec::with_capacity(combos.len());
    let mut oos_win_sharpes: Vec<f64> = Vec::with_capacity(combos.len());
    let mut split_points: Vec<Value> = Vec::with_capacity(combos.len());

    for (split_idx, oos_blocks) in combos.iter().enumerate() {
        let (is_idx, oos_idx) =
            purged_split_indices(total, eff_groups, oos_blocks, eff_purge, eff_embargo);
        if is_idx.len() < 10 || oos_idx.len() < 10 {
            continue;
        }

        let mut is_scores = Vec::with_capacity(m_trials);
        let mut oos_scores = Vec::with_capacity(m_trials);
        for tr in trial_returns {
            is_scores.push(sharpe_of(&gather(tr, &is_idx)));
            oos_scores.push(sharpe_of(&gather(tr, &oos_idx)));
        }

        // Best In-Sample candidate m*
        let (best_m, &best_is) = is_scores
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        let winner_oos = oos_scores[best_m];

        // Relative OOS rank of IS winner m* among all M candidates: omega in (0, 1)
        let strictly_less = oos_scores.iter().filter(|&&s| s < winner_oos - 1e-12).count();
        let tied = oos_scores
            .iter()
            .filter(|&&s| (s - winner_oos).abs() <= 1e-12)
            .count();
        // Mid-rank in 1..=M -> omega = mid_rank / (M + 1)
        let mid_rank = strictly_less as f64 + (tied as f64 + 1.0) / 2.0;
        let omega = (mid_rank / (m_trials as f64 + 1.0)).clamp(1e-4, 1.0 - 1e-4);
        let logit = (omega / (1.0 - omega)).ln();

        if omega < 0.5 {
            overfit_count += 1;
        }
        if winner_oos > 0.0 {
            oos_positive_count += 1;
        }
        logits.push(logit);
        is_win_sharpes.push(best_is);
        oos_win_sharpes.push(winner_oos);
        split_points.push(json!({
            "split": split_idx + 1,
            "best_trial": best_m,
            "is_sharpe": round_n(best_is, 3),
            "oos_sharpe": round_n(winner_oos, 3),
            "oos_rank_pct": round_n(omega * 100.0, 1),
            "logit": round_n(logit, 3),
            "overfit": omega < 0.5,
        }));
    }

    let splits = logits.len();
    if splits == 0 {
        return json!({
            "available": false,
            "mode": "multi_trial",
            "status": "warn",
            "pbo_pct": Value::Null,
            "label": "유효 분할 없음",
            "summary_ko": "유효한 CPCV 분할을 생성하지 못했습니다.",
        });
    }

    let pbo_pct = (overfit_count as f64 / splits as f64) * 100.0;
    let oos_pos_pct = (oos_positive_count as f64 / splits as f64) * 100.0;
    let mean_logit = logits.iter().sum::<f64>() / splits as f64;
    let mean_is = is_win_sharpes.iter().sum::<f64>() / splits as f64;
    let mean_oos = oos_win_sharpes.iter().sum::<f64>() / splits as f64;
    let deg_ratio = if mean_is.abs() > 1e-6 {
        (mean_oos / mean_is).clamp(-3.0, 3.0)
    } else {
        0.0
    };

    let (status, label, summary_ko) = if pbo_pct <= 25.0 {
        (
            "pass",
            "✅ 과적합 확률 낮음 (신뢰 우수)",
            format!(
                "후보 {m_trials}개를 {splits}가지 퍼지 교차 조합으로 검증한 결과, 과적합 확률(PBO)은 {pbo_pct:.1}%로 매우 낮습니다. 학습 1등 설정이 검증 구간에서도 상위권을 유지했습니다(평균 OOS 샤프 {mean_oos:.2})."
            ),
        )
    } else if pbo_pct <= 50.0 {
        (
            "warn",
            "⚠️ 보통 · 과적합 경계 구간",
            format!(
                "과적합 확률(PBO)이 {pbo_pct:.1}%입니다({splits}회 중 {overfit_count}회는 학습 1등이 검증에서 하위 50%로 하락). 파라미터 민감도를 낮추고 단순한 설정을 고르세요."
            ),
        )
    } else {
        (
            "fail",
            "❌ 과적합 경보 (속임수 수익 위험)",
            format!(
                "과적합 확률(PBO)이 {pbo_pct:.1}%로 절반을 넘겼습니다! 학습 구간에서 1등을 고르면 처음 보는 검증 구간에서는 오히려 평균 이하로 떨어질 가능성이 높습니다(평균 IS 샤프 {mean_is:.2} → OOS {mean_oos:.2})."
            ),
        )
    };

    json!({
        "available": true,
        "mode": "multi_trial",
        "trials": m_trials,
        "n_groups": eff_groups,
        "k_test": eff_k,
        "splits": splits,
        "purge_bars": eff_purge,
        "embargo_bars": eff_embargo,
        "pbo_pct": round_n(pbo_pct, 1),
        "mean_logit": round_n(mean_logit, 3),
        "oos_positive_pct": round_n(oos_pos_pct, 1),
        "mean_is_sharpe": round_n(mean_is, 2),
        "mean_oos_sharpe": round_n(mean_oos, 2),
        "degradation_ratio": round_n(deg_ratio, 2),
        "status": status,
        "label": label,
        "summary_ko": summary_ko,
        "splits_detail": split_points,
    })
}
