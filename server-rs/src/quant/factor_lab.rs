//! Alpha & Extractor Factor Validation Lab (IC · RankIC · ICIR · Quintiles · Turnover) (MT-41).
//!
//! Performs strictly point-in-time cross-sectional validation of:
//! - Algorithmic daytrade extractors (`larry_low_noise`, `volume_surge`, `volatility_expansion`,
//!   `gap_movers`, `closing_leaders`, `oversold_rebound`)
//! - Price-volume quant screener / alpha factors (`momentum_quality`, `oversold_bounce`,
//!   `low_volatility`, `short_term_reversal`)
//!
//! For every evaluation date `t`, each symbol's factor score is computed strictly from bars `<= t`
//! (zero look-ahead), then correlated against realized forward returns over `H` trading days
//! (`close[t + H] / close[t] - 1`).

use chrono::DateTime;
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use crate::autotrade::extractors::score_bars_for_extractor;
use crate::errors::{ApiError, ApiResult};
use crate::market::{self, models::{Interval, Market}};
use crate::quant::engine::Bars;
use crate::quant::indicators as ind;
use crate::quant::screener;
use crate::quant::screener_data as sdata;
use crate::state::AppState;

pub struct FactorMeta {
    pub id: &'static str,
    pub group: &'static str, // "extractor" | "alpha"
    pub name: &'static str,
    pub badge: &'static str,
    pub summary: &'static str,
    pub description: &'static str,
    pub default_horizons: &'static [usize],
    pub warmup_bars: usize,
}

pub const FACTORS: &[FactorMeta] = &[
    FactorMeta {
        id: "larry_low_noise",
        group: "extractor",
        name: "저노이즈 변동성 돌파 추출기",
        badge: "🎯 단타추출",
        summary: "최근 20일 노이즈 비율이 낮고 방향성이 깔끔한 추세 종목의 선행 수익률을 검증합니다",
        description: "래리 윌리엄스 노이즈 비율(1 - |종가-시가|/(고가-저가))이 낮을수록, 20일선 위 추세·ATR·거래량이 좋을수록 높은 점수를 부여하는 단타 추출기입니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 25,
    },
    FactorMeta {
        id: "volume_surge",
        group: "extractor",
        name: "거래량 폭발 주도주 추출기",
        badge: "🔥 단타추출",
        summary: "20일 평균 대비 거래량이 급증하며 탄력이 붙은 종목이 실제로 이후 더 오르는지 검증합니다",
        description: "거래량 급증 배율, 당일 등락 탄력, 20일선 상단, ATR을 합산한 멀티 단타봇 기본 추출기입니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 25,
    },
    FactorMeta {
        id: "volatility_expansion",
        group: "extractor",
        name: "변동성 확대 · 에너지 돌파 추출기",
        badge: "⚡ 단타추출",
        summary: "최근 7일 대비 변동폭이 확장되고 ATR이 커지는 종목의 후속 움직임을 검증합니다",
        description: "14일 ATR%, 최근 7일 대비 당일 변동폭 확장 배율, 거래량 배율을 종합해 돌파 후보를 채점합니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 25,
    },
    FactorMeta {
        id: "gap_movers",
        group: "extractor",
        name: "시초가 갭 · 당일 탄력 추출기",
        badge: "🚀 단타추출",
        summary: "시초가 갭과 양봉 탄력이 뚜렷한 종목의 단기 후속 수익률을 검증합니다",
        description: "전일 종가 대비 시초가 갭 크기, 당일 양봉 여부, 거래량 배율을 종합한 단타 추출기입니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 25,
    },
    FactorMeta {
        id: "closing_leaders",
        group: "extractor",
        name: "종가베팅 주도주 추출기",
        badge: "🌙 단타추출",
        summary: "장 마감 고가권(IBS↑)과 20일 고점 근접 종목이 다음 날·1주일 뒤 실제로 강한지 검증합니다",
        description: "고가 마감 강도(IBS), 20일 고점 근접도, 20일선 상단, 거래량 배율을 종합한 종가베팅 추출기입니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 25,
    },
    FactorMeta {
        id: "oversold_rebound",
        group: "extractor",
        name: "단기 과매도 반등 추출기",
        badge: "🧲 단타추출",
        summary: "중기 추세(60일선)를 지키면서 단기 과매도(RSI·IBS 저점)에 빠진 종목의 반등 탄력을 검증합니다",
        description: "RSI(2), RSI(14), 저가권 IBS와 60일 이동평균선 필터를 결합한 단기 평균회귀 추출기입니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 65,
    },
    FactorMeta {
        id: "momentum_quality",
        group: "alpha",
        name: "부드러운 상승 추세 (위험조정 모멘텀)",
        badge: "📈 스크리너",
        summary: "최근 3·6·12개월 수익률을 60일 변동성으로 나눈 우량 모멘텀 팩터의 예측력을 검증합니다",
        description: "종목 발굴 [부드러운 상승 추세 TOP]의 핵심 점수로, 출렁임 대비 수익률이 높고 52주 신고가에 가까운 종목에 높은 점수를 줍니다.",
        default_horizons: &[5, 20, 60],
        warmup_bars: 130,
    },
    FactorMeta {
        id: "oversold_bounce",
        group: "alpha",
        name: "장기 상승추세 일시 과매도 (코너스 RSI2+IBS)",
        badge: "🛟 스크리너",
        summary: "200일선 위 장기 상승주 중 단기 과낙폭 종목의 5~20일 반등 알파를 검증합니다",
        description: "종목 발굴 [잠깐 너무 빠진 우량주]의 핵심 점수로, 200일선 상단 추세 필터와 RSI(2)·IBS 저점을 결합합니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 120,
    },
    FactorMeta {
        id: "low_volatility",
        group: "alpha",
        name: "저변동성 안정 알파 (Low-Vol)",
        badge: "🛡️ 퀀트알파",
        summary: "최근 60일 일간 주가 변동성이 낮아 덜 출렁이는 종목의 위험조정 선행 성과를 검증합니다",
        description: "실증 퀀트 대표 이상현상 중 하나인 저변동성 효과를 검증합니다. 최근 60거래일 연환산 변동성이 낮을수록 높은 점수를 부여합니다.",
        default_horizons: &[5, 20, 60],
        warmup_bars: 65,
    },
    FactorMeta {
        id: "short_term_reversal",
        group: "alpha",
        name: "단기 과낙폭 반전 (5일 리버설)",
        badge: "🔁 퀀트알파",
        summary: "최근 5거래일 수익률이 과도하게 밀린 종목이 다음 1~5거래일 반등하는 평균회귀 효과를 검증합니다",
        description: "최근 5일 수익률의 음수값(-ret_5d)을 점수로 삼아 단기 과매도 반전(Short-Term Reversal) 알파가 해당 종목군에서 통하는지 검증합니다.",
        default_horizons: &[1, 5, 20],
        warmup_bars: 25,
    },
];

pub fn get_factor(id: &str) -> Option<&'static FactorMeta> {
    FACTORS.iter().find(|f| f.id == id)
}

pub fn catalog_json() -> Value {
    let items: Vec<Value> = FACTORS
        .iter()
        .map(|f| {
            json!({
                "id": f.id,
                "group": f.group,
                "name": f.name,
                "badge": f.badge,
                "summary": f.summary,
                "description": f.description,
                "default_horizons": f.default_horizons,
                "warmup_bars": f.warmup_bars,
            })
        })
        .collect();
    let presets_meta = screener::presets_meta();
    json!({
        "factors": items,
        "universes": presets_meta["universes"],
        "default_horizons": [1, 5, 20],
        "pit_note": "재무제표(PER·ROE)와 실시간 외국인 수급은 과거 시점별(Point-in-Time) 스냅샷이 공개 데이터에 없으므로 미래 참조 왜곡을 막기 위해 순수 가격·거래량 기반 10종 팩터만 엄격하게 검증합니다.",
    })
}

fn round_n(v: f64, digits: i32) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let f = 10f64.powi(digits);
    (v * f).round() / f
}

fn day_key(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| ts.to_string())
}

/// Returns a bounded trailing window ending at `idx` (inclusive), guaranteeing ZERO access to `k > idx`.
fn trailing_window(bars: &Bars, idx: usize, max_len: usize) -> Bars {
    let end = (idx + 1).min(bars.len());
    let start = end.saturating_sub(max_len);
    Bars {
        time: bars.time[start..end].to_vec(),
        open: bars.open[start..end].to_vec(),
        high: bars.high[start..end].to_vec(),
        low: bars.low[start..end].to_vec(),
        close: bars.close[start..end].to_vec(),
        volume: bars.volume[start..end].to_vec(),
    }
}

/// Strictly causal point-in-time factor score at bar index `idx` using ONLY bars `<= idx`.
pub fn score_factor_at(factor_id: &str, symbol: &str, bars: &Bars, idx: usize) -> Option<f64> {
    if idx >= bars.len() || idx < 22 {
        return None;
    }
    let last_c = bars.close[idx];
    if !last_c.is_finite() || last_c <= 0.0 {
        return None;
    }

    match factor_id {
        "larry_low_noise"
        | "volume_surge"
        | "volatility_expansion"
        | "gap_movers"
        | "closing_leaders"
        | "oversold_rebound" => {
            let win = trailing_window(bars, idx, 70);
            score_bars_for_extractor(factor_id, symbol, symbol, &win, None).map(|e| e.score)
        }
        "momentum_quality" => {
            if idx < 63 {
                return None;
            }
            let ret = |d: usize| -> Option<f64> {
                if idx < d || bars.close[idx - d] <= 0.0 {
                    None
                } else {
                    Some((last_c / bars.close[idx - d] - 1.0) * 100.0)
                }
            };
            let parts: Vec<f64> = [ret(63), ret(126), ret(252)].into_iter().flatten().collect();
            if parts.is_empty() {
                return None;
            }
            let avg_ret = parts.iter().sum::<f64>() / parts.len() as f64;
            let vw = idx.min(60);
            let rets: Vec<f64> = ((idx + 1 - vw)..=idx)
                .filter(|&k| k > 0 && bars.close[k - 1] > 0.0)
                .map(|k| bars.close[k] / bars.close[k - 1] - 1.0)
                .collect();
            if rets.len() < 10 {
                return None;
            }
            let mu = rets.iter().sum::<f64>() / rets.len() as f64;
            let sd = (rets.iter().map(|r| (r - mu).powi(2)).sum::<f64>() / (rets.len() - 1) as f64).sqrt();
            let vol_ann = (sd * 252.0f64.sqrt() * 100.0).max(8.0);
            let hi_start = (idx + 1).saturating_sub(252);
            let hi_52w = bars.high[hi_start..=idx]
                .iter()
                .copied()
                .fold(0.0_f64, f64::max);
            let near_52w = if hi_52w > 0.0 { last_c / hi_52w } else { 0.0 };
            let ma_win = (idx + 1).min(200);
            let ma200 = bars.close[(idx + 1 - ma_win)..=idx].iter().sum::<f64>() / ma_win as f64;
            let trend_bonus = if last_c >= ma200 { 0.35 } else { -0.35 };
            Some((avg_ret / vol_ann) + near_52w * 1.5 + trend_bonus)
        }
        "oversold_bounce" => {
            if idx < 60 {
                return None;
            }
            let win = trailing_window(bars, idx, 210);
            let n = win.len();
            let rsi2 = ind::rsi(&win.close, 2).last().copied().flatten()?;
            let rng = win.high[n - 1] - win.low[n - 1];
            let ibs = if rng > 1e-9 {
                ((win.close[n - 1] - win.low[n - 1]) / rng).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let ma_win = n.min(200);
            let ma200 = win.close[(n - ma_win)..n].iter().sum::<f64>() / ma_win as f64;
            let above_200 = if win.close[n - 1] >= ma200 { 30.0 } else { -15.0 };
            Some((100.0 - rsi2) * 0.65 + (1.0 - ibs) * 35.0 + above_200)
        }
        "low_volatility" => {
            if idx < 60 {
                return None;
            }
            let rets: Vec<f64> = ((idx + 1 - 60)..=idx)
                .filter(|&k| k > 0 && bars.close[k - 1] > 0.0)
                .map(|k| bars.close[k] / bars.close[k - 1] - 1.0)
                .collect();
            if rets.len() < 20 {
                return None;
            }
            let mu = rets.iter().sum::<f64>() / rets.len() as f64;
            let sd = (rets.iter().map(|r| (r - mu).powi(2)).sum::<f64>() / (rets.len() - 1) as f64).sqrt();
            let vol_ann = sd * 252.0f64.sqrt() * 100.0;
            // Higher score = lower volatility
            Some(-vol_ann)
        }
        "short_term_reversal" => {
            if idx < 20 || bars.close[idx - 5] <= 0.0 {
                return None;
            }
            let ret_5d = (last_c / bars.close[idx - 5] - 1.0) * 100.0;
            Some(-ret_5d)
        }
        _ => None,
    }
}

pub fn pearson_corr(xs: &[f64], ys: &[f64]) -> Option<f64> {
    let n = xs.len().min(ys.len());
    if n < 3 {
        return None;
    }
    let nf = n as f64;
    let mx = xs[..n].iter().sum::<f64>() / nf;
    let my = ys[..n].iter().sum::<f64>() / nf;
    let mut cov = 0.0;
    let mut vx = 0.0;
    let mut vy = 0.0;
    for i in 0..n {
        let dx = xs[i] - mx;
        let dy = ys[i] - my;
        cov += dx * dy;
        vx += dx * dx;
        vy += dy * dy;
    }
    if vx <= 1e-12 || vy <= 1e-12 {
        return None;
    }
    Some((cov / (vx * vy).sqrt()).clamp(-1.0, 1.0))
}

/// Computes 1-based average ranks (handling ties cleanly).
pub fn average_ranks(vals: &[f64]) -> Vec<f64> {
    let n = vals.len();
    let mut indexed: Vec<(f64, usize)> = vals.iter().copied().enumerate().map(|(i, v)| (v, i)).collect();
    indexed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ranks = vec![0.0; n];
    let mut i = 0usize;
    while i < n {
        let mut j = i + 1;
        while j < n && (indexed[j].0 - indexed[i].0).abs() <= 1e-12 {
            j += 1;
        }
        let avg_rank = ((i + 1 + j) as f64) / 2.0;
        for k in i..j {
            ranks[indexed[k].1] = avg_rank;
        }
        i = j;
    }
    ranks
}

pub fn spearman_rank_corr(xs: &[f64], ys: &[f64]) -> Option<f64> {
    let n = xs.len().min(ys.len());
    if n < 3 {
        return None;
    }
    let rx = average_ranks(&xs[..n]);
    let ry = average_ranks(&ys[..n]);
    pearson_corr(&rx, &ry)
}

#[derive(Debug, Clone)]
struct DateSlice {
    date: String,
    scores: Vec<(String, f64, HashMap<usize, f64>)>, // (symbol, score, horizon -> fwd_ret_pct)
}

/// Pure, zero-I/O cross-sectional factor evaluation engine over an in-memory map of symbol bars.
pub fn evaluate_factor_panel(
    factor: &FactorMeta,
    bars_map: &HashMap<String, Bars>,
    name_map: &HashMap<String, String>,
    horizons: &[usize],
    rebalance_step: usize,
) -> Result<Value, String> {
    if bars_map.len() < 5 {
        return Err(format!(
            "팩터 횡단면 검증에는 최소 5개 이상의 종목이 필요합니다 (현재 {}개)",
            bars_map.len()
        ));
    }
    let mut hs: Vec<usize> = horizons
        .iter()
        .copied()
        .filter(|&h| (1..=60).contains(&h))
        .collect();
    hs.sort_unstable();
    hs.dedup();
    if hs.is_empty() {
        hs = factor.default_horizons.to_vec();
    }
    let max_h = *hs.iter().max().unwrap_or(&20);

    // Map each symbol's trading dates -> bar index
    let mut date_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut sym_date_idx: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut sorted_syms: Vec<String> = bars_map.keys().cloned().collect();
    sorted_syms.sort();

    for sym in &sorted_syms {
        let bars = &bars_map[sym];
        let mut dm = HashMap::with_capacity(bars.len());
        for (idx, &ts) in bars.time.iter().enumerate() {
            let dk = day_key(ts);
            dm.insert(dk.clone(), idx);
            *date_counts.entry(dk).or_insert(0) += 1;
        }
        sym_date_idx.insert(sym.clone(), dm);
    }

    let min_cross_section = 5usize.min(bars_map.len());
    let common_dates: Vec<String> = date_counts
        .into_iter()
        .filter(|(_, cnt)| *cnt >= min_cross_section)
        .map(|(d, _)| d)
        .collect();

    if common_dates.len() <= factor.warmup_bars + max_h + 4 {
        return Err("선택한 기간의 공통 거래일이 부족해 팩터 검증을 수행할 수 없습니다. 기간을 1년 이상으로 선택해 보세요.".to_string());
    }

    let eval_start = factor.warmup_bars;
    let eval_end = common_dates.len().saturating_sub(max_h);
    let span = eval_end.saturating_sub(eval_start);
    let eff_step = if rebalance_step > 0 {
        rebalance_step
    } else if span > 350 {
        5
    } else if span > 150 {
        3
    } else {
        1
    };

    let eval_dates: Vec<String> = (eval_start..eval_end)
        .step_by(eff_step.max(1))
        .map(|i| common_dates[i].clone())
        .collect();

    // Parallel point-in-time cross-sectional scoring across evaluation dates
    let slices: Vec<DateSlice> = eval_dates
        .par_iter()
        .filter_map(|date| {
            let mut rows: Vec<(String, f64, HashMap<usize, f64>)> = Vec::new();
            for sym in &sorted_syms {
                let Some(&idx) = sym_date_idx.get(sym).and_then(|m| m.get(date)) else {
                    continue;
                };
                let bars = &bars_map[sym];
                if idx < factor.warmup_bars || idx + max_h >= bars.len() {
                    continue;
                }
                let Some(score) = score_factor_at(factor.id, sym, bars, idx) else {
                    continue;
                };
                if !score.is_finite() {
                    continue;
                }
                let base_c = bars.close[idx];
                if base_c <= 0.0 {
                    continue;
                }
                let mut fwds = HashMap::with_capacity(hs.len());
                for &h in &hs {
                    let fut_c = bars.close[idx + h];
                    if fut_c > 0.0 && fut_c.is_finite() {
                        fwds.insert(h, (fut_c / base_c - 1.0) * 100.0);
                    }
                }
                if !fwds.is_empty() {
                    rows.push((sym.clone(), score, fwds));
                }
            }
            if rows.len() >= 5 {
                Some(DateSlice {
                    date: date.clone(),
                    scores: rows,
                })
            } else {
                None
            }
        })
        .collect();

    if slices.len() < 3 {
        return Err(
            "유효한 평가 시점이 3회 미만입니다. 기간을 늘리거나 종목 수가 더 많은 묶음을 선택하세요."
                .to_string(),
        );
    }

    // Compute latest date's top-5 / bottom-5 example snapshot (strictly point-in-time on last bar!)
    let latest_date = common_dates.last().cloned().unwrap_or_default();
    let mut latest_scored: Vec<(String, String, f64, f64)> = Vec::new();
    for sym in &sorted_syms {
        let bars = &bars_map[sym];
        if let Some(&idx) = sym_date_idx.get(sym).and_then(|m| m.get(&latest_date)) {
            if idx >= factor.warmup_bars {
                if let Some(sc) = score_factor_at(factor.id, sym, bars, idx) {
                    if sc.is_finite() {
                        latest_scored.push((
                            sym.clone(),
                            name_map.get(sym).cloned().unwrap_or_else(|| sym.clone()),
                            sc,
                            bars.close[idx],
                        ));
                    }
                }
            }
        }
    }
    latest_scored.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    let latest_top5: Vec<Value> = latest_scored
        .iter()
        .take(5)
        .map(|(s, n, sc, px)| json!({ "symbol": s, "name": n, "score": round_n(*sc, 2), "price": round_n(*px, 2) }))
        .collect();
    let latest_bottom5: Vec<Value> = latest_scored
        .iter()
        .rev()
        .take(5)
        .map(|(s, n, sc, px)| json!({ "symbol": s, "name": n, "score": round_n(*sc, 2), "price": round_n(*px, 2) }))
        .collect();

    // Compute per-horizon IC, RankIC, ICIR, Quintiles, Spread, Turnover
    let mut horizon_reports: Vec<Value> = Vec::new();
    let mut primary_summary: Option<(usize, f64, f64, f64, f64, f64)> = None;

    for &h in &hs {
        let mut ics: Vec<f64> = Vec::new();
        let mut rank_ics: Vec<f64> = Vec::new();
        let mut q_rets: [Vec<f64>; 5] = Default::default();
        let mut q_cum: [f64; 5] = [1.0; 5];
        let mut turnovers: Vec<f64> = Vec::new();
        let mut prev_q5: Option<HashSet<String>> = None;
        let mut ic_series: Vec<Value> = Vec::new();
        let mut cum_rank_ic = 0.0f64;

        // Compound quintile returns using non-overlapping or step-adjusted holding fraction
        let compound_scale = (eff_step as f64 / h as f64).min(1.0);

        for sl in &slices {
            let mut pairs: Vec<(&str, f64, f64)> = sl
                .scores
                .iter()
                .filter_map(|(sym, sc, fwds)| fwds.get(&h).map(|&r| (sym.as_str(), *sc, r)))
                .collect();
            if pairs.len() < 5 {
                continue;
            }
            let xs: Vec<f64> = pairs.iter().map(|p| p.1).collect();
            let ys: Vec<f64> = pairs.iter().map(|p| p.2).collect();
            let ic = pearson_corr(&xs, &ys);
            let ric = spearman_rank_corr(&xs, &ys);

            // Sort ascending by score for Q1 (lowest 20%) .. Q5 (highest 20%)
            pairs.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(b.0)));
            let m = pairs.len();
            let mut bucket_sum = [0.0f64; 5];
            let mut bucket_cnt = [0usize; 5];
            let mut curr_q5: HashSet<String> = HashSet::new();

            for (k, &(sym, _, ret)) in pairs.iter().enumerate() {
                let q = ((k * 5) / m).min(4);
                bucket_sum[q] += ret;
                bucket_cnt[q] += 1;
                if q == 4 {
                    curr_q5.insert(sym.to_string());
                }
            }

            let mut q_mean_day = [0.0f64; 5];
            for q in 0..5 {
                if bucket_cnt[q] > 0 {
                    let avg = bucket_sum[q] / bucket_cnt[q] as f64;
                    q_mean_day[q] = avg;
                    q_rets[q].push(avg);
                    let step_r = (avg / 100.0) * compound_scale;
                    q_cum[q] *= (1.0 + step_r).max(0.05);
                }
            }

            if let Some(ref pq) = prev_q5 {
                if !curr_q5.is_empty() {
                    let overlap = curr_q5.intersection(pq).count() as f64;
                    let turn = (1.0 - overlap / curr_q5.len() as f64) * 100.0;
                    turnovers.push(turn.clamp(0.0, 100.0));
                }
            }
            prev_q5 = Some(curr_q5);

            if let Some(v) = ic {
                ics.push(v);
            }
            if let Some(v) = ric {
                rank_ics.push(v);
                cum_rank_ic += v;
            }
            ic_series.push(json!({
                "date": sl.date,
                "ic": ic.map(|v| round_n(v, 4)),
                "rank_ic": ric.map(|v| round_n(v, 4)),
                "cum_rank_ic": round_n(cum_rank_ic, 4),
                "spread_pct": round_n(q_mean_day[4] - q_mean_day[0], 3),
                "n": m,
            }));
        }

        let mean = |xs: &[f64]| -> f64 {
            if xs.is_empty() { 0.0 } else { xs.iter().sum::<f64>() / xs.len() as f64 }
        };
        let std = |xs: &[f64], mu: f64| -> f64 {
            if xs.len() < 2 {
                0.0
            } else {
                (xs.iter().map(|v| (v - mu).powi(2)).sum::<f64>() / (xs.len() - 1) as f64).sqrt()
            }
        };

        let mean_ic = mean(&ics);
        let std_ic = std(&ics, mean_ic);
        let icir = if std_ic > 1e-9 { mean_ic / std_ic } else { 0.0 };
        let ic_pos_pct = if ics.is_empty() {
            0.0
        } else {
            ics.iter().filter(|&&v| v > 0.0).count() as f64 / ics.len() as f64 * 100.0
        };

        let mean_ric = mean(&rank_ics);
        let std_ric = std(&rank_ics, mean_ric);
        let ricir = if std_ric > 1e-9 { mean_ric / std_ric } else { 0.0 };
        let ric_tstat = if std_ric > 1e-9 && !rank_ics.is_empty() {
            mean_ric / (std_ric / (rank_ics.len() as f64).sqrt())
        } else {
            0.0
        };
        let ric_pos_pct = if rank_ics.is_empty() {
            0.0
        } else {
            rank_ics.iter().filter(|&&v| v > 0.0).count() as f64 / rank_ics.len() as f64 * 100.0
        };

        let q_labels = [
            "Q1 (하위 20%)",
            "Q2 (중하위 20%)",
            "Q3 (중간 20%)",
            "Q4 (중상위 20%)",
            "Q5 (상위 20%)",
        ];
        let mut quintiles_json = Vec::with_capacity(5);
        let mut q_avgs = [0.0f64; 5];
        for q in 0..5 {
            let avg = mean(&q_rets[q]);
            q_avgs[q] = avg;
            let win_rate = if q_rets[q].is_empty() {
                0.0
            } else {
                q_rets[q].iter().filter(|&&r| r > 0.0).count() as f64 / q_rets[q].len() as f64 * 100.0
            };
            quintiles_json.push(json!({
                "quintile": q + 1,
                "label": q_labels[q],
                "avg_return_pct": round_n(avg, 3),
                "cum_return_pct": round_n((q_cum[q] - 1.0) * 100.0, 2),
                "win_rate_pct": round_n(win_rate, 1),
                "samples": q_rets[q].len(),
            }));
        }

        let spread_pct = q_avgs[4] - q_avgs[0];
        let mono = spearman_rank_corr(&[1.0, 2.0, 3.0, 4.0, 5.0], &q_avgs).unwrap_or(0.0);
        let avg_turnover = mean(&turnovers);

        if primary_summary.is_none() || h == 5 {
            primary_summary = Some((h, mean_ric, ricir, spread_pct, mono, avg_turnover));
        }

        horizon_reports.push(json!({
            "horizon_days": h,
            "eval_dates": ic_series.len(),
            "mean_ic": round_n(mean_ic, 4),
            "std_ic": round_n(std_ic, 4),
            "icir": round_n(icir, 3),
            "ic_positive_pct": round_n(ic_pos_pct, 1),
            "mean_rank_ic": round_n(mean_ric, 4),
            "std_rank_ic": round_n(std_ric, 4),
            "rank_icir": round_n(ricir, 3),
            "rank_ic_tstat": round_n(ric_tstat, 2),
            "rank_ic_positive_pct": round_n(ric_pos_pct, 1),
            "long_short_spread_pct": round_n(spread_pct, 3),
            "monotonicity": round_n(mono, 3),
            "top_quintile_turnover_pct": round_n(avg_turnover, 1),
            "quintiles": quintiles_json,
            "ic_series": ic_series,
        }));
    }

    let (ph, p_ric, p_icir, p_spread, p_mono, p_turn) = primary_summary.unwrap_or((5, 0.0, 0.0, 0.0, 0.0, 0.0));
    let (grade, label, summary_ko) = if p_ric >= 0.035 && p_icir >= 0.25 && p_spread > 0.0 {
        (
            "STRONG",
            "✅ 유효한 알파 신호",
            format!(
                "{ph}거래일 기준 평균 RankIC {:+.4} (ICIR {:.2})로 점수가 높은 상위 20%(Q5) 종목이 하위 20%(Q1)보다 평균 {:+.2}%p 더 높은 수익을 냈습니다. (분위 단조성 {:.2} · 교체 회전율 {:.0}%)",
                p_ric, p_icir, p_spread, p_mono, p_turn
            ),
        )
    } else if p_ric >= 0.015 && p_spread > 0.0 {
        (
            "MODERATE",
            "🟡 보통 수준 (보조 필터 권장)",
            format!(
                "{ph}거래일 기준 RankIC {:+.4}, 상위-하위 격차 {:+.2}%p로 양(+)의 방향성은 확인되나 단독 사용보다 다른 전략·추세 필터와 함께 쓰면 더 안정적입니다. (회전율 {:.0}%)",
                p_ric, p_spread, p_turn
            ),
        )
    } else if p_ric <= -0.025 && p_spread < 0.0 {
        (
            "INVERSE",
            "🔄 역방향 신호 감지 (반대 해석 참고)",
            format!(
                "{ph}거래일 기준 RankIC {:+.4}, 상위-하위 격차 {:+.2}%p로 오히려 점수가 낮은 종목이 더 잘 올랐습니다. 이 종목군에서는 과열 추격보다 눌림목·반전 관점이 유리했습니다.",
                p_ric, p_spread
            ),
        )
    } else {
        (
            "WEAK",
            "⚠️ 예측력 약함 (단독 사용 주의)",
            format!(
                "{ph}거래일 기준 RankIC {:+.4}, 상위-하위 격차 {:+.2}%p로 이 기간·종목군에서는 점수와 실제 수익률의 뚜렷한 상관관계가 약했습니다. 다른 기간이나 종목 묶음으로 교차 확인하세요.",
                p_ric, p_spread
            ),
        )
    };

    Ok(json!({
        "factor": {
            "id": factor.id,
            "group": factor.group,
            "name": factor.name,
            "badge": factor.badge,
            "summary": factor.summary,
            "description": factor.description,
        },
        "rebalance_step_days": eff_step,
        "symbols_used": sorted_syms.len(),
        "date_range": {
            "start": slices.first().map(|s| s.date.clone()),
            "end": slices.last().map(|s| s.date.clone()),
        },
        "eval_dates": slices.len(),
        "primary_horizon_days": ph,
        "verdict": {
            "grade": grade,
            "label": label,
            "summary_ko": summary_ko,
        },
        "horizons": horizon_reports,
        "latest_snapshot": {
            "date": latest_date,
            "top5": latest_top5,
            "bottom5": latest_bottom5,
        },
    }))
}

pub async fn run_factor_validation(
    state: &AppState,
    user_id: &str,
    body: &Value,
) -> ApiResult<Value> {
    let t0 = Instant::now();
    let market = Market::parse(body.get("market").and_then(|v| v.as_str()).unwrap_or("KR"))?;
    let factor_id = body
        .get("factor")
        .or_else(|| body.get("factor_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("larry_low_noise");
    let factor = get_factor(factor_id).ok_or_else(|| {
        ApiError::bad_request("unknown_factor", "알 수 없는 검증 팩터/추출기입니다")
    })?;
    let default_uni = if market == Market::KR { "kr_all_150" } else { "us_sp100" };
    let universe = body
        .get("universe")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_uni);
    if !screener::is_valid_universe(market.as_str(), universe) {
        return Err(ApiError::bad_request("unknown_universe", "알 수 없는 종목 묶음입니다"));
    }
    let period = body
        .get("period")
        .and_then(|v| v.as_str())
        .unwrap_or("1y");
    if !matches!(period, "1y" | "3y" | "5y") {
        return Err(ApiError::bad_request(
            "invalid_period",
            "팩터 검증 기간은 1y, 3y, 5y 중 선택하세요",
        ));
    }

    let custom_symbols: Option<Vec<String>> = body.get("symbols").and_then(|v| {
        if let Some(arr) = v.as_array() {
            Some(
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_uppercase()))
                    .filter(|s| !s.is_empty())
                    .collect(),
            )
        } else {
            v.as_str().map(|s| {
                s.split([',', '\n', ';', ' '])
                    .map(|t| t.trim().to_uppercase())
                    .filter(|t| !t.is_empty())
                    .collect()
            })
        }
    });

    let horizons: Vec<usize> = body
        .get("horizons")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_u64().map(|n| n as usize))
                .filter(|&n| (1..=60).contains(&n))
                .collect()
        })
        .filter(|v: &Vec<usize>| !v.is_empty())
        .unwrap_or_else(|| factor.default_horizons.to_vec());

    let rebalance_step = body
        .get("rebalance_step")
        .and_then(|v| v.as_u64())
        .map(|v| (v as usize).min(20))
        .unwrap_or(0);

    let is_mock = market::provider_name(state, market) != "toss";
    let (uni_norm, mut candidates) = screener::resolve_candidates(
        state,
        market,
        universe,
        custom_symbols.as_deref(),
        is_mock,
        user_id,
    )
    .await?;

    // Cap to top 60 symbols for fast, responsive panel validation (<2s even cold cache)
    if candidates.len() > 60 {
        candidates.truncate(60);
    }
    if candidates.len() < 5 {
        return Err(ApiError::bad_request(
            "too_few_symbols",
            "팩터 검증은 최소 5개 이상의 종목이 필요합니다 (종목 묶음을 선택하거나 5종목 이상 입력하세요)",
        ));
    }

    let name_map: HashMap<String, String> = candidates.iter().cloned().collect();
    let syms: Vec<String> = candidates.iter().map(|c| c.0.clone()).collect();

    let mut bars_map: HashMap<String, Bars> = HashMap::new();
    let data_source: &str;
    if is_mock {
        let days_back = match period {
            "5y" => 365 * 5 + 120,
            "3y" => 365 * 3 + 120,
            _ => 365 + 180,
        };
        let from_ts = chrono::Utc::now().timestamp() - days_back * 86_400;
        for sym in &syms {
            if let Ok(cs) = market::get_history(state, user_id, market, sym, Interval::D1, from_ts).await {
                let b = Bars::from_candles(&cs);
                if b.len() >= factor.warmup_bars + 25 {
                    bars_map.insert(sym.clone(), b);
                }
            }
        }
        data_source = "연습용 가상 시세 (Mock)";
    } else {
        // Fetch slightly longer history so warmup bars are covered cleanly
        let fetch_period = match period {
            "1y" => "3y",
            "3y" => "5y",
            _ => "5y",
        };
        let raw_map = sdata::fetch_public_history_cached(
            Some(&state.ohlcv_cache),
            market.as_str(),
            &syms,
            fetch_period,
        )
        .await;
        let keep_bars = match period {
            "1y" => 252 + factor.warmup_bars + 30,
            "3y" => 756 + factor.warmup_bars + 30,
            _ => 1260 + factor.warmup_bars + 30,
        };
        for (sym, b) in raw_map {
            let trimmed = if b.len() > keep_bars {
                let st = b.len() - keep_bars;
                Bars {
                    time: b.time[st..].to_vec(),
                    open: b.open[st..].to_vec(),
                    high: b.high[st..].to_vec(),
                    low: b.low[st..].to_vec(),
                    close: b.close[st..].to_vec(),
                    volume: b.volume[st..].to_vec(),
                }
            } else {
                b
            };
            if trimmed.len() >= factor.warmup_bars + 25 {
                bars_map.insert(sym, trimmed);
            }
        }
        data_source = if market == Market::KR {
            "네이버 금융 공개 시세"
        } else {
            "Yahoo Finance 공개 시세"
        };
    }

    let factor_ref = factor;
    let hs_clone = horizons.clone();
    let mut report = tokio::task::spawn_blocking(move || {
        evaluate_factor_panel(factor_ref, &bars_map, &name_map, &hs_clone, rebalance_step)
    })
    .await
    .map_err(|e| ApiError::internal("worker_error", e.to_string()))?
    .map_err(|msg| ApiError::bad_request("factor_validation_failed", msg))?;

    let elapsed = round_n(t0.elapsed().as_secs_f64(), 2);
    if let Some(obj) = report.as_object_mut() {
        obj.insert("market".to_string(), json!(market.as_str()));
        obj.insert("universe".to_string(), json!(uni_norm));
        obj.insert("period".to_string(), json!(period));
        obj.insert("data_source".to_string(), json!(data_source));
        obj.insert("elapsed_sec".to_string(), json!(elapsed));
    }
    Ok(report)
}
