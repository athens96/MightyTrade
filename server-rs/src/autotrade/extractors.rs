//! Pluggable stock extraction logics for multi-symbol daytrade & scalping bots (MT-29).
//!
//! Two-stage architecture (mirroring pro desks):
//! 1. **Extractor**: narrows a broad market universe (KR KOSPI/KOSDAQ 150, US S&P100/Nasdaq50,
//!    user watchlist, Kiwoom HTS condition search, or custom basket) down to the top `N`
//!    high-opportunity daytrade candidates using cached public data (zero broker rate-limit cost).
//! 2. **Strategy Engine** (`multi_daytrade` or `scalp`): runs the user's chosen daytrade strategy
//!    (VWAP pullback, HOD breakout, Red-to-Green, ORB, closing bet, etc.) or execution-strength
//!    scalping rules on only those top `N` candidates.

use dashmap::DashMap;
use once_cell::sync::Lazy;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::errors::{ApiError, ApiResult};
use crate::integrations::kiwoom::{parse_kiwoom_abs, parse_kiwoom_signed, strip_kr_prefix};
use crate::market::{self, models::{Interval, Market}};
use crate::quant::engine::Bars;
use crate::quant::indicators as ind;
use crate::quant::{screener, screener_data as sdata};
use crate::state::AppState;

const EXTRACT_CACHE_TTL_SECS: f64 = 180.0;
const MAX_CACHE_ENTRIES: usize = 200;
const MOCK_SCAN_CAP: usize = 12;

static EXTRACT_CACHE: Lazy<DashMap<String, (f64, Vec<ExtractedStock>)>> = Lazy::new(DashMap::new);

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn round_n(v: f64, dec: i32) -> f64 {
    let f = 10_f64.powi(dec);
    (v * f).round() / f
}

#[derive(Debug, Clone, Copy)]
pub struct ExtractorMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub badge: &'static str,
    pub kind: &'static str, // "manual" | "watchlist" | "kiwoom" | "algorithmic"
    pub summary: &'static str,
    pub description: &'static str,
    pub uses_universe: bool,
    pub kr_only: bool,
    pub recommended_strategies: &'static [&'static str],
}

pub const EXTRACTORS: &[ExtractorMeta] = &[
    ExtractorMeta {
        id: "custom_list",
        name: "직접 지정 종목 리스트",
        badge: "📋 직접지정",
        kind: "manual",
        summary: "내가 직접 고른 여러 종목(최대 20개)만 집중 감시해 단타 신호가 뜬 종목에 진입합니다",
        description: "직접 입력한 주도주·테마주 리스트 안에서만 매매 전략을 동시에 돌려, 원하는 종목군만 안전하게 단타 운용합니다.",
        uses_universe: false,
        kr_only: false,
        recommended_strategies: &["vwap_pullback", "hod_breakout", "red_to_green", "orb_breakout", "closing_bet"],
    },
    ExtractorMeta {
        id: "my_watchlist",
        name: "내 관심종목 자동 연동",
        badge: "⭐ 관심종목",
        kind: "watchlist",
        summary: "시세/차트 화면에 저장해 둔 내 관심종목 목록을 자동으로 불러와 멀티 단타를 수행합니다",
        description: "시세/차트 탭에서 관심종목을 추가하거나 빼면 봇의 감시 후보 목록도 자동으로 함께 최신화됩니다.",
        uses_universe: false,
        kr_only: false,
        recommended_strategies: &["vwap_pullback", "hod_breakout", "vwap_reversion", "vol_breakout"],
    },
    ExtractorMeta {
        id: "kiwoom_condition",
        name: "영웅문 HTS 조건검색식 (키움 국내 전용)",
        badge: "🟣 조건검색",
        kind: "kiwoom",
        summary: "PC 영웅문4 HTS에 저장한 내 조건검색식에 실시간 포착되는 국내 종목을 바로 연결합니다",
        description: "키움 공식 REST API 조건검색(CNSRREQ)으로 실시간 포착된 종목 목록에 단타 전략을 자동 적용합니다.",
        uses_universe: false,
        kr_only: true,
        recommended_strategies: &["vwap_pullback", "hod_breakout", "red_to_green", "closing_bet"],
    },
    ExtractorMeta {
        id: "larry_low_noise",
        name: "저노이즈 변동성 돌파 최적주 (래리 윌리엄스 전용)",
        badge: "🎯 저노이즈돌파",
        kind: "algorithmic",
        summary: "최근 20일 윗·아랫꼬리(노이즈 비율)가 적고 방향성이 깔끔한 상승 추세 종목을 선별해 변동성 돌파 승률을 극대화합니다",
        description: "래리 윌리엄스 멀티 종목 포트폴리오의 핵심 지표인 20일 평균 노이즈 비율(1 - |종가-시가|/(고가-저가))이 낮고, 20일 이동평균선 위 상승 추세와 충분한 일중 변동폭(ATR 1.5% 이상)을 갖춘 종목을 우선 추출합니다.",
        uses_universe: true,
        kr_only: false,
        recommended_strategies: &["vol_breakout", "orb_breakout", "hod_breakout", "closing_bet"],
    },
    ExtractorMeta {
        id: "volume_surge",
        name: "거래량 폭발 · 대금 급증 주도주",
        badge: "🔥 거래량폭발",
        kind: "algorithmic",
        summary: "최근 20일 평균 대비 거래량이 크게 터지며 돈이 몰리는 활황 주도주를 자동 추출합니다",
        description: "단타는 유동성과 거래대금이 몰리는 종목에서 승률이 높습니다. 20일 평균 대비 거래량 급증 배율, 양호한 상승 탄력, 20일 이동평균선 위 흐름을 종합 채점해 상위 종목을 뽑습니다.",
        uses_universe: true,
        kr_only: false,
        recommended_strategies: &["vwap_pullback", "hod_breakout", "orb_breakout", "vol_breakout"],
    },
    ExtractorMeta {
        id: "volatility_expansion",
        name: "변동성 확대 · 에너지 돌파 종목",
        badge: "⚡ 변동성돌파",
        kind: "algorithmic",
        summary: "하루 움직임 폭(ATR%)이 넉넉하고 최근 변동성이 커지며 방향성이 터지는 종목을 뽑습니다",
        description: "움직임이 너무 좁은 종목은 수수료만 나갑니다. 14일 평균 변동폭(ATR%)이 충분하고 최근 7일 대비 당일 변동폭과 거래량이 동시에 확장되는 돌파형 단타 후보를 추출합니다.",
        uses_universe: true,
        kr_only: false,
        recommended_strategies: &["vol_breakout", "orb_breakout", "hod_breakout", "vwap_pullback"],
    },
    ExtractorMeta {
        id: "gap_movers",
        name: "시초가 갭 · 당일 탄력 급등주",
        badge: "🚀 시초갭탄력",
        kind: "algorithmic",
        summary: "장 시작 갭(상승·하락)과 당일 추세 탄력이 뚜렷한 종목을 골라 돌파·반등 단타에 공급합니다",
        description: "전일 종가 대비 의미 있는 시초가 갭이 발생하고 거래량이 실린 종목 중, 상한가 과열 추격을 피하면서 양봉 유지 또는 갭하락 반등 탄력이 강한 종목을 우선 추출합니다.",
        uses_universe: true,
        kr_only: false,
        recommended_strategies: &["gap_reversion", "red_to_green", "orb_breakout", "vwap_pullback"],
    },
    ExtractorMeta {
        id: "closing_leaders",
        name: "종가베팅 주도주 (강한 마감 · 신고가 근접)",
        badge: "🌙 종가베팅",
        kind: "algorithmic",
        summary: "20일 고점 부근에서 윗꼬리 없이 강하게 마감하는 오버나잇 종가베팅 최적 종목을 뽑습니다",
        description: "일봉 고가 마감 강도(IBS ≥ 0.65), 20일 신고가 근접도(92% 이상), 20일 이평선 상단, 거래량 증가를 종합해 다음 날 시초가 갭상승 가능성이 높은 주도주를 선별합니다.",
        uses_universe: true,
        kr_only: false,
        recommended_strategies: &["closing_bet", "hod_breakout", "vol_breakout"],
    },
    ExtractorMeta {
        id: "oversold_rebound",
        name: "단기 과매도 반등 후보 (RSI·세일 구간)",
        badge: "🧲 과매도반등",
        kind: "algorithmic",
        summary: "중기 추세는 살아 있는데 단기 급락으로 과매도(RSI 저점)에 들어온 반등 단타 후보를 뽑습니다",
        description: "60일선 부근의 우량 유동성 종목 중 단기 RSI(2) ≤ 30 또는 RSI(14) ≤ 40·저가권(IBS)에 도달해 장중 기술적 반등 확률이 높은 종목을 추출합니다.",
        uses_universe: true,
        kr_only: false,
        recommended_strategies: &["vwap_reversion", "gap_reversion", "red_to_green"],
    },
    ExtractorMeta {
        id: "smart_money_surge",
        name: "외국인·기관 쌍끌이 수급 주도주 (국내 전용)",
        badge: "🏦 쌍끌이수급",
        kind: "algorithmic",
        summary: "최근 5일·20일 외국인과 기관이 동시에 사 모으며 거래가 붙는 국내 주도주를 뽑습니다",
        description: "외국인·기관의 5거래일·20거래일 순매수(쌍끌이)와 외국인 보유 비중 증가에 당일 거래량·추세 조건을 더해 수급이 받쳐주는 국내 단타 후보를 선별합니다.",
        uses_universe: true,
        kr_only: true,
        recommended_strategies: &["vwap_pullback", "closing_bet", "hod_breakout", "vol_breakout"],
    },
];

pub const ALGORITHMIC_EXTRACTOR_IDS: &[&str] = &[
    "larry_low_noise",
    "volume_surge",
    "volatility_expansion",
    "gap_movers",
    "closing_leaders",
    "oversold_rebound",
    "smart_money_surge",
];

pub fn get_extractor(id: &str) -> Option<&'static ExtractorMeta> {
    EXTRACTORS.iter().find(|e| e.id == id)
}

pub fn default_universe(market: &str) -> &'static str {
    if market == "US" {
        "us_nasdaq_50"
    } else {
        "kr_all_150"
    }
}

pub fn metadata_json() -> Value {
    let items: Vec<Value> = EXTRACTORS
        .iter()
        .map(|e| {
            json!({
                "id": e.id,
                "name": e.name,
                "badge": e.badge,
                "kind": e.kind,
                "summary": e.summary,
                "description": e.description,
                "uses_universe": e.uses_universe,
                "kr_only": e.kr_only,
                "recommended_strategies": e.recommended_strategies,
            })
        })
        .collect();
    let sc = screener::presets_meta();
    json!({
        "extractors": items,
        "universes": sc["universes"],
    })
}

#[derive(Debug, Clone)]
pub struct ExtractRequest {
    pub market: Market,
    pub extractor: String,
    pub universe: Option<String>,
    pub custom_symbols: Vec<String>,
    pub condition_seq: Option<String>,
    pub limit: usize,
    pub force_refresh: bool,
}

#[derive(Debug, Clone)]
pub struct ExtractedStock {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub change_pct: f64,
    pub gap_pct: Option<f64>,
    pub vol_ratio: Option<f64>,
    pub atr_pct: Option<f64>,
    pub rsi2: Option<f64>,
    pub ibs: Option<f64>,
    pub noise_ratio: Option<f64>,
    pub strength_hint: Option<f64>,
    pub score: f64,
    pub qualified: bool,
    pub reason: String,
    pub tags: Vec<String>,
}

impl ExtractedStock {
    pub fn to_json(&self) -> Value {
        json!({
            "symbol": self.symbol,
            "name": self.name,
            "price": round_n(self.price, 2),
            "change_pct": round_n(self.change_pct, 2),
            "gap_pct": self.gap_pct.map(|x| round_n(x, 2)),
            "vol_ratio": self.vol_ratio.map(|x| round_n(x, 2)),
            "atr_pct": self.atr_pct.map(|x| round_n(x, 2)),
            "rsi2": self.rsi2.map(|x| round_n(x, 1)),
            "ibs": self.ibs.map(|x| round_n(x, 2)),
            "noise_ratio": self.noise_ratio.map(|x| round_n(x, 3)),
            "strength_hint": self.strength_hint.map(|x| round_n(x, 1)),
            "score": round_n(self.score, 1),
            "qualified": self.qualified,
            "reason": self.reason,
            "tags": self.tags,
        })
    }
}

/// Computes the average Larry Williams noise ratio (`1 - |close - open| / (high - low)`)
/// over the last `window` bars (default 20). Lower noise means cleaner directional breakouts.
pub fn avg_noise_ratio(bars: &Bars, window: usize) -> Option<f64> {
    let n = bars.len();
    if n == 0 || window == 0 {
        return None;
    }
    let start = n.saturating_sub(window);
    let mut sum = 0.0;
    let mut cnt = 0usize;
    for j in start..n {
        let rng = bars.high[j] - bars.low[j];
        if rng > 1e-9 {
            let body = (bars.close[j] - bars.open[j]).abs();
            let noise = (1.0 - (body / rng)).clamp(0.0, 1.0);
            sum += noise;
            cnt += 1;
        }
    }
    if cnt == 0 {
        None
    } else {
        Some(sum / cnt as f64)
    }
}

fn mock_flow(symbol: &str) -> Value {
    let digest = Sha256::digest(format!("KR:{symbol}:dtflow").as_bytes());
    let mut h = 0u64;
    for &b in &digest[..6] {
        h = (h << 8) | (b as u64);
    }
    let f5 = ((h % 900) as i64 - 280) * 1000;
    let i5 = (((h >> 12) % 900) as i64 - 280) * 1000;
    let f20 = f5 * 3 + (((h >> 24) % 500) as i64 - 160) * 1000;
    let i20 = i5 * 3 + (((h >> 32) % 500) as i64 - 160) * 1000;
    let f_delta = round_n((((h >> 40) % 160) as f64 - 50.0) / 100.0, 2);
    json!({
        "flow_5d_for": f5,
        "flow_5d_inst": i5,
        "flow_20d_for": f20,
        "flow_20d_inst": i20,
        "foreign_delta_pct": f_delta,
    })
}

/// Pure bar-scoring engine for all 6 algorithmic daytrade extractors (unit-testable, zero I/O).
pub fn score_bars_for_extractor(
    extractor_id: &str,
    symbol: &str,
    name: &str,
    bars: &Bars,
    flow: Option<&Value>,
) -> Option<ExtractedStock> {
    let n = bars.len();
    if n < 22 {
        return None;
    }
    let i = n - 1;
    let last_c = bars.close[i];
    let last_o = bars.open[i];
    let last_h = bars.high[i];
    let last_l = bars.low[i];
    let last_v = bars.volume[i];
    let prev_c = bars.close[i - 1];
    if last_c <= 0.0 || prev_c <= 0.0 {
        return None;
    }

    let chg_pct = (last_c / prev_c - 1.0) * 100.0;
    let gap_pct = (last_o / prev_c - 1.0) * 100.0;

    let vol_win_start = i.saturating_sub(20);
    let prev_vols = &bars.volume[vol_win_start..i];
    let avg20_v = if !prev_vols.is_empty() {
        prev_vols.iter().sum::<f64>() / prev_vols.len() as f64
    } else {
        0.0
    };
    let vol_ratio = if avg20_v > 0.0 {
        last_v / avg20_v
    } else {
        1.0
    };

    let sma5 = ind::sma(&bars.close, 5)[i].unwrap_or(last_c);
    let sma20 = ind::sma(&bars.close, 20)[i].unwrap_or(last_c);
    let sma60 = ind::sma(&bars.close, 60.min(n))[i].unwrap_or(sma20);
    let atr14 = ind::atr(&bars.high, &bars.low, &bars.close, 14)[i].unwrap_or(0.0);
    let atr_pct = if last_c > 0.0 {
        (atr14 / last_c) * 100.0
    } else {
        0.0
    };
    let rsi2 = ind::rsi(&bars.close, 2)[i].unwrap_or(50.0);
    let rsi14 = ind::rsi(&bars.close, 14)[i].unwrap_or(50.0);
    let ibs = if last_h > last_l {
        ((last_c - last_l) / (last_h - last_l)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let noise20 = avg_noise_ratio(bars, 20).unwrap_or(0.55);

    let h20_start = n.saturating_sub(20);
    let high20 = bars.high[h20_start..n]
        .iter()
        .copied()
        .fold(0.0_f64, f64::max);
    let near_high20_pct = if high20 > 0.0 {
        (last_c / high20) * 100.0
    } else {
        0.0
    };

    let range_today = ((last_h - last_l) / prev_c) * 100.0;
    let r7_start = i.saturating_sub(7);
    let mut prev7_sum = 0.0;
    let mut prev7_cnt = 0usize;
    for j in r7_start..i {
        let base = if j > 0 { bars.close[j - 1] } else { bars.open[j] };
        if base > 0.0 {
            prev7_sum += ((bars.high[j] - bars.low[j]) / base) * 100.0;
            prev7_cnt += 1;
        }
    }
    let prev7_avg_range = if prev7_cnt > 0 {
        prev7_sum / prev7_cnt as f64
    } else {
        range_today.max(0.5)
    };
    let range_expansion = if prev7_avg_range > 0.05 {
        range_today / prev7_avg_range
    } else {
        1.0
    };

    let mut tags: Vec<String> = Vec::new();
    let (score, qualified, reason) = match extractor_id {
        "larry_low_noise" => {
            let trend_ok = last_c >= sma20 || last_c >= sma5;
            let ok = noise20 <= 0.56
                && trend_ok
                && atr_pct >= 1.4
                && vol_ratio >= 0.75
                && (-5.0..=24.0).contains(&chg_pct);
            let clean_score = (1.0 - noise20).clamp(0.0, 1.0) * 90.0;
            let trend_bonus = if last_c >= sma20 && last_c >= sma5 {
                22.0
            } else if trend_ok {
                12.0
            } else {
                0.0
            };
            let sc = clean_score
                + trend_bonus
                + atr_pct.clamp(0.0, 7.0) * 4.5
                + vol_ratio.min(4.0) * 6.0
                + if ok { 100.0 } else { 0.0 };
            tags.push(format!("노이즈 {noise20:.2}"));
            tags.push(format!("ATR {atr_pct:.1}%"));
            if last_c >= sma20 {
                tags.push("20일선↑".to_string());
            } else if last_c >= sma5 {
                tags.push("5일선↑".to_string());
            }
            tags.push(format!("거래량 {vol_ratio:.1}x"));
            let rsn = format!(
                "20일 평균 노이즈 {noise20:.2} (낮을수록 깔끔한 추세) · ATR {atr_pct:.1}% · 거래량 {vol_ratio:.1}배"
            );
            (sc, ok, rsn)
        }
        "volume_surge" => {
            let ok = vol_ratio >= 1.4 && (-3.0..=25.0).contains(&chg_pct);
            let sc = vol_ratio.min(8.0) * 18.0
                + chg_pct.clamp(-3.0, 18.0) * 2.4
                + if last_c >= sma20 { 12.0 } else { 0.0 }
                + atr_pct.min(8.0) * 1.8
                + if ok { 100.0 } else { 0.0 };
            tags.push(format!("거래량 {vol_ratio:.1}x"));
            tags.push(format!("등락 {chg_pct:+.1}%"));
            if last_c >= sma20 {
                tags.push("20일선↑".to_string());
            }
            if atr_pct >= 2.0 {
                tags.push(format!("ATR {atr_pct:.1}%"));
            }
            let rsn = format!(
                "20일 평균 대비 거래량 {vol_ratio:.1}배 · 등락 {chg_pct:+.1}% · ATR {atr_pct:.1}%"
            );
            (sc, ok, rsn)
        }
        "volatility_expansion" => {
            let ok = (atr_pct >= 1.8 || (atr_pct >= 1.2 && range_expansion >= 1.8))
                && range_expansion >= 1.1
                && vol_ratio >= 1.0
                && chg_pct > -8.0
                && chg_pct < 26.0;
            let sc = atr_pct.min(9.0) * 8.5
                + range_expansion.min(3.5) * 18.0
                + vol_ratio.min(5.0) * 8.0
                + if last_c >= sma20 { 8.0 } else { 0.0 }
                + if ok { 100.0 } else { 0.0 };
            tags.push(format!("ATR {atr_pct:.1}%"));
            tags.push(format!("변동폭 {range_expansion:.1}x"));
            tags.push(format!("거래량 {vol_ratio:.1}x"));
            let rsn = format!(
                "일평균 변동폭 ATR {atr_pct:.1}% · 최근 7일 대비 {range_expansion:.1}배 확장 · 거래량 {vol_ratio:.1}배"
            );
            (sc, ok, rsn)
        }
        "gap_movers" => {
            let ok = (gap_pct.abs() >= 0.8 || chg_pct.abs() >= 2.0)
                && (-14.0..=24.0).contains(&chg_pct)
                && vol_ratio >= 0.9;
            let bullish_body = last_c >= last_o;
            let sc = gap_pct.abs().min(10.0) * 7.5
                + chg_pct.abs().min(15.0) * 2.2
                + vol_ratio.min(6.0) * 10.0
                + if bullish_body { 14.0 } else { 0.0 }
                + if ok { 100.0 } else { 0.0 };
            tags.push(format!("시가갭 {gap_pct:+.1}%"));
            tags.push(format!("등락 {chg_pct:+.1}%"));
            tags.push(if gap_pct < -0.5 && bullish_body {
                "갭하락 반등".to_string()
            } else if bullish_body {
                "양봉 탄력".to_string()
            } else {
                "변동성 주의".to_string()
            });
            tags.push(format!("거래량 {vol_ratio:.1}x"));
            let rsn = format!(
                "시초가 갭 {gap_pct:+.1}% · 등락 {chg_pct:+.1}% · 거래량 {vol_ratio:.1}배"
            );
            (sc, ok, rsn)
        }
        "closing_leaders" => {
            let ok = ibs >= 0.65
                && (1.0..=22.0).contains(&chg_pct)
                && near_high20_pct >= 92.0
                && last_c >= sma20
                && vol_ratio >= 1.0;
            let sc = ibs * 32.0
                + (near_high20_pct - 85.0).max(0.0) * 2.2
                + chg_pct.clamp(0.0, 18.0) * 2.0
                + vol_ratio.min(5.0) * 9.0
                + if last_c >= sma20 { 10.0 } else { 0.0 }
                + if ok { 100.0 } else { 0.0 };
            tags.push(format!("고가마감 {:.0}%", ibs * 100.0));
            tags.push(format!("20일고점 {near_high20_pct:.1}%"));
            tags.push(format!("등락 {chg_pct:+.1}%"));
            tags.push(format!("거래량 {vol_ratio:.1}x"));
            let rsn = format!(
                "고가 마감 강도 {:.0}% · 20일 고점 대비 {near_high20_pct:.1}% · 거래량 {vol_ratio:.1}배",
                ibs * 100.0
            );
            (sc, ok, rsn)
        }
        "oversold_rebound" => {
            let trend_ok = last_c >= sma60 * 0.92;
            let ok = (rsi2 <= 30.0 || rsi14 <= 40.0 || ibs <= 0.30) && trend_ok && chg_pct > -15.0;
            let sc = (35.0 - rsi2).max(0.0) * 1.8
                + (45.0 - rsi14).max(0.0) * 1.2
                + (0.35 - ibs).max(0.0) * 45.0
                + if last_c >= sma60 { 16.0 } else { 0.0 }
                + atr_pct.min(7.0) * 2.0
                + if ok { 100.0 } else { 0.0 };
            tags.push(format!("RSI(2) {rsi2:.0}"));
            tags.push(format!("RSI(14) {rsi14:.0}"));
            tags.push(format!("IBS {:.0}%", ibs * 100.0));
            if last_c >= sma60 {
                tags.push("60일선↑".to_string());
            }
            let rsn = format!(
                "단기 과매도 RSI(2) {rsi2:.0} · RSI(14) {rsi14:.0} · 저가권 {:.0}%",
                ibs * 100.0
            );
            (sc, ok, rsn)
        }
        "smart_money_surge" => {
            let f5 = flow.and_then(|f| f.get("flow_5d_for")).and_then(|v| v.as_i64()).unwrap_or(0);
            let i5 = flow.and_then(|f| f.get("flow_5d_inst")).and_then(|v| v.as_i64()).unwrap_or(0);
            let f20 = flow.and_then(|f| f.get("flow_20d_for")).and_then(|v| v.as_i64()).unwrap_or(0);
            let i20 = flow.and_then(|f| f.get("flow_20d_inst")).and_then(|v| v.as_i64()).unwrap_or(0);
            let f_delta = flow
                .and_then(|f| f.get("foreign_delta_pct"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let dual_5 = f5 > 0 && i5 > 0;
            let dual_20 = f20 > 0 && i20 > 0;
            let ok = (dual_5 || (dual_20 && (f5 > 0 || i5 > 0))) && last_c >= sma20 * 0.97 && chg_pct > -5.0;
            let sc = if dual_5 { 45.0 } else if f5 > 0 || i5 > 0 { 20.0 } else { 0.0 }
                + if dual_20 { 25.0 } else if f20 > 0 || i20 > 0 { 10.0 } else { 0.0 }
                + (f_delta.max(0.0) * 15.0).min(15.0)
                + vol_ratio.min(4.0) * 6.0
                + chg_pct.clamp(-3.0, 12.0) * 1.5
                + if ok { 100.0 } else { 0.0 };
            if dual_5 {
                tags.push("외인+기관 5일 쌍끌이".to_string());
            } else if f5 > 0 {
                tags.push("외인 5일 순매수".to_string());
            } else if i5 > 0 {
                tags.push("기관 5일 순매수".to_string());
            } else {
                tags.push("수급 관찰".to_string());
            }
            if f_delta > 0.05 {
                tags.push(format!("외인지분 +{f_delta:.2}%p"));
            }
            tags.push(format!("거래량 {vol_ratio:.1}x"));
            let rsn = if dual_5 {
                format!("최근 5일 외국인·기관 동시 순매수 · 거래량 {vol_ratio:.1}배 · 등락 {chg_pct:+.1}%")
            } else {
                format!("수급 유입(5일 외인 {f5:+} / 기관 {i5:+}) · 거래량 {vol_ratio:.1}배")
            };
            (sc, ok, rsn)
        }
        _ => return None,
    };

    Some(ExtractedStock {
        symbol: symbol.to_string(),
        name: name.to_string(),
        price: last_c,
        change_pct: chg_pct,
        gap_pct: Some(gap_pct),
        vol_ratio: Some(vol_ratio),
        atr_pct: Some(atr_pct),
        rsi2: Some(rsi2),
        ibs: Some(ibs),
        noise_ratio: Some(noise20),
        strength_hint: None,
        score,
        qualified,
        reason,
        tags,
    })
}

async fn load_user_watchlist(state: &AppState, uid: &str, market: Market) -> Vec<(String, String)> {
    let m = market.as_str();
    let rec = state.store.get("watchlists", uid);
    let default_wl = json!([
        {"market": "KR", "symbol": "005930", "name": "삼성전자"},
        {"market": "KR", "symbol": "000660", "name": "SK하이닉스"},
        {"market": "US", "symbol": "AAPL", "name": "Apple"},
        {"market": "US", "symbol": "NVDA", "name": "NVIDIA"}
    ]);
    let items = rec
        .as_ref()
        .and_then(|r| r.get("items"))
        .unwrap_or(&default_wl)
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|it| it.get("market").and_then(|v| v.as_str()) == Some(m))
        .filter_map(|it| {
            let s = it.get("symbol")?.as_str()?.trim().to_uppercase();
            if s.is_empty() || !seen.insert(s.clone()) {
                return None;
            }
            let n = it
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|x| !x.is_empty())
                .unwrap_or(&s)
                .to_string();
            Some((s, n))
        })
        .collect()
}

/// Runs the chosen stock extractor and returns ranked candidates (cached 3m for algorithmic extractors).
pub async fn extract_candidates(
    state: &AppState,
    uid: &str,
    req: &ExtractRequest,
) -> ApiResult<Vec<ExtractedStock>> {
    let meta = get_extractor(&req.extractor).ok_or_else(|| {
        ApiError::bad_request(
            "unknown_extractor",
            "알 수 없는 종목 추출 로직입니다",
        )
    })?;
    let m = req.market.as_str();
    if meta.kr_only && m != "KR" {
        return Err(ApiError::bad_request(
            "kr_only_extractor",
            format!("'{}' 추출 로직은 국내(KR) 시장 전용입니다", meta.name),
        ));
    }
    let limit = req.limit.clamp(1, 20);

    // 1. Manual custom symbol list (instant, no external scrape)
    if req.extractor == "custom_list" {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for raw in &req.custom_symbols {
            let sym = raw.trim().to_uppercase();
            if sym.is_empty() || !seen.insert(sym.clone()) {
                continue;
            }
            if !req.market.validate_symbol(&sym) {
                continue;
            }
            let q = market::get_quote(state, uid, req.market, &sym).await.ok();
            let px = q.as_ref().map(|x| x.price).unwrap_or(0.0);
            let chg = q.as_ref().map(|x| x.change_pct).unwrap_or(0.0);
            out.push(ExtractedStock {
                symbol: sym.clone(),
                name: sym,
                price: px,
                change_pct: chg,
                gap_pct: None,
                vol_ratio: None,
                atr_pct: None,
                rsi2: None,
                ibs: None,
                noise_ratio: None,
                strength_hint: None,
                score: 100.0 - (out.len() as f64),
                qualified: true,
                reason: "직접 지정한 단타 감시 목록".to_string(),
                tags: vec!["직접지정".to_string()],
            });
            if out.len() >= limit {
                break;
            }
        }
        return Ok(out);
    }

    // 2. User watchlist (live sync from watchlists table)
    if req.extractor == "my_watchlist" {
        let wl = load_user_watchlist(state, uid, req.market).await;
        if wl.is_empty() {
            return Err(ApiError::bad_request(
                "empty_watchlist",
                format!("시세/차트에 저장된 {m} 관심종목이 없습니다. 먼저 관심종목을 추가하세요"),
            ));
        }
        let mut out = Vec::new();
        for (sym, name) in wl.into_iter().take(limit) {
            let q = market::get_quote(state, uid, req.market, &sym).await.ok();
            let px = q.as_ref().map(|x| x.price).unwrap_or(0.0);
            let chg = q.as_ref().map(|x| x.change_pct).unwrap_or(0.0);
            out.push(ExtractedStock {
                symbol: sym,
                name,
                price: px,
                change_pct: chg,
                gap_pct: None,
                vol_ratio: None,
                atr_pct: None,
                rsi2: None,
                ibs: None,
                noise_ratio: None,
                strength_hint: None,
                score: 100.0 - (out.len() as f64),
                qualified: true,
                reason: "내 관심종목 자동 연동".to_string(),
                tags: vec!["관심종목".to_string()],
            });
        }
        return Ok(out);
    }

    // 3. Kiwoom HTS condition search
    if req.extractor == "kiwoom_condition" {
        let seq = req.condition_seq.as_deref().unwrap_or("").trim();
        if seq.is_empty() {
            return Err(ApiError::bad_request(
                "condition_required",
                "연동할 영웅문 조건검색식을 선택하세요",
            ));
        }
        let kw = state.get_kiwoom_client(uid)?;
        let rows = kw.query_condition_matches(seq).await?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for r in rows {
            let raw_code = r
                .get("9001")
                .or_else(|| r.get("stk_cd"))
                .or_else(|| r.get("code"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let sym = strip_kr_prefix(raw_code);
            if sym.is_empty() || !seen.insert(sym.clone()) {
                continue;
            }
            let name = r
                .get("302")
                .or_else(|| r.get("stk_nm"))
                .or_else(|| r.get("name"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(&sym)
                .to_string();
            let px = parse_kiwoom_abs(r.get("10").or_else(|| r.get("cur_prc"))).unwrap_or(0.0);
            let chg = parse_kiwoom_signed(r.get("12").or_else(|| r.get("flu_rt"))).unwrap_or(0.0);
            let str_hint = parse_kiwoom_abs(r.get("228").or_else(|| r.get("strength"))).filter(|x| *x > 0.0);
            let mut tags = vec![format!("조건식 #{seq}")];
            if let Some(st) = str_hint {
                tags.push(format!("체결강도 {st:.0}%"));
            }
            out.push(ExtractedStock {
                symbol: sym,
                name,
                price: px,
                change_pct: chg,
                gap_pct: None,
                vol_ratio: None,
                atr_pct: None,
                rsi2: None,
                ibs: None,
                noise_ratio: None,
                strength_hint: str_hint,
                score: 100.0 + str_hint.unwrap_or(100.0) * 0.2 + chg.max(0.0),
                qualified: true,
                reason: format!("영웅문 조건식 #{seq} 실시간 포착"),
                tags,
            });
            if out.len() >= limit {
                break;
            }
        }
        return Ok(out);
    }

    // 4. Algorithmic extractors over a market universe (with 3-minute TTL cache)
    let uni = req
        .universe
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_universe(m));
    if !screener::is_valid_universe(m, uni) {
        return Err(ApiError::bad_request(
            "unknown_universe",
            "알 수 없는 후보 종목 묶음입니다",
        ));
    }

    let custom_key = if uni == "custom" {
        req.custom_symbols.join(",")
    } else {
        String::new()
    };
    let cache_key = format!(
        "{}:{}:{}:{}:{}:{}",
        if uni == "watchlist" { uid } else { "_" },
        m,
        req.extractor,
        uni,
        custom_key,
        limit
    );
    let now = now_secs();
    if !req.force_refresh {
        if let Some(hit) = EXTRACT_CACHE.get(&cache_key) {
            if hit.0 > now {
                return Ok(hit.1.clone());
            }
        }
    }

    let is_mock = market::provider_name(state, req.market) == "mock";
    let custom_opt = if req.custom_symbols.is_empty() {
        None
    } else {
        Some(req.custom_symbols.as_slice())
    };
    let (_, mut pool) = screener::resolve_candidates(state, req.market, uni, custom_opt, is_mock, uid).await?;
    if is_mock && pool.len() > MOCK_SCAN_CAP {
        pool.truncate(MOCK_SCAN_CAP);
    }
    let syms: Vec<String> = pool.iter().map(|(s, _)| s.clone()).collect();

    let bars_map: HashMap<String, Bars> = if is_mock {
        let mut mp = HashMap::new();
        for s in &syms {
            if let Ok((_, cs)) = market::get_candles(state, uid, req.market, s, Interval::D1, 90).await {
                if cs.len() >= 25 {
                    mp.insert(s.clone(), Bars::from_candles(&cs));
                }
            }
        }
        mp
    } else {
        sdata::fetch_public_bars_cached(Some(&state.ohlcv_cache), m, &syms, 120).await
    };

    let flows_map: HashMap<String, Value> = if req.extractor == "smart_money_surge" && m == "KR" {
        if is_mock {
            syms.iter().map(|s| (s.clone(), mock_flow(s))).collect()
        } else {
            sdata::fetch_kr_flows(&syms).await
        }
    } else {
        HashMap::new()
    };

    let mut scored: Vec<ExtractedStock> = Vec::new();
    for (sym, name) in pool {
        let Some(bars) = bars_map.get(&sym) else {
            continue;
        };
        let flow = flows_map.get(&sym);
        if let Some(item) = score_bars_for_extractor(&req.extractor, &sym, &name, bars, flow) {
            scored.push(item);
        }
    }

    scored.sort_by(|a, b| {
        b.qualified
            .cmp(&a.qualified)
            .then_with(|| b.score.total_cmp(&a.score))
    });
    scored.truncate(limit);

    if EXTRACT_CACHE.len() > MAX_CACHE_ENTRIES {
        EXTRACT_CACHE.clear();
    }
    if !scored.is_empty() {
        EXTRACT_CACHE.insert(cache_key, (now + EXTRACT_CACHE_TTL_SECS, scored.clone()));
    }
    Ok(scored)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_bars(
        closes: &[f64],
        opens: &[f64],
        highs: &[f64],
        lows: &[f64],
        vols: &[f64],
    ) -> Bars {
        let times: Vec<i64> = (0..closes.len()).map(|i| 1_700_000_000 + (i as i64) * 86400).collect();
        Bars {
            time: times,
            open: opens.to_vec(),
            high: highs.to_vec(),
            low: lows.to_vec(),
            close: closes.to_vec(),
            volume: vols.to_vec(),
        }
    }

    #[test]
    fn volume_surge_and_closing_leaders_extract_strong_breakout_stocks() {
        let n = 40;
        let mut closes = vec![100.0; n];
        let mut opens = vec![100.0; n];
        let mut highs = vec![101.0; n];
        let mut lows = vec![99.0; n];
        let mut vols = vec![100_000.0; n];
        // Gentle uptrend then strong closing breakout on last day
        for i in 0..n {
            closes[i] = 100.0 + (i as f64) * 0.4;
            opens[i] = closes[i] - 0.3;
            highs[i] = closes[i] + 0.8;
            lows[i] = closes[i] - 0.8;
        }
        let last = n - 1;
        opens[last] = closes[last - 1] * 1.015;
        lows[last] = opens[last] * 0.995;
        highs[last] = closes[last - 1] * 1.06;
        closes[last] = highs[last] * 0.998; // IBS ~ 0.96, +5.8% gain, near 20d high
        vols[last] = 350_000.0; // 3.5x surge

        let bars = synthetic_bars(&closes, &opens, &highs, &lows, &vols);

        let vs = score_bars_for_extractor("volume_surge", "005930", "삼성전자", &bars, None).unwrap();
        assert!(vs.qualified, "expected volume_surge qualified: {vs:?}");
        assert!(vs.vol_ratio.unwrap() >= 3.0);

        let cl = score_bars_for_extractor("closing_leaders", "005930", "삼성전자", &bars, None).unwrap();
        assert!(cl.qualified, "expected closing_leaders qualified: {cl:?}");
        assert!(cl.ibs.unwrap() >= 0.85);

        let gm = score_bars_for_extractor("gap_movers", "005930", "삼성전자", &bars, None).unwrap();
        assert!(gm.qualified, "expected gap_movers qualified: {gm:?}");
        assert!(gm.gap_pct.unwrap() >= 1.0);

        let ve = score_bars_for_extractor("volatility_expansion", "005930", "삼성전자", &bars, None).unwrap();
        assert!(ve.qualified, "expected volatility_expansion qualified: {ve:?}");

        let ln = score_bars_for_extractor("larry_low_noise", "005930", "삼성전자", &bars, None).unwrap();
        assert!(ln.noise_ratio.is_some());
    }

    #[test]
    fn larry_low_noise_prefers_clean_trending_bars_over_whipsaw_bars() {
        let n = 35;
        // Clean directional bars: open near low, close near high (noise ~ 0.15), ATR ~ 3%
        let mut clean_o = Vec::with_capacity(n);
        let mut clean_h = Vec::with_capacity(n);
        let mut clean_l = Vec::with_capacity(n);
        let mut clean_c = Vec::with_capacity(n);
        let vols = vec![150_000.0; n];
        let mut px = 100.0;
        for _ in 0..n {
            let o = px;
            let l = o * 0.997;
            let c = o * 1.024;
            let h = c * 1.003;
            clean_o.push(o);
            clean_l.push(l);
            clean_c.push(c);
            clean_h.push(h);
            px = c * 0.99;
        }
        let clean_bars = synthetic_bars(&clean_c, &clean_o, &clean_h, &clean_l, &vols);

        // Whipsaw doji bars: huge wicks, tiny body (noise ~ 0.90)
        let mut noisy_o = Vec::with_capacity(n);
        let mut noisy_h = Vec::with_capacity(n);
        let mut noisy_l = Vec::with_capacity(n);
        let mut noisy_c = Vec::with_capacity(n);
        let mut px2 = 100.0;
        for _ in 0..n {
            let o = px2;
            let h = o * 1.03;
            let l = o * 0.97;
            let c = o * 1.003;
            noisy_o.push(o);
            noisy_h.push(h);
            noisy_l.push(l);
            noisy_c.push(c);
            px2 = c;
        }
        let noisy_bars = synthetic_bars(&noisy_c, &noisy_o, &noisy_h, &noisy_l, &vols);

        let clean = score_bars_for_extractor("larry_low_noise", "005930", "삼성전자", &clean_bars, None).unwrap();
        let noisy = score_bars_for_extractor("larry_low_noise", "000660", "SK하이닉스", &noisy_bars, None).unwrap();
        assert!(clean.qualified, "clean bars should qualify: {clean:?}");
        assert!(!noisy.qualified, "noisy doji bars should not qualify: {noisy:?}");
        assert!(clean.noise_ratio.unwrap() < 0.35);
        assert!(noisy.noise_ratio.unwrap() > 0.80);
        assert!(clean.score > noisy.score);
    }

    #[test]
    fn oversold_rebound_and_smart_money_score_correctly() {
        let n = 70;
        let mut closes = Vec::with_capacity(n);
        let mut opens = Vec::with_capacity(n);
        let mut highs = Vec::with_capacity(n);
        let mut lows = Vec::with_capacity(n);
        let vols = vec![120_000.0; n];
        for i in 0..n {
            let base = 100.0 + (i as f64) * 0.5;
            closes.push(base);
            opens.push(base - 0.2);
            highs.push(base + 1.0);
            lows.push(base - 1.0);
        }
        // Sharp 2-day dip in an uptrend (still above 60-day MA)
        closes[n - 2] = closes[n - 3] * 0.96;
        opens[n - 2] = closes[n - 3];
        highs[n - 2] = opens[n - 2];
        lows[n - 2] = closes[n - 2] * 0.99;

        closes[n - 1] = closes[n - 2] * 0.965;
        opens[n - 1] = closes[n - 2];
        highs[n - 1] = opens[n - 1];
        lows[n - 1] = closes[n - 1] * 0.995;

        let bars = synthetic_bars(&closes, &opens, &highs, &lows, &vols);
        let os = score_bars_for_extractor("oversold_rebound", "NVDA", "NVIDIA", &bars, None).unwrap();
        assert!(os.qualified, "expected oversold_rebound qualified: {os:?}");
        assert!(os.rsi2.unwrap() <= 20.0);

        // Smart money dual buying on uptrend
        let up_bars = synthetic_bars(
            &closes[..n - 2],
            &opens[..n - 2],
            &highs[..n - 2],
            &lows[..n - 2],
            &vols[..n - 2],
        );
        let flow = json!({
            "flow_5d_for": 250000,
            "flow_5d_inst": 180000,
            "flow_20d_for": 800000,
            "flow_20d_inst": 520000,
            "foreign_delta_pct": 0.45
        });
        let sm = score_bars_for_extractor("smart_money_surge", "000660", "SK하이닉스", &up_bars, Some(&flow)).unwrap();
        assert!(sm.qualified, "expected smart_money_surge qualified: {sm:?}");
        assert!(sm.tags.iter().any(|t| t.contains("쌍끌이")));
    }
}
