//! Read-only stock diagnostics. Scores and supporting points are computed here
//! from quotes, daily candles and public research. No external model or key is used.

use chrono::Utc;
use dashmap::DashMap;
use once_cell::sync::Lazy;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::errors::{ApiError, ApiResult};
use crate::market::{self, models::{Interval, Market}, research};
use crate::quant::engine::Bars;
use crate::quant::indicators as ind;
use crate::state::AppState;

const COMMITTEE_CACHE_TTL_SECS: f64 = 900.0; // 15 minutes
const MAX_CACHE_ENTRIES: usize = 256;

static COMMITTEE_CACHE: Lazy<DashMap<String, (f64, Value)>> = Lazy::new(DashMap::new);

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn round2(x: f64) -> f64 {
    if !x.is_finite() { 0.0 } else { (x * 100.0).round() / 100.0 }
}

fn sanitize_untrusted_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(max_chars)
        .collect::<String>()
        .replace('<', "(")
        .replace('>', ")")
}

#[derive(Debug, Clone)]
pub struct StockFacts {
    pub simulated: bool,
    pub market: String,
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub change_1d_pct: f64,
    pub ret_20d_pct: Option<f64>,
    pub sma20: Option<f64>,
    pub sma200: Option<f64>,
    pub rsi14: Option<f64>,
    pub atr_pct: Option<f64>,
    pub vol_ratio: Option<f64>,
    pub near_52w_pct: Option<f64>,
    pub per: Option<f64>,
    pub roe: Option<f64>,
    pub div_yield: Option<f64>,
    pub eps_growth: Option<f64>,
    pub days_until_earnings: Option<i64>,
    pub next_earnings_date: Option<String>,
    pub macro_temp: String,
    pub macro_label: String,
    pub vix: Option<f64>,
    pub headlines: Vec<String>,
    pub order_context: Option<Value>,
}

async fn gather_stock_facts(
    state: &AppState,
    uid: &str,
    market: Market,
    symbol: &str,
    order_context: Option<Value>,
) -> ApiResult<StockFacts> {
    let sym = symbol.trim().to_uppercase();
    if !market.validate_symbol(&sym) {
        return Err(ApiError::bad_request(
            "invalid_symbol",
            format!("{sym}은(는) 올바른 {} 종목 코드가 아닙니다", market.as_str()),
        ));
    }

    let from_ts = Utc::now().timestamp() - 400 * 86_400;
    let (quote_res, hist_res, res_val) = tokio::join!(
        market::get_quote(state, uid, market, &sym),
        market::get_history(state, uid, market, &sym, Interval::D1, from_ts),
        research::get_stock_research(state, market, &sym),
    );

    let candles = hist_res.unwrap_or_default();
    let bars = Bars::from_candles(&candles);
    let n = bars.len();

    let (price, chg_1d, name) = match quote_res {
        Ok(q) => (
            q.price,
            q.change_pct,
            q.name.filter(|s| !s.is_empty()).unwrap_or_else(|| sym.clone()),
        ),
        Err(_) => {
            let last_c = if n > 0 { bars.close[n - 1] } else { 0.0 };
            let prev_c = if n > 1 { bars.close[n - 2] } else { last_c };
            let chg = if prev_c > 0.0 {
                (last_c / prev_c - 1.0) * 100.0
            } else {
                0.0
            };
            (last_c, chg, sym.clone())
        }
    };

    let ret = |d: usize| -> Option<f64> {
        if n > d && bars.close[n - 1 - d] > 0.0 {
            Some(round2((bars.close[n - 1] / bars.close[n - 1 - d] - 1.0) * 100.0))
        } else {
            None
        }
    };
    let sma20 = if n >= 20 { ind::sma(&bars.close, 20).last().copied().flatten().map(round2) } else { None };
    let sma200 = if n >= 200 { ind::sma(&bars.close, 200).last().copied().flatten().map(round2) } else { None };
    let rsi14 = if n >= 15 { ind::rsi(&bars.close, 14).last().copied().flatten().map(round2) } else { None };
    let atr_pct = if n >= 15 && price > 0.0 {
        ind::atr(&bars.high, &bars.low, &bars.close, 14)
            .last()
            .copied()
            .flatten()
            .map(|a| round2((a / price) * 100.0))
    } else {
        None
    };
    let vol_ratio = if n >= 21 {
        let v_last = bars.volume[n - 1];
        let v_avg = bars.volume[n - 21..n - 1].iter().sum::<f64>() / 20.0;
        if v_avg > 0.0 { Some(round2(v_last / v_avg)) } else { None }
    } else {
        None
    };
    let near_52w_pct = if n >= 20 && price > 0.0 {
        let hi = bars.high[n.saturating_sub(252)..n]
            .iter()
            .copied()
            .fold(0.0_f64, f64::max);
        if hi > 0.0 { Some(round2(price / hi * 100.0)) } else { None }
    } else {
        None
    };

    let earn = &res_val["earnings"];
    let mac = &res_val["macro"];
    let vix = mac["indicators"]
        .as_array()
        .and_then(|arr| arr.iter().find(|i| i["id"].as_str() == Some("vix")))
        .filter(|i| i["stale"] != true)
        .and_then(|i| i["value"].as_f64());
    let headlines: Vec<String> = res_val["news"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|n| n.get("title").and_then(|v| v.as_str()))
                .map(|t| sanitize_untrusted_text(t, 120))
                .filter(|t| !t.is_empty())
                .take(6)
                .collect()
        })
        .unwrap_or_default();

    Ok(StockFacts {
        simulated: res_val["source"] == "mock",
        market: market.as_str().to_string(),
        symbol: sym,
        name,
        price: round2(price),
        change_1d_pct: round2(chg_1d),
        ret_20d_pct: ret(20),
        sma20,
        sma200,
        rsi14,
        atr_pct,
        vol_ratio,
        near_52w_pct,
        per: earn.get("per").and_then(|v| v.as_f64()),
        roe: earn.get("roe").and_then(|v| v.as_f64()),
        div_yield: earn.get("dividend_yield_pct").and_then(|v| v.as_f64()),
        eps_growth: earn.get("eps_growth_pct").and_then(|v| v.as_f64()),
        days_until_earnings: earn.get("days_until_earnings").and_then(|v| v.as_i64()).filter(|d| *d >= 0 && earn["date_stale"] != true),
        next_earnings_date: earn.get("next_earnings_date").and_then(|v| v.as_str())
            .filter(|_| earn["date_stale"] != true && earn["days_until_earnings"].as_i64().is_some_and(|d| d >= 0))
            .map(str::to_owned),
        macro_temp: mac.get("temperature").and_then(|v| v.as_str()).unwrap_or("unknown").to_string(),
        macro_label: mac.get("temperature_label").and_then(|v| v.as_str()).unwrap_or("판단 보류").to_string(),
        vix,
        headlines,
        order_context,
    })
}

fn stance_of(score: i32) -> &'static str {
    if score >= 62 {
        "bullish"
    } else if score <= 40 {
        "bearish"
    } else {
        "neutral"
    }
}

fn build_quant_committee(f: &StockFacts) -> Value {
    // 1. Technical Analyst
    let mut tech_score = 50i32;
    let mut tech_pts: Vec<String> = Vec::new();
    if let Some(s20) = f.sma20 {
        if f.price >= s20 {
            tech_score += 10;
            tech_pts.push("단기 20일 평균선 위 상승 흐름".to_string());
        } else {
            tech_score -= 10;
            tech_pts.push("단기 20일 평균선 아래 약세 흐름".to_string());
        }
    }
    if let Some(s200) = f.sma200 {
        if f.price >= s200 {
            tech_score += 12;
            tech_pts.push("장기 200일선 상단 건강 추세".to_string());
        } else {
            tech_score -= 12;
            tech_pts.push("장기 200일선 하회(역배열 주의)".to_string());
        }
    }
    if let Some(rsi) = f.rsi14 {
        if rsi >= 72.0 {
            tech_score -= 10;
            tech_pts.push(format!("RSI(14) {rsi:.0} 단기 과열 구간"));
        } else if rsi <= 32.0 {
            tech_score += 8;
            tech_pts.push(format!("RSI(14) {rsi:.0} 과매도 반등 관심권"));
        } else {
            tech_pts.push(format!("RSI(14) {rsi:.0} 중립·건전 구간"));
        }
    }
    if let Some(vr) = f.vol_ratio {
        if vr >= 1.5 && f.change_1d_pct > 0.0 {
            tech_score += 8;
            tech_pts.push(format!("거래량 평소 {vr:.1}배 동반 상승"));
        } else if vr >= 1.5 && f.change_1d_pct < -1.0 {
            tech_score -= 8;
            tech_pts.push(format!("거래량 {vr:.1}배 동반 하락 압력"));
        }
    }
    tech_score = tech_score.clamp(10, 95);
    let tech_summary = if tech_pts.is_empty() {
        "과거 봉 데이터가 짧아 단기 추세를 보수적으로 판단했습니다.".to_string()
    } else {
        tech_pts.join(" · ")
    };

    // 2. Fundamental Analyst
    let mut fund_score = 50i32;
    let mut fund_pts: Vec<String> = Vec::new();
    if let Some(per) = f.per {
        if per > 0.0 && per <= 15.0 {
            fund_score += 12;
            fund_pts.push(format!("PER {per:.1}배 저평가 매력"));
        } else if per > 35.0 {
            fund_score -= 8;
            fund_pts.push(format!("PER {per:.1}배 밸류에이션 부담"));
        } else if per > 0.0 {
            fund_pts.push(format!("PER {per:.1}배 적정 수준"));
        }
    }
    if let Some(roe) = f.roe {
        if roe >= 15.0 {
            fund_score += 12;
            fund_pts.push(format!("ROE {roe:.1}% 우수 수익성"));
        } else if roe < 5.0 {
            fund_score -= 8;
            fund_pts.push(format!("ROE {roe:.1}% 수익성 둔화"));
        }
    }
    if let Some(eg) = f.eps_growth {
        if eg >= 15.0 {
            fund_score += 10;
            fund_pts.push(format!("이익 성장률 {eg:+.1}%"));
        } else if eg < -10.0 {
            fund_score -= 10;
            fund_pts.push(format!("이익 성장률 {eg:+.1}%"));
        }
    }
    if let Some(dy) = f.div_yield {
        if dy >= 2.5 {
            fund_score += 5;
            fund_pts.push(format!("배당수익률 {dy:.1}% 하방 지지"));
        }
    }
    fund_score = fund_score.clamp(10, 95);
    let fund_summary = if fund_pts.is_empty() {
        "ETF이거나 공개 재무제표 항목이 제한적이어서 중립(50점)으로 평가했습니다.".to_string()
    } else {
        fund_pts.join(" · ")
    };

    // 3. News & Macro Analyst
    let mut news_score = 52i32;
    let mut news_pts: Vec<String> = Vec::new();
    match f.macro_temp.as_str() {
        "calm" => {
            news_score += 10;
            news_pts.push(format!("거시 환경 '{}'(VIX {:.1}) 우호적", f.macro_label, f.vix.unwrap_or(15.0)));
        }
        "caution" => {
            news_score -= 10;
            news_pts.push(format!("거시 환경 '{}'(VIX {:.1}) 경계 필요", f.macro_label, f.vix.unwrap_or(26.0)));
        }
        "fear" => {
            news_score -= 22;
            news_pts.push(format!("거시 공포 구간(VIX {:.1}) — 시장 전체 급변동 주의", f.vix.unwrap_or(34.0)));
        }
        "neutral" => {
            news_pts.push(format!("거시 환경 '{}' 정상 범위", f.macro_label));
        }
        _ => news_pts.push("최근 VIX를 확인하지 못해 시장 변동성 판단을 보류합니다.".to_owned()),
    }
    if let Some(r20) = f.ret_20d_pct {
        if r20 >= 8.0 {
            news_score += 6;
            news_pts.push(format!("최근 1개월 {r20:+.1}% 시장 관심 유입"));
        } else if r20 <= -8.0 {
            news_score -= 6;
            news_pts.push(format!("최근 1개월 {r20:+.1}% 투자심리 위축"));
        }
    }
    if !f.headlines.is_empty() {
        news_pts.push(format!("최근 주요 헤드라인 {}건 확인", f.headlines.len()));
    }
    news_score = news_score.clamp(10, 95);

    // 4. Risk Manager (higher score = safer / lower risk)
    let mut risk_score = 65i32;
    let mut risk_pts: Vec<String> = Vec::new();
    if let Some(atr) = f.atr_pct {
        if atr >= 4.5 {
            risk_score -= 22;
            risk_pts.push(format!("일평균 변동폭 ATR {atr:.1}%로 매우 거침(소액 분할 필수)"));
        } else if atr >= 2.8 {
            risk_score -= 10;
            risk_pts.push(format!("ATR {atr:.1}% 보통 이상 변동성"));
        } else {
            risk_score += 8;
            risk_pts.push(format!("ATR {atr:.1}% 안정적 변동폭"));
        }
    }
    if let Some(d) = f.days_until_earnings {
        if (0..=5).contains(&d) {
            risk_score -= 20;
            risk_pts.push(format!("실적 발표 D-{d} 임박 — 갭 급등락 이벤트 위험 매우 큼"));
        } else if (6..=14).contains(&d) {
            risk_score -= 8;
            risk_pts.push(format!("실적 발표 D-{d} 예정 — 변동성 확대 주의"));
        }
    }
    if let Some(hi) = f.near_52w_pct {
        if hi >= 98.0 && f.rsi14.unwrap_or(50.0) >= 70.0 {
            risk_score -= 10;
            risk_pts.push("52주 신고가 과열권 추격 리스크".to_string());
        }
    }
    if f.macro_temp == "fear" {
        risk_score -= 15;
    }
    risk_score = risk_score.clamp(10, 95);
    if f.days_until_earnings.is_none() {
        risk_pts.push("다음 실적 발표일을 확인하지 못했습니다.".to_owned());
    }
    if risk_pts.is_empty() {
        risk_pts.push("현재 확인한 자료에서 추가 경고가 없습니다.".to_owned());
    }

    // Bull vs Bear Adversarial Debate
    let mut bull_args = Vec::new();
    let mut bear_args = Vec::new();

    if f.sma20.is_some_and(|s| f.price >= s) || f.sma200.is_some_and(|s| f.price >= s) {
        bull_args.push("이동평균선 상단 추세가 유지되고 있어 추세 추종 매수세에 올라탈 수 있습니다.".to_string());
    } else if f.rsi14.is_some_and(|r| r <= 35.0) {
        bull_args.push(format!("RSI(14) {:.0}의 단기 과매도 구간으로 기술적 반등 손익비가 유리합니다.", f.rsi14.unwrap()));
    } else {
        bull_args.push(format!("최근 등락({:+.1}%) 후 지지 구간 확인 시 분할 매집 기회로 접근할 수 있습니다.", f.change_1d_pct));
    }
    if f.roe.is_some_and(|r| r >= 12.0) || f.eps_growth.is_some_and(|g| g >= 10.0) || f.per.is_some_and(|p| p > 0.0 && p <= 18.0) {
        bull_args.push(format!("재무 펀더멘털({fund_summary})이 중장기 하방을 뒷받침합니다."));
    } else {
        bull_args.push("매출과 이익이 함께 개선되는지 다음 공시에서 확인할 필요가 있습니다.".to_owned());
    }
    if let Some(h) = f.headlines.first() {
        bull_args.push(format!("관련 기사 ‘{h}’의 내용과 공시 원문을 함께 확인해 보세요."));
    } else {
        bull_args.push("명확한 손절선(ATR 기반)과 분할 매수를 지키면 손익비를 통제할 수 있습니다.".to_string());
    }

    if let Some(d) = f.days_until_earnings.filter(|&d| (0..=10).contains(&d)) {
        bear_args.push(format!("실적 발표가 {d}일 앞으로 다가와 어닝 쇼크 시 손절가 아래로 갭 하락할 위험이 큽니다."));
    } else if f.sma200.is_some_and(|s| f.price < s) {
        bear_args.push("장기 200일 이동평균선 아래에 머물러 있어 반등이 나오더라도 매물대 저항에 부딪힐 수 있습니다.".to_string());
    } else {
        bear_args.push("단기 등락 변동이 반복될 경우 추격 매수 직후 되돌림 손실에 노출될 수 있습니다.".to_string());
    }
    if f.atr_pct.is_some_and(|a| a >= 3.0) {
        bear_args.push(format!("일중 변동폭(ATR {:.1}%)이 커서 일반 손절폭으로는 잦은 흔들기에 털릴 위험이 있습니다.", f.atr_pct.unwrap()));
    } else if f.per.is_some_and(|p| p > 30.0) {
        bear_args.push(format!("PER {:.1}배로 기대치가 이미 높게 반영되어 작은 악재에도 차익 매물이 쏟아질 수 있습니다.", f.per.unwrap()));
    } else {
        bear_args.push("확실한 거래량 동반 돌파 전에는 횡보·기회비용 위험이 존재합니다.".to_string());
    }
    if matches!(f.macro_temp.as_str(), "caution" | "fear") {
        bear_args.push(format!("시장 전체 공포 온도({})가 높아 개별 종목 호재와 무관하게 동반 하락할 수 있습니다.", f.macro_label));
    } else {
        bear_args.push("개별 종목 편중을 막기 위해 계좌 통합 노출 한도 안에서 보수적 비중으로만 진입해야 합니다.".to_string());
    }

    let weighted = (tech_score as f64 * 0.30
        + fund_score as f64 * 0.25
        + news_score as f64 * 0.20
        + risk_score as f64 * 0.25)
        .round() as i32;

    let (verdict, verdict_label, action_plan) = if weighted >= 66 && risk_score >= 45 {
        (
            "BUY",
            "매수 우세 (분할 진입 검토)",
            "추세·펀더멘털·리스크 균형이 양호합니다. 한 번에 몰빵하지 말고 2~3회 분할 진입과 손절선(또는 공통 보호막)을 함께 설정하세요.",
        )
    } else if weighted >= 54 {
        (
            "HOLD",
            "관망 · 보유 유지 (조건부 접근)",
            "긍정과 주의 신호가 공존합니다. 기존 보유자는 추세선을 지키며 보유하되, 신규 진입은 눌림목이나 거래량 돌파 확인 후 소액으로 접근하세요.",
        )
    } else if weighted >= 42 {
        (
            "CAUTION",
            "신중 접근 (비중 축소 권장)",
            "변동성·추세 약화 또는 이벤트 부담이 감지됩니다. 신규 매수를 미루거나 평소 대비 절반 이하 비중으로만 방어적으로 대응하세요.",
        )
    } else {
        (
            "AVOID",
            "매수 보류 · 위험 경보",
            "기술적 약세와 리스크 요인이 겹쳐 있습니다. 반자동 주문 승인을 보류하고 추세 회복과 시장 안정 이후 다시 점검하는 편이 안전합니다.",
        )
    };

    let order_note = f.order_context.as_ref().map(|oc| {
        let side = oc.get("side").and_then(|v| v.as_str()).unwrap_or("BUY");
        let qty = oc.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0);
        format!(
            "검토 대상 주문({} {}주) 기준으로 ",
            if side.eq_ignore_ascii_case("SELL") { "매도" } else { "매수" },
            qty as i64
        )
    }).unwrap_or_default();

    let summary_ko = format!(
        "{order_note}{}({})의 주가 흐름은 {tech_score}점, 재무는 {fund_score}점, 뉴스·시장 상황은 {news_score}점, 위험 관리는 {risk_score}점입니다.",
        f.name, f.symbol
    );

    let mut watch_points = vec![
        format!("기술 기준: 20일선({}) · RSI(14) {}", f.sma20.map(|v| format!("{v}")).unwrap_or_else(|| "-".into()), f.rsi14.map(|v| format!("{v:.0}")).unwrap_or_else(|| "-".into())),
        format!("리스크 기준: 일평균 변동폭 ATR {} · 거시 온도 {}", f.atr_pct.map(|v| format!("{v:.1}%")).unwrap_or_else(|| "-".into()), f.macro_label),
    ];
    if let Some(ref ed) = f.next_earnings_date {
        watch_points.push(format!("다음 실적 예정일 {ed}"));
    } else {
        watch_points.push("분할 매수·손절 보호막·계좌 통합 노출 한도를 함께 적용하세요.".to_string());
    }

    json!({
        "market": f.market,
        "symbol": f.symbol,
        "name": f.name,
        "price": f.price,
        "change_1d_pct": f.change_1d_pct,
        "engine": "quant_committee",
        "simulated": f.simulated,
        "engine_label": "무료 종목 진단",
        "score": weighted,
        "generated_at": Utc::now().to_rfc3339(),
        "cached": false,
        "verdict": verdict,
        "verdict_label": verdict_label,
        "confidence_pct": weighted.clamp(25, 92),
        "headline_ko": format!("{}({}) · {} ({}점)", f.name, f.symbol, verdict_label, weighted),
        "summary_ko": summary_ko,
        "action_plan_ko": action_plan,
        "analysts": [
            { "role": "technical", "title": "주가 흐름", "stance": stance_of(tech_score), "score": tech_score, "summary": tech_summary },
            { "role": "fundamental", "title": "재무와 기업 가치", "stance": stance_of(fund_score), "score": fund_score, "summary": fund_summary },
            { "role": "news_macro", "title": "뉴스와 시장 상황", "stance": stance_of(news_score), "score": news_score, "summary": news_pts.join(" · ") },
            { "role": "risk", "title": "위험 관리", "stance": stance_of(risk_score), "score": risk_score, "summary": risk_pts.join(" · ") },
        ],
        "debate": {
            "bull": { "title": "긍정적으로 볼 점", "points": bull_args },
            "bear": { "title": "주의할 점", "points": bear_args },
        },
        "watch_points": watch_points,
        "safety_notice": "공개 정보와 시세를 정해진 기준으로 계산한 참고 자료입니다. 이 진단은 주문을 보내지 않습니다. 직접 주문할 때는 내용 확인과 OTP 잠금 해제가 필요합니다.",
    })
}

fn cache_put(key: String, expires_at: f64, now: f64, val: Value) {
    if COMMITTEE_CACHE.len() >= MAX_CACHE_ENTRIES {
        COMMITTEE_CACHE.retain(|_, (exp, _)| *exp > now);
        if COMMITTEE_CACHE.len() >= MAX_CACHE_ENTRIES {
            let mut ks: Vec<(String, f64)> = COMMITTEE_CACHE
                .iter()
                .map(|r| (r.key().clone(), r.value().0))
                .collect();
            ks.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (k, _) in ks.into_iter().take((COMMITTEE_CACHE.len() / 2).max(1)) {
                COMMITTEE_CACHE.remove(&k);
            }
        }
    }
    COMMITTEE_CACHE.insert(key, (expires_at, val));
}

/// Cache each user, instrument and pending order separately.
pub async fn diagnose(
    state: &AppState,
    uid: &str,
    market: Market,
    symbol: &str,
    order_context: Option<Value>,
    force_refresh: bool,
) -> ApiResult<Value> {
    let order_sig = order_context
        .as_ref()
        .map(|v| v.to_string())
        .unwrap_or_default();
    let cache_key = format!(
        "{}:{}:{}:{}",
        uid,
        market.as_str(),
        symbol.trim().to_uppercase(),
        order_sig
    );

    let now = now_secs();
    if !force_refresh {
        if let Some(hit) = COMMITTEE_CACHE.get(&cache_key) {
            if hit.0 > now {
                let mut cached_val = hit.1.clone();
                if let Some(obj) = cached_val.as_object_mut() {
                    obj.insert("cached".to_string(), json!(true));
                }
                return Ok(cached_val);
            }
        }
    }

    let facts = gather_stock_facts(state, uid, market, symbol, order_context).await?;
    let report = build_quant_committee(&facts);

    cache_put(cache_key, now + COMMITTEE_CACHE_TTL_SECS, now, report.clone());
    Ok(report)
}
