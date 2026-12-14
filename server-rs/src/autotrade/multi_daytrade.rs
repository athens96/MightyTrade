//! Multi-symbol daytrade bot engine (`kind: "multi_daytrade"`, `category: "daytrade"`, MT-29/MT-30).
//!
//! Runs any of the 8 daytrade strategies (5m/15m intraday OR 1d closing-bet / vol-breakout /
//! gap-reversion) simultaneously across a multi-stock list supplied by any of the 10 pluggable
//! stock extractors (`extractors.rs`). Manages slot-budgeted multi-positions, per-symbol risk
//! stops/trailing, same-day stop-out re-entry ban, daily trade cap, and mandatory EOD flatten.

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

use crate::account::toss_account::account_client;
use crate::autotrade::intraday::{self, positive, Session, Trigger};
use crate::autotrade::extractors::{self, ExtractRequest, ExtractedStock};
use crate::autotrade::{bots, executor, exposure, protections};
use crate::errors::{ApiError, ApiResult};
use crate::market::{self, extras::normalize, models::{Candle, Interval, Market, Quote}};
use crate::quant::engine::{Bars, Context, Costs, Position, RiskRules};
use crate::quant::market_timing;
use crate::quant::strategies::{get_spec, Strategy};
use crate::state::AppState;
use crate::trading::orders as trading;
use crate::users::repository::now_iso;

const EOD_FLATTEN_MINS: i64 = crate::autotrade::intraday::FLATTEN_MINUTES;
const CLOSING_BET_START_MINS: i64 = 25;
const CLOSING_BET_END_MINS: i64 = 2;
const LIVE_BUY_HEADROOM: f64 = 0.005;

pub fn empty_state(capital: f64) -> Value {
    json!({
        "positions": {},
        "cash": capital,
        "realized": 0.0,
        "pending": [],
        "trades": [],
        "equity": [],
        "last_run_date": Value::Null,
        "last_prices": {},
        "last_candidates": [],
        "last_extract_at": Value::Null,
        "stopped_today_date": Value::Null,
        "stopped_today": [],
        "today_trades_date": Value::Null,
        "today_trades_count": 0,
        "last_reconcile": Value::Null,
    })
}

fn client_order_id(bot_id: &str, today: &str, sym: &str, side: &str, seq_n: i64) -> String {
    crate::autotrade::sha256_hex32(&format!("{bot_id}:{today}:mdt:{sym}:{side}:{seq_n}"))
}

fn round_n(v: f64, dec: i32) -> f64 {
    let f = 10_f64.powi(dec);
    (v * f).round() / f
}

struct MultiCfg {
    strategy_id: String,
    use_noise_k: bool,
    extract_mode: String, // "daily" | "once" | "intraday"
    extractor: String,
    universe: String,
    custom_symbols: Vec<String>,
    condition_seq: String,
    scan_limit: usize,
    max_positions: usize,
    max_trades_per_day: usize,
    risk: RiskRules,
}

fn cfg_of(bot: &Value) -> MultiCfg {
    let m = bot["market"].as_str().unwrap_or("KR");
    let strategy_id = bot
        .get("strategy")
        .and_then(|v| v.as_str())
        .unwrap_or("vwap_pullback")
        .to_string();
    let default_mode = if strategy_id == "vol_breakout" {
        "daily"
    } else {
        "intraday"
    };
    MultiCfg {
        strategy_id,
        use_noise_k: bot
            .get("use_noise_k")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        extract_mode: bot
            .get("extract_mode")
            .and_then(|v| v.as_str())
            .filter(|s| matches!(*s, "daily" | "once" | "intraday"))
            .unwrap_or(default_mode)
            .to_string(),
        extractor: bot
            .get("extractor")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("volume_surge")
            .to_string(),
        universe: bot
            .get("universe")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| extractors::default_universe(m))
            .to_string(),
        custom_symbols: bot
            .get("custom_symbols")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_uppercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        condition_seq: bot
            .get("condition_seq")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        scan_limit: bot
            .get("scan_limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(6)
            .clamp(2, 15) as usize,
        max_positions: bot
            .get("max_positions")
            .and_then(|v| v.as_u64())
            .unwrap_or(2)
            .clamp(1, 5) as usize,
        max_trades_per_day: bot
            .get("max_trades_per_day")
            .and_then(|v| v.as_u64())
            .unwrap_or(8)
            .clamp(1, 30) as usize,
        risk: RiskRules::from_value(bot.get("risk")).unwrap_or_default(),
    }
}

#[derive(Debug, Clone)]
pub struct MultiCandidateEval {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub change_pct: f64,
    pub extract_score: f64,
    pub extract_reason: String,
    pub tags: Vec<String>,
    pub signal: String, // "buy" | "sell" | "watch" | "skip"
    pub signal_reason: String,
    pub held: bool,
    pub bar_time: Option<i64>,
    pub entry_atr: Option<f64>,
    pub today_open: Option<f64>,
    pub trigger_price: Option<f64>,
    price_trigger: Option<Trigger>,
    pub distance_pct: Option<f64>,
    pub applied_k: Option<f64>,
    pub noise_ratio: Option<f64>,
}

impl MultiCandidateEval {
    fn base(
        cand: &ExtractedStock,
        price: f64,
        change_pct: f64,
        signal: &str,
        signal_reason: impl Into<String>,
        held: bool,
    ) -> Self {
        Self {
            symbol: cand.symbol.clone(),
            name: cand.name.clone(),
            price,
            change_pct,
            extract_score: cand.score,
            extract_reason: cand.reason.clone(),
            tags: cand.tags.clone(),
            signal: signal.to_string(),
            signal_reason: signal_reason.into(),
            held,
            bar_time: None,
            entry_atr: None,
            today_open: None,
            trigger_price: None,
            price_trigger: None,
            distance_pct: None,
            applied_k: None,
            noise_ratio: cand.noise_ratio,
        }
    }

    fn wait(&mut self, reason: impl Into<String>) {
        self.signal = "watch".into();
        self.signal_reason = reason.into();
    }

    pub fn to_json(&self) -> Value {
        json!({
            "symbol": self.symbol,
            "name": self.name,
            "price": round_n(self.price, 2),
            "change_pct": round_n(self.change_pct, 2),
            "score": round_n(self.extract_score, 1),
            "extract_reason": self.extract_reason,
            "tags": self.tags,
            "signal": self.signal,
            "signal_reason": self.signal_reason,
            "qualified": self.signal == "buy",
            "reject_reason": if self.signal == "buy" { Value::Null } else { json!(self.signal_reason) },
            "held": self.held,
            "today_open": self.today_open.map(|x| round_n(x, 2)),
            "trigger_price": self.trigger_price.map(|x| round_n(x, 2)),
            "price_trigger": self.price_trigger,
            "distance_pct": self.distance_pct.map(|x| round_n(x, 2)),
            "applied_k": self.applied_k.map(|x| round_n(x, 2)),
            "noise_ratio": self.noise_ratio.map(|x| round_n(x, 3)),
        })
    }
}

/// Computes effective Larry Williams K and breakout target price for a candidate stock.
pub fn compute_vol_breakout_trigger(
    today_open: f64,
    prev_range: f64,
    base_k: f64,
    noise_ratio: Option<f64>,
    use_noise_k: bool,
) -> (f64, f64) {
    let eff_k = if use_noise_k {
        noise_ratio.unwrap_or(base_k).clamp(0.25, 0.85)
    } else {
        base_k.clamp(0.1, 1.5)
    };
    (eff_k, today_open + eff_k * prev_range.max(0.0))
}

#[derive(Debug, Clone)]
struct HeldPos {
    symbol: String,
    name: String,
    qty: f64,
    entry_price: f64,
    peak_price: f64,
    entry_date: String,
    entry_bar_time: Option<i64>,
    entry_atr: Option<f64>,
}

fn open_positions_vec(st: &Value) -> Vec<HeldPos> {
    let mut out = Vec::new();
    if let Some(mp) = st.get("positions").and_then(|v| v.as_object()) {
        for (sym, p) in mp {
            let q = p.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0);
            if q > 0.0 {
                let ep = p.get("entry_price").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let pk = p.get("peak_price").and_then(|v| v.as_f64()).unwrap_or(ep);
                let nm = p
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(sym)
                    .to_string();
                let ed = p
                    .get("entry_date")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let ebt = p.get("entry_bar_time").and_then(|v| v.as_i64());
                let eatr = p.get("entry_atr").and_then(|v| v.as_f64());
                out.push(HeldPos {
                    symbol: sym.clone(),
                    name: nm,
                    qty: q,
                    entry_price: ep,
                    peak_price: pk,
                    entry_date: ed,
                    entry_bar_time: ebt,
                    entry_atr: eatr,
                });
            }
        }
    }
    out
}

fn check_risk_exit(risk: &RiskRules, entry: f64, peak: f64, price: f64) -> Option<(String, bool)> {
    if entry <= 0.0 || price <= 0.0 {
        return None;
    }
    let ret_pct = (price / entry - 1.0) * 100.0;
    if risk.stop_loss_pct > 0.0 && ret_pct <= -risk.stop_loss_pct {
        return Some((
            format!(
                "공통 손절 ({ret_pct:.2}% ≤ -{}%)",
                protections::fmt_g(risk.stop_loss_pct)
            ),
            true,
        ));
    }
    if risk.take_profit_pct > 0.0 && ret_pct >= risk.take_profit_pct {
        return Some((
            format!(
                "공통 목표 익절 (+{ret_pct:.2}% ≥ +{}%)",
                protections::fmt_g(risk.take_profit_pct)
            ),
            false,
        ));
    }
    if risk.trailing_stop_pct > 0.0 && peak > entry {
        let drop = (1.0 - price / peak) * 100.0;
        if drop >= risk.trailing_stop_pct {
            return Some((
                format!(
                    "트레일링 익절 (고점 {peak:.2} 대비 -{drop:.2}%, 수익 {ret_pct:+.2}%)"
                ),
                ret_pct < 0.0,
            ));
        }
    }
    None
}

#[cfg(test)]
#[path = "multi_intraday_tests.rs"]
mod intraday_tests;

// Reuse a single quote for the risk check, strategy trigger and simulated fill.
struct Tick {
    session: Option<Session>,
    quote: Option<Quote>,
}
impl Tick {
    async fn read(
        state: &AppState,
        uid: &str,
        market: Market,
        symbol: &str,
        session: Option<Session>,
    ) -> Self {
        let quote = market::get_quote(state, uid, market, symbol)
            .await
            .ok()
            .filter(|q| {
                positive(q.price)
                    && session.is_none_or(|s| {
                        Session {
                            now: Utc::now().timestamp(),
                            ..s
                        }
                        .valid_quote(q)
                    })
            });
        Self { session, quote }
    }

    fn display(&self, fallback: f64, change: f64) -> (f64, f64, Option<f64>) {
        self.quote
            .as_ref()
            .map(|q| (q.price, q.change_pct, q.open))
            .unwrap_or((fallback, change, None))
    }
}

struct IntradayInput<'a> {
    cand: &'a ExtractedStock,
    held_pos: Option<&'a HeldPos>,
    live_px: f64,
    live_chg: f64,
    slot_cash: f64,
    session: Option<Session>,
}

fn evaluate_intraday(
    input: IntradayInput<'_>,
    candles: &[Candle],
    strat: &mut dyn Strategy,
) -> MultiCandidateEval {
    let IntradayInput {
        cand,
        held_pos,
        live_px,
        live_chg,
        slot_cash,
        session,
    } = input;
    let held = held_pos.is_some();
    let base = |signal: &str, reason: &str| {
        MultiCandidateEval::base(cand, live_px, live_chg, signal, reason, held)
    };
    if !positive(live_px) {
        return MultiCandidateEval::base(
            cand,
            0.,
            live_chg,
            "skip",
            "현재가를 확인할 수 없어 주문을 보류했습니다",
            held,
        );
    }
    let Some((latest, past)) = candles.split_last().filter(|(_, past)| !past.is_empty()) else {
        return base("skip", "완성된 봉이 부족합니다");
    };
    let Some(spec) = get_spec(strat.id()) else {
        return base("skip", "알 수 없는 전략");
    };
    let Ok(interval) = Interval::parse(spec.timeframe) else {
        return base("skip", "봉 주기 오류");
    };
    let bars = Bars::from_candles(past);
    let bar_time = bars.time.last().copied();
    if !held && !session.is_some_and(|s| s.valid_signal(&bars, latest, interval.seconds())) {
        return base("watch", "오늘 정규장에 완성된 최신 봉을 기다립니다");
    }
    let position = match held_pos {
        Some(hp) => {
            let entry_index = match hp.entry_bar_time {
                Some(t) if t >= bars.time[0] => bars.time.partition_point(|&x| x < t) as isize,
                _ => -1,
            };
            Position {
                qty: hp.qty,
                entry_price: hp.entry_price,
                entry_index,
                entry_atr: hp.entry_atr,
            }
        }
        None => Position::flat(),
    };
    strat.prepare(&bars);
    let orders = strat.on_bar(
        bars.len() - 1,
        &Context {
            position,
            cash: if held_pos.is_some() { 0.0 } else { slot_cash },
            equity: slot_cash,
        },
    );
    let side = if held { "sell" } else { "buy" };
    let mut ev = base(
        "watch",
        if held {
            "보유 유지 (청산 신호 없음)"
        } else {
            "매수 조건 대기 중"
        },
    );
    ev.entry_atr = strat.last_atr();
    ev.bar_time = bar_time;
    let open = session
        .and_then(|s| past.iter().find(|c| c.time == s.start))
        .map(|c| c.open);
    for order in orders.iter().filter(|o| o.side == side) {
        let Some(trigger) = Trigger::from_order(order, open) else {
            return base("skip", "주문 조건 가격을 확인할 수 없습니다");
        };
        ev.trigger_price = trigger.level();
        ev.distance_pct = ev.trigger_price.map(|p| (p / live_px - 1.) * 100.);
        ev.price_trigger = Some(trigger);
        if trigger.reached(live_px) {
            ev.signal = side.to_string();
            ev.signal_reason = order.reason.clone();
            return ev;
        }
        let direction = if matches!(trigger, Trigger::AtOrAbove(_)) {
            "이상"
        } else {
            "이하"
        };
        let action = if held { "매도" } else { "매수" };
        ev.signal_reason = format!(
            "{action} 대기 · 현재 {live_px:.2}, {:.2} {direction}일 때 {action}",
            trigger.level().unwrap_or_default()
        );
    }
    ev
}

/// Evaluates the configured daytrade strategy on a single candidate symbol.
async fn evaluate_symbol_strategy(
    state: &AppState,
    bot: &Value,
    cfg: &MultiCfg,
    today: &str,
    cand: &ExtractedStock,
    held_pos: Option<&HeldPos>,
    tick: &Tick,
) -> MultiCandidateEval {
    let uid = bot["user_id"].as_str().unwrap_or("");
    let m_str = bot["market"].as_str().unwrap_or("KR");
    let Ok(market) = Market::parse(m_str) else {
        return MultiCandidateEval::base(cand, cand.price, cand.change_pct, "skip", "시장 코드 오류", held_pos.is_some());
    };
    let Some(spec) = get_spec(&cfg.strategy_id) else {
        return MultiCandidateEval::base(cand, cand.price, cand.change_pct, "skip", "알 수 없는 전략", held_pos.is_some());
    };
    let empty_obj = json!({});
    let Ok(mut strat) = (spec.build)(bot.get("params").unwrap_or(&empty_obj)) else {
        return MultiCandidateEval::base(cand, cand.price, cand.change_pct, "skip", "전략 파라미터 오류", held_pos.is_some());
    };

    let (live_px, live_chg, live_open) = tick.display(cand.price, cand.change_pct);
    let is_intraday = spec.timeframe != "1d";
    let cap = bot["capital"].as_f64().unwrap_or(0.0);
    let slot_cash = (cap / cfg.max_positions as f64).max(1.0);

    // Intraday 5m / 15m strategies
    if is_intraday {
        let Ok(interval) = Interval::parse(spec.timeframe) else {
            return MultiCandidateEval::base(
                cand,
                live_px,
                live_chg,
                "skip",
                "봉 주기 오류",
                held_pos.is_some(),
            );
        };
        if tick.quote.is_none() {
            return MultiCandidateEval::base(
                cand,
                0.,
                live_chg,
                "skip",
                "현재가 수신 대기 중",
                held_pos.is_some(),
            );
        }
        let (prov, mut candles) =
            match market::get_candles(state, uid, market, &cand.symbol, interval, 200).await {
                Ok(v) => v,
                Err(e) => {
                    return MultiCandidateEval::base(
                        cand,
                        live_px,
                        live_chg,
                        "skip",
                        format!("분봉 조회 실패: {}", e.message),
                        held_pos.is_some(),
                    );
                }
            };
        if let Some(session) = tick.session {
            let ready = session
                .filter_candles(state, uid, market, &mut candles, strat.id())
                .await;
            if !ready && held_pos.is_none() {
                return MultiCandidateEval::base(
                    cand,
                    live_px,
                    live_chg,
                    "watch",
                    "전 거래일 정규장 종가가 없어 매수를 보류했습니다",
                    false,
                );
            }
        }
        if candles.len() < strat.warmup() + 2 {
            return MultiCandidateEval::base(
                cand,
                live_px,
                live_chg,
                "skip",
                "분봉 데이터 부족",
                held_pos.is_some(),
            );
        }
        if let Err(stale) =
            protections::check_candle_freshness(&candles, interval, Utc::now(), prov == "mock")
        {
            return MultiCandidateEval::base(
                cand,
                live_px,
                live_chg,
                "skip",
                stale,
                held_pos.is_some(),
            );
        }

        let input = IntradayInput {
            cand,
            held_pos,
            live_px,
            live_chg,
            slot_cash,
            session: tick.session,
        };
        let mut ev = evaluate_intraday(input, &candles, strat.as_mut());
        if ev.signal == "buy" {
            let fresh = tick
                .session
                .zip(tick.quote.as_ref())
                .zip(ev.bar_time)
                .is_some_and(|((session, quote), bar)| {
                    let active = Session {
                        now: Utc::now().timestamp(),
                        ..session
                    };
                    active.confirms_entry(quote, bar, interval.seconds())
                });
            if !fresh {
                ev.signal = "watch".into();
                ev.signal_reason = "매수 신호가 나온 뒤의 현재가를 기다립니다".into();
            }
        }
        return ev;
    }

    // Daily-bar daytrade strategies: closing_bet, vol_breakout, gap_reversion
    let (prov, mut candles) = match market::get_candles(state, uid, market, &cand.symbol, Interval::D1, 120).await {
        Ok(v) => v,
        Err(e) => {
            return MultiCandidateEval::base(
                cand,
                live_px,
                live_chg,
                "skip",
                format!("일봉 조회 실패: {}", e.message),
                held_pos.is_some(),
            );
        }
    };
    if candles.len() < strat.warmup() + 2 {
        return MultiCandidateEval::base(cand, live_px, live_chg, "skip", "일봉 데이터 부족", held_pos.is_some());
    }
    if let Err(stale) = protections::check_candle_freshness(&candles, Interval::D1, Utc::now(), prov == "mock") {
        return MultiCandidateEval::base(cand, live_px, live_chg, "skip", stale, held_pos.is_some());
    }

    // Patch today's live close if quote is fresher
    if live_px > 0.0 {
        if let Some(last_c) = candles.last_mut() {
            if executor::day_of(last_c.time).as_str() == today {
                last_c.close = live_px;
                last_c.high = last_c.high.max(live_px);
                last_c.low = last_c.low.min(live_px);
            }
        }
    }
    let eff_px = if live_px > 0.0 {
        live_px
    } else {
        candles.last().map(|c| c.close).unwrap_or(0.0)
    };

    // Next-day open exit for overnight daytrade strategies (closing_bet, vol_breakout, gap_reversion)
    if let Some(hp) = held_pos {
        if !hp.entry_date.is_empty() && hp.entry_date.as_str() < today {
            let mut ev = MultiCandidateEval::base(
                cand,
                eff_px,
                live_chg,
                "sell",
                if cfg.strategy_id == "closing_bet" {
                    "종가베팅 익일 시초가 청산"
                } else {
                    "익일 시초가 자동 청산"
                },
                true,
            );
            ev.bar_time = candles.last().map(|c| c.time);
            return ev;
        }
        let mut ev = MultiCandidateEval::base(
            cand,
            eff_px,
            live_chg,
            "watch",
            "당일 진입 보유 중 (내일 시초가 청산 예정)",
            true,
        );
        ev.bar_time = candles.last().map(|c| c.time);
        return ev;
    }

    if cfg.strategy_id == "closing_bet" {
        let bars = Bars::from_candles(&candles);
        strat.prepare(&bars);
        let orders = strat.on_bar(
            bars.len() - 1,
            &Context {
                position: Position::flat(),
                cash: slot_cash,
                equity: slot_cash,
            },
        );
        if let Some(buy_o) = orders.iter().find(|o| o.side == "buy") {
            let mut ev = MultiCandidateEval::base(cand, eff_px, live_chg, "buy", &buy_o.reason, false);
            ev.bar_time = bars.time.last().copied();
            ev.entry_atr = strat.last_atr();
            return ev;
        }
        let mut ev = MultiCandidateEval::base(
            cand,
            eff_px,
            live_chg,
            "watch",
            "종가베팅 조건 미충족 (강한 양봉·고가근접 대기)",
            false,
        );
        ev.bar_time = bars.time.last().copied();
        ev.entry_atr = strat.last_atr();
        return ev;
    }

    // vol_breakout / gap_reversion: evaluate past completed bars for today's trigger price vs live price
    let past: Vec<_> = candles
        .iter()
        .filter(|c| executor::day_of(c.time).as_str() < today)
        .cloned()
        .collect();
    let eval_slice = if past.len() >= strat.warmup() + 2 {
        &past[..]
    } else {
        &candles[..candles.len() - 1]
    };
    let bars = Bars::from_candles(eval_slice);
    let noise20 = extractors::avg_noise_ratio(&bars, 20);
    strat.prepare(&bars);
    let orders = strat.on_bar(
        bars.len() - 1,
        &Context {
            position: Position::flat(),
            cash: slot_cash,
            equity: slot_cash,
        },
    );

    // 3-stage today_open resolution: live quote open -> today's 1d bar -> today's first 5m bar open
    let mut today_open_opt = live_open.filter(|&x| x > 0.0).or_else(|| {
        candles
            .iter()
            .find(|c| executor::day_of(c.time).as_str() == today)
            .map(|c| c.open)
            .filter(|&x| x > 0.0)
    });
    if today_open_opt.is_none() && cfg.strategy_id == "vol_breakout" {
        if let Ok((_, m5)) = market::get_candles(state, uid, market, &cand.symbol, Interval::M5, 60).await {
            today_open_opt = m5
                .iter()
                .find(|c| executor::day_of(c.time).as_str() == today && c.open > 0.0)
                .map(|c| c.open);
        }
    }

    if let Some(buy_o) = orders.iter().find(|o| o.side == "buy") {
        if buy_o.stop_from_open.is_some() {
            let Some(today_open) = today_open_opt else {
                let mut ev = MultiCandidateEval::base(cand, eff_px, live_chg, "watch", "오늘 시가 수신 대기 중", false);
                ev.noise_ratio = noise20;
                return ev;
            };
            let prev_idx = bars.len() - 1;
            let prev_range = (bars.high[prev_idx] - bars.low[prev_idx]).max(0.0);
            let base_k = bot
                .get("params")
                .and_then(|p| p.get("k"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.5);
            let (eff_k, trigger) = compute_vol_breakout_trigger(
                today_open,
                prev_range,
                base_k,
                noise20,
                cfg.use_noise_k,
            );
            let dist_pct = if eff_px > 0.0 {
                (trigger / eff_px - 1.0) * 100.0
            } else {
                0.0
            };
            let k_tag = if cfg.use_noise_k {
                format!("동적노이즈 K={eff_k:.2}")
            } else {
                format!("K={eff_k:.2}")
            };
            let hit = eff_px >= trigger && prev_range > 0.0;
            let reason = if hit {
                format!("변동성 돌파 충족 ({k_tag} · 현재 {eff_px:.2} ≥ 돌파가 {trigger:.2})")
            } else {
                format!("돌파 대기 (목표 ≥ {trigger:.2} · {dist_pct:+.2}% 남음 · {k_tag})")
            };
            let mut ev = MultiCandidateEval::base(
                cand,
                eff_px,
                live_chg,
                if hit { "buy" } else { "watch" },
                reason,
                false,
            );
            ev.bar_time = candles.last().map(|c| c.time);
            ev.entry_atr = strat.last_atr();
            ev.today_open = Some(today_open);
            ev.trigger_price = Some(trigger);
            ev.distance_pct = Some(dist_pct);
            ev.applied_k = Some(eff_k);
            ev.noise_ratio = noise20;
            return ev;
        }
        if let Some(lim) = buy_o.limit {
            let dist_pct = if eff_px > 0.0 {
                (lim / eff_px - 1.0) * 100.0
            } else {
                0.0
            };
            let hit = eff_px <= lim;
            let reason = if hit {
                format!("{} 충족 (현재 {eff_px:.2} ≤ 목표가 {lim:.2})", buy_o.reason)
            } else {
                format!("갭 매수 대기 (목표 ≤ {lim:.2} · 현재 {eff_px:.2})")
            };
            let mut ev = MultiCandidateEval::base(
                cand,
                eff_px,
                live_chg,
                if hit { "buy" } else { "watch" },
                reason,
                false,
            );
            ev.bar_time = candles.last().map(|c| c.time);
            ev.entry_atr = strat.last_atr();
            ev.today_open = today_open_opt;
            ev.trigger_price = Some(lim);
            ev.distance_pct = Some(dist_pct);
            ev.noise_ratio = noise20;
            return ev;
        }
        let mut ev = MultiCandidateEval::base(cand, eff_px, live_chg, "buy", &buy_o.reason, false);
        ev.bar_time = candles.last().map(|c| c.time);
        ev.entry_atr = strat.last_atr();
        ev.today_open = today_open_opt;
        ev.noise_ratio = noise20;
        return ev;
    }

    let mut ev = MultiCandidateEval::base(
        cand,
        eff_px,
        live_chg,
        "watch",
        "매수 조건 미충족 (이평 추세 필터 대기)",
        false,
    );
    ev.bar_time = candles.last().map(|c| c.time);
    ev.entry_atr = strat.last_atr();
    ev.today_open = today_open_opt;
    ev.noise_ratio = noise20;
    if cfg.strategy_id == "vol_breakout" {
        if let Some(today_open) = today_open_opt {
            let prev_idx = bars.len() - 1;
            let prev_range = (bars.high[prev_idx] - bars.low[prev_idx]).max(0.0);
            let base_k = bot
                .get("params")
                .and_then(|p| p.get("k"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.5);
            let (eff_k, trigger) = compute_vol_breakout_trigger(
                today_open,
                prev_range,
                base_k,
                noise20,
                cfg.use_noise_k,
            );
            ev.trigger_price = Some(trigger);
            ev.applied_k = Some(eff_k);
            if eff_px > 0.0 {
                ev.distance_pct = Some((trigger / eff_px - 1.0) * 100.0);
            }
        }
    }
    ev
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockTarget {
    None,
    Permanent,
    Daily,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateAction {
    UseLocked(Vec<String>),
    FreshExtract(LockTarget),
}

/// Pure policy decision for `extract_mode`:
/// - `once`: keep the initially extracted symbols until the user triggers `force_reextract`
/// - `daily`: extract once per trading day (`today`) and lock that basket for the whole day
/// - `intraday` (or `custom_list`): always run live extraction directly
pub fn select_candidate_action(
    extract_mode: &str,
    extractor_id: &str,
    locked_symbols: &[String],
    daily_locked_date: Option<&str>,
    daily_locked_symbols: &[String],
    today: &str,
    force_reextract: bool,
) -> CandidateAction {
    if extractor_id == "custom_list" {
        return CandidateAction::FreshExtract(LockTarget::None);
    }
    match extract_mode {
        "once" => {
            if !force_reextract && !locked_symbols.is_empty() {
                CandidateAction::UseLocked(locked_symbols.to_vec())
            } else {
                CandidateAction::FreshExtract(LockTarget::Permanent)
            }
        }
        "daily" => {
            if !force_reextract && daily_locked_date == Some(today) && !daily_locked_symbols.is_empty() {
                CandidateAction::UseLocked(daily_locked_symbols.to_vec())
            } else {
                CandidateAction::FreshExtract(LockTarget::Daily)
            }
        }
        _ => CandidateAction::FreshExtract(LockTarget::None),
    }
}

fn read_str_vec(bot: &Value, key: &str) -> Vec<String> {
    bot.get(key)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_uppercase()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn merge_symbol_names(bot: &mut Value, items: &[ExtractedStock]) -> bool {
    if !bot.get("symbol_names").is_some_and(|v| v.is_object()) {
        bot["symbol_names"] = json!({});
    }
    let Some(map) = bot["symbol_names"].as_object_mut() else {
        return false;
    };
    let mut changed = false;
    for it in items {
        let nm = it.name.trim();
        if !nm.is_empty() && map.get(&it.symbol).and_then(|v| v.as_str()) != Some(nm) {
            map.insert(it.symbol.clone(), json!(nm));
            changed = true;
        }
    }
    changed
}

/// Best-effort initial candidate population on bot creation / source change so users immediately
/// see their picked or auto-selected stocks (with names & metrics) without waiting for a manual click.
pub async fn initialize_candidates(state: &AppState, bot: &mut Value) {
    let uid = bot["user_id"].as_str().unwrap_or("").to_string();
    let market = bot["market"].as_str().unwrap_or("KR").to_string();
    let cfg = cfg_of(bot);
    let today = crate::autotrade::scheduler::target_date(state, &uid, &market, Utc::now())
        .await
        .unwrap_or_else(|_| Utc::now().format("%Y-%m-%d").to_string());
    let Ok((items, _)) = resolve_candidates_for_bot(state, bot, &cfg, &today, false).await else {
        return;
    };
    if items.is_empty() {
        return;
    }
    merge_symbol_names(bot, &items);
    let initial_cands: Vec<Value> = items
        .iter()
        .map(|c| {
            MultiCandidateEval::base(
                c,
                c.price,
                c.change_pct,
                "watch",
                "생성 시 초기 선택 완료 (신호 점검 대기)",
                false,
            )
            .to_json()
        })
        .collect();
    let now = now_iso();
    for ledger in ["paper", "live"] {
        if bot["state"][ledger].is_object() {
            bot["state"][ledger]["last_candidates"] = Value::Array(initial_cands.clone());
            bot["state"][ledger]["last_extract_at"] = json!(now);
        }
    }
    let summary = items
        .iter()
        .take(10)
        .map(|c| {
            if c.name != c.symbol && !c.name.is_empty() {
                format!("{}({})", c.name, c.symbol)
            } else {
                c.symbol.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mode_lbl = if cfg.extractor == "custom_list" {
        "직접 지정"
    } else if cfg.extract_mode == "once" {
        "초기 고정"
    } else if cfg.extract_mode == "daily" {
        "오늘 자동 선택"
    } else {
        "초기 자동 선택"
    };
    bots::log(
        state,
        bot,
        "config",
        &format!("[멀티단타] {mode_lbl} 종목 {}개 준비 완료: {summary}", items.len()),
        "info",
        None,
    )
    .await;
    bots::save(state, bot);
}

async fn extract_for_bot_raw(
    state: &AppState,
    bot: &Value,
    cfg: &MultiCfg,
    force_refresh: bool,
) -> ApiResult<Vec<ExtractedStock>> {
    let uid = bot["user_id"].as_str().unwrap_or("");
    let market = Market::parse(bot["market"].as_str().unwrap_or("KR"))?;
    let req = ExtractRequest {
        market,
        extractor: cfg.extractor.clone(),
        universe: Some(cfg.universe.clone()),
        custom_symbols: cfg.custom_symbols.clone(),
        condition_seq: if cfg.condition_seq.is_empty() {
            None
        } else {
            Some(cfg.condition_seq.clone())
        },
        limit: cfg.scan_limit,
        force_refresh,
    };
    extractors::extract_candidates(state, uid, &req).await
}

async fn score_locked_symbols(
    state: &AppState,
    bot: &Value,
    cfg: &MultiCfg,
    locked_syms: &[String],
    force_refresh: bool,
) -> ApiResult<Vec<ExtractedStock>> {
    let uid = bot["user_id"].as_str().unwrap_or("");
    let market = Market::parse(bot["market"].as_str().unwrap_or("KR"))?;
    let uses_uni = extractors::get_extractor(&cfg.extractor).is_some_and(|e| e.uses_universe);
    let mut items = if uses_uni {
        let req = ExtractRequest {
            market,
            extractor: cfg.extractor.clone(),
            universe: Some("custom".to_string()),
            custom_symbols: locked_syms.to_vec(),
            condition_seq: None,
            limit: locked_syms.len().max(1),
            force_refresh,
        };
        extractors::extract_candidates(state, uid, &req).await.unwrap_or_default()
    } else {
        vec![]
    };

    let present: HashSet<String> = items.iter().map(|i| i.symbol.clone()).collect();
    let missing: Vec<String> = locked_syms
        .iter()
        .filter(|s| !present.contains(*s))
        .cloned()
        .collect();
    if !missing.is_empty() {
        let fb_req = ExtractRequest {
            market,
            extractor: "custom_list".to_string(),
            universe: None,
            custom_symbols: missing,
            condition_seq: None,
            limit: locked_syms.len().max(1),
            force_refresh: false,
        };
        if let Ok(extra) = extractors::extract_candidates(state, uid, &fb_req).await {
            items.extend(extra);
        }
    }
    Ok(items)
}

async fn resolve_candidates_for_bot(
    state: &AppState,
    bot: &mut Value,
    cfg: &MultiCfg,
    today: &str,
    force_reextract: bool,
) -> ApiResult<(Vec<ExtractedStock>, LockTarget)> {
    let locked_syms = read_str_vec(bot, "locked_symbols");
    let daily_syms = read_str_vec(bot, "daily_locked_symbols");
    let daily_date = bot.get("daily_locked_date").and_then(|v| v.as_str()).map(|s| s.to_string());

    match select_candidate_action(
        &cfg.extract_mode,
        &cfg.extractor,
        &locked_syms,
        daily_date.as_deref(),
        &daily_syms,
        today,
        force_reextract,
    ) {
        CandidateAction::UseLocked(syms) => {
            let items = score_locked_symbols(state, bot, cfg, &syms, false).await?;
            Ok((items, LockTarget::None))
        }
        CandidateAction::FreshExtract(target) => {
            let items = extract_for_bot_raw(state, bot, cfg, force_reextract || target != LockTarget::None).await?;
            let syms: Vec<String> = items.iter().map(|i| i.symbol.clone()).collect();
            if !syms.is_empty() {
                match target {
                    LockTarget::Permanent => {
                        bot["locked_symbols"] = json!(syms);
                        bot["locked_at"] = json!(now_iso());
                        return Ok((items, LockTarget::Permanent));
                    }
                    LockTarget::Daily => {
                        bot["daily_locked_date"] = json!(today);
                        bot["daily_locked_symbols"] = json!(syms);
                        return Ok((items, LockTarget::Daily));
                    }
                    LockTarget::None => {}
                }
            }
            Ok((items, LockTarget::None))
        }
    }
}

async fn check_market_timing_info(state: &AppState, bot: &Value, today: &str) -> (f64, String, Option<Value>) {
    let mt = bot.get("market_timing").and_then(|v| v.as_object());
    let mode = mt.and_then(|m| m.get("mode")).and_then(|v| v.as_str()).unwrap_or("off");
    if mode == "off" {
        return (1.0, "off".to_string(), None);
    }
    let uid = bot["user_id"].as_str().unwrap_or("");
    let m_str = bot["market"].as_str().unwrap_or("KR");
    let snap = market_timing::current_regime_snapshot(
        state,
        uid,
        m_str,
        mt.and_then(|m| m.get("benchmark")).and_then(|v| v.as_str()),
        mt.and_then(|m| m.get("ma_short")).and_then(|v| v.as_u64()).unwrap_or(20) as usize,
        mt.and_then(|m| m.get("ma_long")).and_then(|v| v.as_u64()).unwrap_or(60) as usize,
        Some(today),
    )
    .await;
    let reg = snap["regime"].as_str().unwrap_or("bull").to_string();
    let scale = market_timing::buy_scale_for(mode, &reg);
    (scale, format!("{mode}:{reg}"), Some(snap))
}

/// Read-only preview wrapper for callers that only hold `&Value`.
pub async fn preview(state: &AppState, bot: &Value, today: &str) -> ApiResult<Value> {
    let mut cloned = bot.clone();
    preview_mut(state, &mut cloned, today, false).await
}

/// Preview (dry-run) for UI '지금 점검', semi-auto staging, and manual '후보 종목 다시 추출'.
/// Persists newly locked (`once`) or daily-locked (`daily`) candidate symbols onto `bot`.
pub async fn preview_mut(
    state: &AppState,
    bot: &mut Value,
    today: &str,
    force_reextract: bool,
) -> ApiResult<Value> {
    let uid = bot["user_id"].as_str().unwrap_or("").to_string();
    let market = Market::parse(bot["market"].as_str().unwrap_or("KR"))?;
    let mode = bot["mode"].as_str().unwrap_or("paper").to_string();
    let sk = bots::state_key(&mode).to_string();
    let cfg = cfg_of(bot);
    let session = if get_spec(&cfg.strategy_id).is_some_and(|s| s.timeframe != "1d") {
        if bots::is_real_mode(&mode)
            && !market::is_live_provider(&market::provider_name(state, market))
        {
            return Err(ApiError::conflict(
                "mock_market_data",
                "분봉 매매에는 실제 시세 연결이 필요합니다",
            ));
        }
        Session::for_preview(state, bot, today).await
    } else {
        None
    };
    let st = bots::state(bot).clone();
    let held = open_positions_vec(&st);
    let held_map: HashMap<String, HeldPos> = held.iter().cloned().map(|h| (h.symbol.clone(), h)).collect();

    let (mt_scale, mt_tag, mt_snap) = check_market_timing_info(state, bot, today).await;
    let exit_all_bear = mt_tag == "exit_all:bear";

    let mut orders: Vec<Value> = Vec::new();
    let mut total_pos_val = 0.0;
    let mut evals: Vec<MultiCandidateEval> = Vec::new();

    // 1. Evaluate all held positions (risk stop/TP/trailing + strategy exit)
    let mut held_prices_updated = false;
    for hp in &held {
        let tick = Tick::read(state, &uid, market, &hp.symbol, session).await;
        let (px, chg, _) = tick.display(hp.entry_price, 0.0);
        if px > 0.0 {
            if !bot["state"][&sk]["last_prices"].is_object() {
                bot["state"][&sk]["last_prices"] = json!({});
            }
            bot["state"][&sk]["last_prices"][&hp.symbol] = json!(px);
            held_prices_updated = true;
        }
        total_pos_val += hp.qty * px;
        let eff_pk = hp.peak_price.max(px);
        if exit_all_bear {
            orders.push(json!({
                "symbol": hp.symbol,
                "side": "sell",
                "kind": "market",
                "qty": hp.qty as i64,
                "price": px,
                "reason": "마켓 타이밍 하락장 현금 대피",
                "text": format!("{} ({}) 매도 — 마켓 타이밍 하락장 대피", hp.name, hp.symbol),
            }));
            continue;
        }
        if let Some((reason, _)) = tick.quote.as_ref().and_then(|_| check_risk_exit(&cfg.risk, hp.entry_price, eff_pk, px)) {
            orders.push(json!({
                "symbol": hp.symbol,
                "side": "sell",
                "kind": "market",
                "qty": hp.qty as i64,
                "price": px,
                "reason": reason,
                "text": format!("{} ({}) 매도 — {reason}", hp.name, hp.symbol),
            }));
            continue;
        }
        let dummy_cand = ExtractedStock {
            symbol: hp.symbol.clone(),
            name: hp.name.clone(),
            price: px,
            change_pct: chg,
            gap_pct: None,
            vol_ratio: None,
            atr_pct: None,
            rsi2: None,
            ibs: None,
            noise_ratio: None,
            strength_hint: None,
            score: 100.0,
            qualified: true,
            reason: "현재 보유 종목".to_string(),
            tags: vec!["보유 중".to_string()],
        };
        let ev = evaluate_symbol_strategy(state, bot, &cfg, today, &dummy_cand, Some(hp), &tick).await;
        if ev.signal == "sell" {
            orders.push(json!({
                "symbol": hp.symbol,
                "side": "sell",
                "kind": "market",
                "qty": hp.qty as i64,
                "price": ev.price,
                "signal_bar_time": ev.bar_time,
                "price_trigger": ev.price_trigger,
                "reason": ev.signal_reason,
                "text": format!("{} ({}) 매도 — {}", hp.name, hp.symbol, ev.signal_reason),
            }));
        }
        evals.push(ev);
    }

    // 2. Resolve candidate basket per extract_mode (daily / once / intraday) & evaluate
    let (extracted, lock_updated) = resolve_candidates_for_bot(state, bot, &cfg, today, force_reextract).await?;
    let names_updated = merge_symbol_names(bot, &extracted);
    let stopped_set: HashSet<String> = if st.get("stopped_today_date").and_then(|v| v.as_str()) == Some(today) {
        st.get("stopped_today")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    } else {
        HashSet::new()
    };

    for cand in &extracted {
        if held_map.contains_key(&cand.symbol) {
            continue;
        }
        let tick = Tick::read(state, &uid, market, &cand.symbol, session).await;
        let mut ev = evaluate_symbol_strategy(state, bot, &cfg, today, cand, None, &tick).await;
        if ev.signal == "buy" && stopped_set.contains(&cand.symbol) {
            ev.signal = "skip".to_string();
            ev.signal_reason =
                "당일 청산·손절 또는 매수 접수 확인 대기로 추가 매수를 보류했습니다".to_string();
        }
        evals.push(ev);
    }

    evals.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "buy" => 0,
            "sell" => 1,
            "watch" => 2,
            _ => 3,
        };
        rank(&a.signal)
            .cmp(&rank(&b.signal))
            .then_with(|| b.extract_score.total_cmp(&a.extract_score))
    });

    let open_slots = cfg.max_positions.saturating_sub(held.len());
    if open_slots > 0 && mt_scale > 0.0 {
        for ev in evals.iter().filter(|e| e.signal == "buy" && !e.held).take(open_slots) {
            orders.push(json!({
                "symbol": ev.symbol,
                "side": "buy",
                "kind": "market",
                "price": ev.price,
                "signal_bar_time": ev.bar_time,
                "price_trigger": ev.price_trigger,
                "reason": ev.signal_reason,
                "text": format!("{} ({}) 매수 — {}", ev.name, ev.symbol, ev.signal_reason),
            }));
        }
    }

    let cash = st
        .get("cash")
        .and_then(|v| v.as_f64())
        .unwrap_or_else(|| bot["capital"].as_f64().unwrap_or(0.0));
    let cand_json: Vec<Value> = evals.iter().map(|e| e.to_json()).collect();

    if lock_updated != LockTarget::None || force_reextract || names_updated || held_prices_updated {
        bot["state"][&sk]["last_candidates"] = Value::Array(cand_json.clone());
        bot["state"][&sk]["last_extract_at"] = json!(now_iso());
        if held_prices_updated {
            let (eq, _) = bots::state_equity_and_invested(bot, &sk);
            executor::record_day_equity(&mut bot["state"][&sk], today, eq);
        }
        if lock_updated != LockTarget::None || force_reextract {
            let sym_csv = extracted
                .iter()
                .map(|c| {
                    if c.name != c.symbol && !c.name.is_empty() {
                        format!("{}({})", c.name, c.symbol)
                    } else {
                        c.symbol.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let msg = if force_reextract {
                format!("[멀티단타] 수동 재추출 완료 ({}종목): {sym_csv}", extracted.len())
            } else if lock_updated == LockTarget::Permanent {
                format!("[멀티단타] 최초 추출 종목 {}개 고정 완료: {sym_csv}", extracted.len())
            } else {
                format!("[멀티단타] 오늘({today}) 후보 종목 {}개 새로 추출 완료: {sym_csv}", extracted.len())
            };
            if bot.get("id").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()) {
                bots::log(state, bot, "config", &msg, "info", None).await;
            }
        }
        if bot.get("id").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()) {
            bots::save(state, bot);
        }
    }

    Ok(json!({
        "date": today,
        "bar_date": Utc::now().format("%Y-%m-%d %H:%M").to_string(),
        "position": { "qty": held.iter().map(|x| x.qty as i64).sum::<i64>(), "entry_price": 0.0 },
        "positions": st.get("positions").cloned().unwrap_or_else(|| json!({})),
        "cash": cash,
        "today_open": Value::Null,
        "last": total_pos_val,
        "market_regime": mt_snap,
        "extract_mode": cfg.extract_mode,
        "locked_symbols": bot.get("locked_symbols").cloned().unwrap_or_else(|| json!([])),
        "daily_locked_date": bot.get("daily_locked_date").cloned().unwrap_or(Value::Null),
        "daily_locked_symbols": bot.get("daily_locked_symbols").cloned().unwrap_or_else(|| json!([])),
        "candidates": cand_json,
        "orders": orders,
    }))
}

fn paper_buy(
    st: &mut Value,
    sym: &str,
    name: &str,
    qty: i64,
    price: f64,
    c: Costs,
    date: &str,
    bar_time: Option<i64>,
    entry_atr: Option<f64>,
    reason: &str,
) {
    let px = price * (1.0 + c.slippage_pct / 100.0);
    let value = (qty as f64) * px;
    let fee = value * c.commission_pct / 100.0;
    let cash = st["cash"].as_f64().unwrap_or(0.0);
    st["cash"] = json!(cash - value - fee);
    if !st["positions"].is_object() {
        st["positions"] = json!({});
    }
    st["positions"][sym] = json!({
        "qty": qty,
        "entry_price": px,
        "peak_price": px,
        "entry_date": date,
        "entry_bar_time": bar_time,
        "entry_atr": entry_atr,
        "name": name,
    });
    if !st["last_prices"].is_object() {
        st["last_prices"] = json!({});
    }
    st["last_prices"][sym] = json!(price);
    st["trades"].as_array_mut().unwrap().push(json!({
        "symbol": sym,
        "entry_date": date,
        "entry_price": px,
        "qty": qty,
        "entry_reason": format!("[{sym}] {reason}"),
        "cost_basis": value + fee,
        "exit_date": Value::Null,
        "exit_price": Value::Null,
        "exit_reason": "",
        "pnl": Value::Null,
        "return_pct": Value::Null,
    }));
}

fn paper_sell(st: &mut Value, sym: &str, price: f64, c: Costs, date: &str, reason: &str) -> f64 {
    let qty = st["positions"]
        .get(sym)
        .and_then(|p| p.get("qty"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    if qty <= 0.0 {
        return 0.0;
    }
    let px = price * (1.0 - c.slippage_pct / 100.0);
    let value = qty * px;
    let net = value - value * (c.commission_pct + c.tax_pct) / 100.0;
    let cash = st["cash"].as_f64().unwrap_or(0.0);
    st["cash"] = json!(cash + net);
    let mut pnl_out = 0.0;
    if let Some(trades) = st["trades"].as_array_mut() {
        if let Some(t) = trades.iter_mut().rev().find(|t| {
            t.get("symbol").and_then(|v| v.as_str()) == Some(sym)
                && t.get("exit_date").is_none_or(|v| v.is_null())
        }) {
            let cb = t.get("cost_basis").and_then(|v| v.as_f64()).unwrap_or(value);
            pnl_out = net - cb;
            t["exit_date"] = json!(date);
            t["exit_price"] = json!(px);
            t["exit_reason"] = json!(reason);
            t["pnl"] = json!(pnl_out);
            t["return_pct"] = json!(if cb > 0.0 { (net / cb - 1.0) * 100.0 } else { 0.0 });
        }
    }
    if let Some(pm) = st["positions"].as_object_mut() {
        pm.remove(sym);
    }
    if let Some(cands) = st.get_mut("last_candidates").and_then(|v| v.as_array_mut()) {
        cands.retain(|c| {
            let same = c
                .get("symbol")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(sym));
            let was_held_only = c.get("held").and_then(|v| v.as_bool()).unwrap_or(false)
                || c.get("extract_reason").and_then(|v| v.as_str()) == Some("현재 보유 종목");
            !(same && was_held_only)
        });
    }
    if !st["last_prices"].is_object() {
        st["last_prices"] = json!({});
    }
    st["last_prices"][sym] = json!(price);
    pnl_out
}

fn mark_stopped_today(st: &mut Value, today: &str, sym: &str) {
    if st.get("stopped_today_date").and_then(|v| v.as_str()) != Some(today) {
        st["stopped_today_date"] = json!(today);
        st["stopped_today"] = json!([]);
    }
    if let Some(arr) = st["stopped_today"].as_array_mut() {
        if !arr.iter().any(|v| v.as_str() == Some(sym)) {
            arr.push(json!(sym));
        }
    }
}

fn bump_today_trades(st: &mut Value, today: &str) -> i64 {
    if st.get("today_trades_date").and_then(|v| v.as_str()) != Some(today) {
        st["today_trades_date"] = json!(today);
        st["today_trades_count"] = json!(0);
    }
    let next = st["today_trades_count"].as_i64().unwrap_or(0) + 1;
    st["today_trades_count"] = json!(next);
    next
}

async fn send_live_order(
    state: &AppState,
    bot: &mut Value,
    sym: &str,
    side: &str,
    qty: i64,
    signal_price: f64,
    cid: &str,
    today: &str,
    reason: &str,
) -> ApiResult<Value> {
    let m = bot["market"].as_str().unwrap_or("KR").to_string();
    let uid = bot["user_id"].as_str().unwrap_or("").to_string();
    let bot_id = bot["id"].as_str().unwrap_or("").to_string();
    let payload = json!({
        "clientOrderId": cid,
        "symbol": sym,
        "side": side,
        "orderType": "MARKET",
        "timeInForce": "DAY",
        "quantity": qty.to_string(),
    });
    let built = json!({
        "market": m,
        "payload": payload,
        "checks": intraday::order_checks(bot, qty as f64 * signal_price.max(1.0)),
    });
    let r = match trading::submit(state, &built, &uid, &format!("bot:{bot_id}")).await {
        Ok(receipt) => receipt,
        Err(err) => {
            if side == "BUY"
                && err.code == "order_unconfirmed"
                && intraday::strategy_step(bot).is_some()
            {
                mark_stopped_today(&mut bot["state"]["live"], today, sym);
                bots::log(
                    state,
                    bot,
                    "error",
                    &format!("[멀티단타] {sym} 매수 접수 여부가 확인되지 않아 오늘 이 종목의 추가 매수를 보류합니다. 증권사 주문 내역을 확인하세요."),
                    "error",
                    Some(json!({"code":err.code})),
                ).await;
                bots::save(state, bot);
            }
            return Err(err);
        }
    };
    bot["state"]["live"]["pending"].as_array_mut().unwrap().push(json!({
        "kind": "order",
        "id": r["orderId"],
        "symbol": sym,
        "side": side,
        "qty": qty,
        "date": today,
        "synced": 0.0,
        "signal_price": signal_price,
        "reason": reason,
    }));
    bots::log(
        state,
        bot,
        "order",
        &format!(
            "[멀티단타] {sym} {} 시장가 {qty}주 — {reason}",
            if side == "BUY" { "매수" } else { "매도" }
        ),
        "info",
        None,
    )
    .await;
    Ok(r)
}

/// Runs one scheduler/manual execution tick for a multi-symbol daytrade bot.
pub async fn run_step(
    state: &AppState,
    bot: &mut Value,
    today: &str,
    now: DateTime<Utc>,
    session_start: DateTime<Utc>,
    session_end: DateTime<Utc>,
    force_manual: bool,
) -> ApiResult<Value> {
    let mode = bot["mode"].as_str().unwrap_or("paper").to_string();
    let sk = bots::state_key(&mode).to_string();
    let uid = bot["user_id"].as_str().unwrap_or("").to_string();
    let bot_id = bot["id"].as_str().unwrap_or("").to_string();
    let m = bot["market"].as_str().unwrap_or("KR").to_string();
    let market = Market::parse(&m)?;
    let cfg = cfg_of(bot);
    let spec = get_spec(&cfg.strategy_id).ok_or_else(|| ApiError::code_only(400, "unknown_strategy"))?;
    let is_intraday = spec.timeframe != "1d";
    let session = is_intraday.then(|| Session::from_times(session_start, session_end, now));
    let is_closing_bet = cfg.strategy_id == "closing_bet";

    if is_intraday
        && bot["state"][&sk]
            .get("intraday_closed_date")
            .and_then(|v| v.as_str())
            == Some(today)
    {
        return Ok(json!({ "skipped": "closed_for_day" }));
    }

    if bot["state"][&sk]
        .get("today_trades_date")
        .and_then(|v| v.as_str())
        != Some(today)
    {
        bot["state"][&sk]["today_trades_date"] = json!(today);
        bot["state"][&sk]["today_trades_count"] = json!(0);
        bot["state"][&sk]["stopped_today_date"] = json!(today);
        bot["state"][&sk]["stopped_today"] = json!([]);
    }

    if mode == "live" {
        let _ = crate::autotrade::scalp::reconcile_live(state, bot, today).await;
    }

    let c = executor::costs_for(state, &uid, market).await;

    // Track symbols that already have an unsettled live broker order to prevent duplicate submissions
    let mut pending_sell_syms: HashSet<String> = HashSet::new();
    let mut pending_buy_syms: HashSet<String> = HashSet::new();
    if mode == "live" {
        if let Some(arr) = bot["state"]["live"]["pending"].as_array() {
            for p in arr {
                let sym = p.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                let side = p.get("side").and_then(|v| v.as_str()).unwrap_or("");
                if sym.is_empty() {
                    continue;
                }
                if side.eq_ignore_ascii_case("SELL") {
                    pending_sell_syms.insert(sym.to_string());
                } else if side.eq_ignore_ascii_case("BUY") {
                    pending_buy_syms.insert(sym.to_string());
                }
            }
        }
    }

    // 1. Mandatory EOD flatten 10 mins before close for intraday 5m/15m strategies
    if is_intraday && now >= session_end - Duration::minutes(EOD_FLATTEN_MINS) {
        let held = open_positions_vec(&bot["state"][&sk]);
        let mut awaiting_order = !pending_buy_syms.is_empty();
        for hp in held {
            if pending_sell_syms.contains(&hp.symbol) {
                // Wait for the prior sell. A subsequent tick can still close a canceled remainder.
                awaiting_order = true;
                continue;
            }
            let tick = Tick::read(state, &uid, market, &hp.symbol, session).await;
            let (px, _, _) = tick.display(hp.entry_price, 0.0);
            if mode == "paper" {
                paper_sell(
                    &mut bot["state"]["paper"],
                    &hp.symbol,
                    px,
                    c,
                    today,
                    "장 마감 전 당일 강제 청산",
                );
                bots::log(
                    state,
                    bot,
                    "fill",
                    &format!("[모의/멀티단타] {} ({}) 마감 10분 전 강제 청산 @ {px:.2}", hp.name, hp.symbol),
                    "info",
                    None,
                )
                .await;
            } else {
                bump_today_trades(&mut bot["state"]["live"], today);
                // A lost response while waiting for another symbol must not create a new intent.
                let cid = client_order_id(&bot_id, today, &hp.symbol, "EOD", hp.qty as i64);
                let _ = send_live_order(
                    state,
                    bot,
                    &hp.symbol,
                    "SELL",
                    hp.qty as i64,
                    px,
                    &cid,
                    today,
                    "장 마감 전 당일 강제 청산",
                )
                .await;
            }
        }
        let (eq, _) = bots::state_equity_and_invested(bot, &sk);
        executor::record_day_equity(&mut bot["state"][&sk], today, eq);
        bot["state"][&sk]["last_run_date"] = json!(today);
        if awaiting_order {
            bots::save(state, bot);
            return Ok(json!({ "skipped": "waiting_for_close_orders" }));
        }
        bot["state"][&sk]["intraday_closed_date"] = json!(today);
        bots::save(state, bot);
        return Ok(json!({ "flattened": today }));
    }

    let (mt_scale, mt_tag, _) = check_market_timing_info(state, bot, today).await;
    let exit_all_bear = mt_tag == "exit_all:bear";

    if is_intraday
        && bots::is_real_mode(&mode)
        && !market::is_live_provider(&market::provider_name(state, market))
    {
        return Err(ApiError::conflict(
            "mock_market_data",
            "분봉 매매에는 실제 시세 연결이 필요합니다",
        ));
    }

    // 2. Exit monitoring on ALL open positions (common risk stops + strategy exit + market timing)
    let held = open_positions_vec(&bot["state"][&sk]);
    let mut exits = 0usize;
    let mut held_evals: Vec<MultiCandidateEval> = Vec::new();
    for hp in &held {
        let tick = Tick::read(state, &uid, market, &hp.symbol, session).await;
        let (px, chg, _) = tick.display(hp.entry_price, 0.0);
        if !bot["state"][&sk]["last_prices"].is_object() {
            bot["state"][&sk]["last_prices"] = json!({});
        }
        bot["state"][&sk]["last_prices"][&hp.symbol] = json!(px);
        let new_pk = hp.peak_price.max(px);
        if let Some(p_obj) = bot["state"][&sk]["positions"]
            .get_mut(&hp.symbol)
            .and_then(|v| v.as_object_mut())
        {
            p_obj.insert("peak_price".to_string(), json!(new_pk));
        }

        let mut exit_decision: Option<(String, bool)> = if exit_all_bear {
            Some(("마켓 타이밍 하락장 현금 대피".to_string(), false))
        } else {
            tick.quote.as_ref().and_then(|_| check_risk_exit(&cfg.risk, hp.entry_price, new_pk, px))
        };

        let dummy_cand = ExtractedStock {
            symbol: hp.symbol.clone(),
            name: hp.name.clone(),
            price: px,
            change_pct: chg,
            gap_pct: None,
            vol_ratio: None,
            atr_pct: None,
            rsi2: None,
            ibs: None,
            noise_ratio: None,
            strength_hint: None,
            score: 100.0,
            qualified: true,
            reason: "현재 보유 종목".to_string(),
            tags: vec!["보유 중".to_string()],
        };
        let ev = evaluate_symbol_strategy(state, bot, &cfg, today, &dummy_cand, Some(hp), &tick).await;
        if exit_decision.is_none() && ev.signal == "sell" {
            let is_loss = px < hp.entry_price;
            exit_decision = Some((ev.signal_reason.clone(), is_loss));
        }

        if let Some((reason, is_loss)) = exit_decision {
            if mode == "live" && pending_sell_syms.contains(&hp.symbol) {
                held_evals.push(ev);
                continue;
            }
            exits += 1;
            let same_day_overnight_exit = !is_intraday && hp.entry_date.as_str() == today;
            if mode == "paper" {
                let pnl = paper_sell(&mut bot["state"]["paper"], &hp.symbol, px, c, today, &reason);
                if is_loss || pnl < 0.0 || same_day_overnight_exit {
                    mark_stopped_today(&mut bot["state"]["paper"], today, &hp.symbol);
                }
                bots::log(
                    state,
                    bot,
                    "fill",
                    &format!("[모의/멀티단타] {} ({}) 매도 @ {px:.2} — {reason}", hp.name, hp.symbol),
                    if is_loss { "warn" } else { "info" },
                    None,
                )
                .await;
            } else {
                let seq_n = bump_today_trades(&mut bot["state"]["live"], today);
                let cid = client_order_id(&bot_id, today, &hp.symbol, "SELL", seq_n);
                if send_live_order(state, bot, &hp.symbol, "SELL", hp.qty as i64, px, &cid, today, &reason)
                    .await
                    .is_ok()
                {
                    pending_sell_syms.insert(hp.symbol.clone());
                    if is_loss || same_day_overnight_exit {
                        mark_stopped_today(&mut bot["state"]["live"], today, &hp.symbol);
                    }
                } else {
                    held_evals.push(ev);
                }
            }
        } else {
            held_evals.push(ev);
        }
    }

    // 3. Entry scan over extracted multi-stock basket
    let cur_held = open_positions_vec(&bot["state"][&sk]);
    let held_set: HashSet<String> = cur_held.iter().map(|h| h.symbol.clone()).collect();
    let occupied_slots = cur_held.len() + pending_buy_syms.len();
    let open_slots = cfg.max_positions.saturating_sub(occupied_slots);
    let used_trades = bot["state"][&sk]["today_trades_count"].as_u64().unwrap_or(0) as usize;

    let entry_window_ok = if force_manual {
        true
    } else if is_closing_bet {
        now >= session_end - Duration::minutes(CLOSING_BET_START_MINS)
            && now < session_end - Duration::minutes(CLOSING_BET_END_MINS)
    } else if is_intraday {
        now < session_end - Duration::minutes(EOD_FLATTEN_MINS)
    } else {
        now < session_end - Duration::minutes(15)
    };

    let (extracted, lock_updated) = resolve_candidates_for_bot(state, bot, &cfg, today, false)
        .await
        .unwrap_or_else(|_| (vec![], LockTarget::None));
    merge_symbol_names(bot, &extracted);
    if lock_updated != LockTarget::None && !extracted.is_empty() {
        let sym_csv = extracted
            .iter()
            .map(|c| c.symbol.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let msg = if lock_updated == LockTarget::Permanent {
            format!("[멀티단타] 최초 추출 종목 {}개 고정 완료: {sym_csv}", extracted.len())
        } else {
            format!("[멀티단타] 오늘({today}) 후보 종목 {}개 새로 추출 완료: {sym_csv}", extracted.len())
        };
        bots::log(state, bot, "config", &msg, "info", None).await;
    }
    let stopped_set: HashSet<String> = bot["state"][&sk]["stopped_today"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();

    // Capture before ranking by signal or P&L. No additional scans in the trading path.
    if mode == "paper" {
        if let Some(s) = session {
            let observed = Session {
                now: Utc::now().timestamp(),
                ..s
            };
            let symbols: Vec<_> = extracted.iter().map(|c| c.symbol.as_str()).collect();
            super::entry_timing::capture(state, bot, today, observed, c, &symbols);
        }
    }
    let mut scan_evals: Vec<MultiCandidateEval> = Vec::new();
    for cand in &extracted {
        if held_set.contains(&cand.symbol) {
            continue;
        }
        let tick = Tick::read(state, &uid, market, &cand.symbol, session).await;
        let mut ev = evaluate_symbol_strategy(state, bot, &cfg, today, cand, None, &tick).await;
        if ev.signal == "buy" && stopped_set.contains(&cand.symbol) {
            ev.signal = "skip".to_string();
            ev.signal_reason =
                "당일 청산·손절 또는 매수 접수 확인 대기로 추가 매수를 보류했습니다".to_string();
        }
        if ev.signal == "buy" && pending_buy_syms.contains(&cand.symbol) {
            ev.wait("이미 접수한 매수의 체결 여부를 확인 중입니다");
        }
        scan_evals.push(ev);
    }

    scan_evals.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "buy" => 0,
            "watch" => 1,
            _ => 2,
        };
        rank(&a.signal)
            .cmp(&rank(&b.signal))
            .then_with(|| b.extract_score.total_cmp(&a.extract_score))
    });

    let mut entries = 0usize;
    if open_slots > 0 && used_trades < cfg.max_trades_per_day && entry_window_ok && mt_scale > 0.0 {
        let (est_eq, _) = bots::state_equity_and_invested(bot, &sk);
        let buy_block = protections::check_buy_allowed(bot, &bot["state"][&sk], today, Some(est_eq));
        if buy_block.is_none() {
            let eff_cap = if mode == "paper" {
                bots::state_equity_and_invested(bot, "paper").0.max(0.0)
            } else {
                bots::live_effective_capital(bot)
            };
            let slot_budget = (eff_cap / cfg.max_positions as f64) * mt_scale;
            let mut rem_live_cap = if mode == "paper" {
                0.0
            } else {
                bots::live_remaining_budget(bot)
            };

            for ev in scan_evals
                .iter_mut()
                .filter(|e| {
                    e.signal == "buy"
                        && !held_set.contains(&e.symbol)
                        && !stopped_set.contains(&e.symbol)
                        && !pending_buy_syms.contains(&e.symbol)
                })
                .take(open_slots)
            {
                let cur_trades = bot["state"][&sk]["today_trades_count"].as_u64().unwrap_or(0) as usize;
                if cur_trades >= cfg.max_trades_per_day {
                    break;
                }
                if let Some(blk) = protections::check_symbol_buy_allowed(
                    state,
                    bot,
                    &bot["state"][&sk],
                    today,
                    Some(est_eq),
                    market,
                    &ev.symbol,
                )
                .await
                {
                    bots::log(
                        state,
                        bot,
                        "skip",
                        &format!("[멀티단타] {} 진입 보류: {blk}", ev.symbol),
                        "warn",
                        None,
                    )
                    .await;
                    continue;
                }
                if !positive(ev.price) {
                    continue;
                }
                if mode == "paper" {
                    let cash = bot["state"]["paper"]["cash"].as_f64().unwrap_or(0.0);
                    let denom = ev.price * (1.0 + c.slippage_pct / 100.0) * (1.0 + c.commission_pct / 100.0);
                    let raw_qty = if denom > 0.0 {
                        (cash.min(slot_budget) / denom).floor() as i64
                    } else {
                        0
                    };
                    let qty = exposure::cap_buy_qty_and_log(state, bot, &ev.symbol, raw_qty, denom).await;
                    if qty <= 0 {
                        continue;
                    }
                    paper_buy(
                        &mut bot["state"]["paper"],
                        &ev.symbol,
                        &ev.name,
                        qty,
                        ev.price,
                        c,
                        today,
                        ev.bar_time,
                        ev.entry_atr,
                        &ev.signal_reason,
                    );
                    bump_today_trades(&mut bot["state"]["paper"], today);
                    entries += 1;
                    bots::log(
                        state,
                        bot,
                        "fill",
                        &format!(
                            "[모의/멀티단타] {} ({}) 매수 {qty}주 @ {:.2} — {}",
                            ev.name, ev.symbol, ev.price, ev.signal_reason
                        ),
                        "info",
                        None,
                    )
                    .await;
                } else {
                    let (client, seq) = account_client(state, &uid)?;
                    let currency = if m == "KR" { "KRW" } else { "USD" };
                    let mut bp_p = HashMap::new();
                    bp_p.insert("currency".to_string(), currency.to_string());
                    let bp = normalize(
                        client
                            .request("GET", "/api/v1/buying-power", Some(&bp_p), None, Some(seq))
                            .await?
                            .unwrap_or_else(|| json!({})),
                        "",
                    );
                    let avail = bp.get("cashBuyingPower").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let headroom = ((c.slippage_pct + c.commission_pct) / 100.0).max(LIVE_BUY_HEADROOM);
                    let order_budget = avail.min(slot_budget).min(rem_live_cap);
                    // A long multi-symbol scan can outlive the bar or the breakout.
                    let price = if let Some(s) = session {
                        let latest = Tick::read(state, &uid, market, &ev.symbol, Some(s)).await;
                        let Some(quote) = latest.quote else {
                            ev.wait("주문 직전 현재가를 확인할 수 없어 매수를 보류했습니다");
                            continue;
                        };
                        let Ok(interval) = Interval::parse(spec.timeframe) else {
                            continue;
                        };
                        let active = Session {
                            now: Utc::now().timestamp(),
                            ..s
                        };
                        ev.price = quote.price;
                        ev.change_pct = quote.change_pct;
                        ev.distance_pct = ev.trigger_price.map(|p| (p / quote.price - 1.) * 100.);
                        if !ev
                            .bar_time
                            .is_some_and(|t| active.confirms_entry(&quote, t, interval.seconds()))
                        {
                            ev.wait(
                                "주문 직전 신호 또는 현재가의 유효 시간이 지나 매수를 보류했습니다",
                            );
                            continue;
                        }
                        if !ev
                            .price_trigger
                            .is_some_and(|trigger| trigger.reached(quote.price))
                        {
                            ev.wait("주문 직전 가격이 매수 조건을 벗어나 다음 기회를 기다립니다");
                            continue;
                        }
                        quote.price
                    } else {
                        ev.price
                    };
                    let unit_cost = price * (1.0 + headroom);
                    let raw_qty = if order_budget > 0.0 && unit_cost > 0.0 {
                        (order_budget / unit_cost).floor() as i64
                    } else {
                        0
                    };
                    let qty = exposure::cap_buy_qty_and_log(state, bot, &ev.symbol, raw_qty, unit_cost).await;
                    if qty <= 0 {
                        continue;
                    }
                    let seq_n = bump_today_trades(&mut bot["state"]["live"], today);
                    let cid = client_order_id(&bot_id, today, &ev.symbol, "BUY", seq_n);
                    match send_live_order(
                        state,
                        bot,
                        &ev.symbol,
                        "BUY",
                        qty,
                        price,
                        &cid,
                        today,
                        &ev.signal_reason,
                    )
                    .await
                    {
                        Ok(_) => {
                            rem_live_cap = (rem_live_cap - (qty as f64) * unit_cost).max(0.0);
                            entries += 1;
                        }
                        Err(err) if is_intraday => {
                            if err.code == "order_unconfirmed" {
                                rem_live_cap = (rem_live_cap - (qty as f64) * unit_cost).max(0.0);
                                ev.wait("매수 접수가 확인되지 않았습니다. 증권사 주문 내역을 확인하세요");
                            } else {
                                ev.wait("매수 주문 처리 중 문제가 생겼습니다. 증권사 주문 내역을 확인하세요");
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    }

    // Report the final decision, including a failed price recheck during a long scan.
    let mut all_cands_json: Vec<Value> = held_evals.iter().map(|e| e.to_json()).collect();
    all_cands_json.extend(scan_evals.iter().map(|e| e.to_json()));
    bot["state"][&sk]["last_candidates"] = Value::Array(all_cands_json);
    bot["state"][&sk]["last_extract_at"] = json!(now_iso());

    let (eq, _) = bots::state_equity_and_invested(bot, &sk);
    executor::record_day_equity(&mut bot["state"][&sk], today, eq);
    bot["state"][&sk]["last_run_date"] = json!(today);
    protections::evaluate_after_step(state, bot, today).await;
    bots::save(state, bot);
    Ok(json!({
        "ran": today,
        "entries": entries,
        "exits": exits,
        "candidates": scan_evals.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_noise_k_scales_breakout_trigger_by_noise_ratio() {
        // Fixed K = 0.5: open 10,000 + 0.5 * 1,000 = 10,500
        let (k_fixed, trig_fixed) = compute_vol_breakout_trigger(10_000.0, 1_000.0, 0.5, Some(0.32), false);
        assert!((k_fixed - 0.5).abs() < 1e-9);
        assert!((trig_fixed - 10_500.0).abs() < 1e-6);

        // Dynamic Noise K on clean stock (noise 0.32): enters earlier at 10,320
        let (k_clean, trig_clean) = compute_vol_breakout_trigger(10_000.0, 1_000.0, 0.5, Some(0.32), true);
        assert!((k_clean - 0.32).abs() < 1e-9);
        assert!((trig_clean - 10_320.0).abs() < 1e-6);

        // Dynamic Noise K on noisy whipsaw stock (noise 0.78): demands wider 10,780 breakout
        let (k_noisy, trig_noisy) = compute_vol_breakout_trigger(10_000.0, 1_000.0, 0.5, Some(0.78), true);
        assert!((k_noisy - 0.78).abs() < 1e-9);
        assert!((trig_noisy - 10_780.0).abs() < 1e-6);

        // Extreme noise gets safely clamped to [0.25, 0.85]
        let (k_lo, _) = compute_vol_breakout_trigger(10_000.0, 1_000.0, 0.5, Some(0.05), true);
        let (k_hi, _) = compute_vol_breakout_trigger(10_000.0, 1_000.0, 0.5, Some(0.99), true);
        assert!((k_lo - 0.25).abs() < 1e-9);
        assert!((k_hi - 0.85).abs() < 1e-9);
    }

    #[test]
    fn extract_mode_policy_handles_once_daily_intraday_and_force_refresh() {
        let locked = vec!["005930".to_string(), "000660".to_string()];
        let daily = vec!["035420".to_string(), "005380".to_string()];

        // 1. `once`: empty -> fresh extract & lock permanently; once locked -> reuse even on a new day
        assert_eq!(
            select_candidate_action("once", "larry_low_noise", &[], None, &[], "2026-12-01", false),
            CandidateAction::FreshExtract(LockTarget::Permanent)
        );
        assert_eq!(
            select_candidate_action("once", "larry_low_noise", &locked, None, &[], "2026-12-02", false),
            CandidateAction::UseLocked(locked.clone())
        );
        // Manual re-extract overrides lock and refreshes permanently
        assert_eq!(
            select_candidate_action("once", "larry_low_noise", &locked, None, &[], "2026-12-02", true),
            CandidateAction::FreshExtract(LockTarget::Permanent)
        );

        // 2. `daily`: same day -> reuse today's locked list; next trading day -> extract fresh & lock daily
        assert_eq!(
            select_candidate_action("daily", "larry_low_noise", &[], Some("2026-12-01"), &daily, "2026-12-01", false),
            CandidateAction::UseLocked(daily.clone())
        );
        assert_eq!(
            select_candidate_action("daily", "larry_low_noise", &[], Some("2026-12-01"), &daily, "2026-12-02", false),
            CandidateAction::FreshExtract(LockTarget::Daily)
        );
        assert_eq!(
            select_candidate_action("daily", "larry_low_noise", &[], Some("2026-12-01"), &daily, "2026-12-01", true),
            CandidateAction::FreshExtract(LockTarget::Daily)
        );

        // 3. `intraday` & `custom_list`: always fresh without locking
        assert_eq!(
            select_candidate_action("intraday", "volume_surge", &locked, Some("2026-12-01"), &daily, "2026-12-01", false),
            CandidateAction::FreshExtract(LockTarget::None)
        );
        assert_eq!(
            select_candidate_action("once", "custom_list", &locked, None, &[], "2026-12-01", false),
            CandidateAction::FreshExtract(LockTarget::None)
        );
    }
}
