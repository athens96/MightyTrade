//! Bot-level circuit breakers, consecutive-loss guards, cooldowns, and daily loss limits (MT-4).

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::{json, Value};

use crate::autotrade::{bots, executor};
use crate::errors::{ApiError, ApiResult};
use crate::market::models::{Candle, Interval, Market};
use crate::quant::engine::RiskRules;
use crate::state::AppState;
use crate::users::repository::now_iso;

pub fn default_guard() -> Value {
    json!({
        "max_drawdown_pct": 0.0,
        "max_consecutive_losses": 0,
        "cooldown_days": 0,
        "daily_loss_limit_pct": 0.0,
        "avoid_earnings_days": 0,
        "stoploss_window_hours": 0,
        "stoploss_limit_count": 0,
        "stoploss_lock_hours": 0,
        "symbol_cooldown_hours": 0,
        "low_profit_min_trades": 0,
        "low_profit_min_pct": 0.0,
        "low_profit_lock_hours": 0,
    })
}

fn parse_num_or_zero(v: Option<&Value>) -> ApiResult<f64> {
    match v {
        None | Some(Value::Null) => Ok(0.0),
        Some(x) => x
            .as_f64()
            .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
            .ok_or_else(|| ApiError::bad_request("invalid_guard", "서킷브레이커 설정값은 숫자여야 합니다")),
    }
}

pub fn validate_guard(raw: Option<&Value>) -> ApiResult<Value> {
    let Some(obj) = raw.and_then(|v| v.as_object()) else {
        return Ok(default_guard());
    };
    let mdd = parse_num_or_zero(obj.get("max_drawdown_pct"))?;
    let streak = parse_num_or_zero(obj.get("max_consecutive_losses"))? as i64;
    let cooldown = parse_num_or_zero(obj.get("cooldown_days"))? as i64;
    let daily = parse_num_or_zero(obj.get("daily_loss_limit_pct"))?;
    let avoid_earnings = parse_num_or_zero(obj.get("avoid_earnings_days"))? as i64;
    let sl_win_h = parse_num_or_zero(obj.get("stoploss_window_hours"))? as i64;
    let sl_lim_cnt = parse_num_or_zero(obj.get("stoploss_limit_count"))? as i64;
    let sl_lock_h = parse_num_or_zero(obj.get("stoploss_lock_hours"))? as i64;
    let sym_cd_h = parse_num_or_zero(obj.get("symbol_cooldown_hours"))? as i64;
    let lp_min_tr = parse_num_or_zero(obj.get("low_profit_min_trades"))? as i64;
    let lp_min_pct = parse_num_or_zero(obj.get("low_profit_min_pct"))?;
    let lp_lock_h = parse_num_or_zero(obj.get("low_profit_lock_hours"))? as i64;

    if !(0.0..=80.0).contains(&mdd) {
        return Err(ApiError::bad_request(
            "invalid_guard",
            "최대 허용 낙폭은 0 ~ 80% 범위여야 합니다",
        ));
    }
    if !(0..=20).contains(&streak) {
        return Err(ApiError::bad_request(
            "invalid_guard",
            "연속 손절 한도는 0 ~ 20회 범위여야 합니다",
        ));
    }
    if !(0..=60).contains(&cooldown) {
        return Err(ApiError::bad_request(
            "invalid_guard",
            "재진입 쿨다운 일수는 0 ~ 60일 범위여야 합니다",
        ));
    }
    if !(0.0..=50.0).contains(&daily) {
        return Err(ApiError::bad_request(
            "invalid_guard",
            "일일 손실 한도는 0 ~ 50% 범위여야 합니다",
        ));
    }
    if !(0..=14).contains(&avoid_earnings) {
        return Err(ApiError::bad_request(
            "invalid_guard",
            "실적발표일 전후 회피 일수는 0 ~ 14일 범위여야 합니다",
        ));
    }
    if !(0..=168).contains(&sl_win_h)
        || !(0..=20).contains(&sl_lim_cnt)
        || !(0..=168).contains(&sl_lock_h)
        || !(0..=168).contains(&sym_cd_h)
        || !(0..=50).contains(&lp_min_tr)
        || !(-50.0..=50.0).contains(&lp_min_pct)
        || !(0..=168).contains(&lp_lock_h)
    {
        return Err(ApiError::bad_request(
            "invalid_guard",
            "다층 보호막(시간창·쿨다운·저수익) 설정값이 허용 범위를 벗어났습니다",
        ));
    }
    Ok(json!({
        "max_drawdown_pct": (mdd * 10000.0).round() / 10000.0,
        "max_consecutive_losses": streak,
        "cooldown_days": cooldown,
        "daily_loss_limit_pct": (daily * 10000.0).round() / 10000.0,
        "avoid_earnings_days": avoid_earnings,
        "stoploss_window_hours": sl_win_h,
        "stoploss_limit_count": sl_lim_cnt,
        "stoploss_lock_hours": sl_lock_h,
        "symbol_cooldown_hours": sym_cd_h,
        "low_profit_min_trades": lp_min_tr,
        "low_profit_min_pct": (lp_min_pct * 10000.0).round() / 10000.0,
        "low_profit_lock_hours": lp_lock_h,
    }))
}

pub struct GuardCfg {
    pub max_drawdown_pct: f64,
    pub max_consecutive_losses: usize,
    pub cooldown_days: i64,
    pub daily_loss_limit_pct: f64,
    pub avoid_earnings_days: i64,
    pub stoploss_window_hours: i64,
    pub stoploss_limit_count: usize,
    pub stoploss_lock_hours: i64,
    pub symbol_cooldown_hours: i64,
    pub low_profit_min_trades: usize,
    pub low_profit_min_pct: f64,
    pub low_profit_lock_hours: i64,
}

pub fn guard_of(bot: &Value) -> GuardCfg {
    let g = bot.get("guard").and_then(|v| v.as_object());
    GuardCfg {
        max_drawdown_pct: g
            .and_then(|m| m.get("max_drawdown_pct"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        max_consecutive_losses: g
            .and_then(|m| m.get("max_consecutive_losses"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        cooldown_days: g
            .and_then(|m| m.get("cooldown_days"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        daily_loss_limit_pct: g
            .and_then(|m| m.get("daily_loss_limit_pct"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        avoid_earnings_days: g
            .and_then(|m| m.get("avoid_earnings_days"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        stoploss_window_hours: g
            .and_then(|m| m.get("stoploss_window_hours"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        stoploss_limit_count: g
            .and_then(|m| m.get("stoploss_limit_count"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        stoploss_lock_hours: g
            .and_then(|m| m.get("stoploss_lock_hours"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        symbol_cooldown_hours: g
            .and_then(|m| m.get("symbol_cooldown_hours"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        low_profit_min_trades: g
            .and_then(|m| m.get("low_profit_min_trades"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        low_profit_min_pct: g
            .and_then(|m| m.get("low_profit_min_pct"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        low_profit_lock_hours: g
            .and_then(|m| m.get("low_profit_lock_hours"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
    }
}

/// Checks Freqtrade-style Minimal ROI exit against elapsed minutes since entry.
pub fn check_minimal_roi(
    risk: &RiskRules,
    entry_price: f64,
    current_price: f64,
    elapsed_minutes: u64,
) -> Option<String> {
    if risk.roi_table.is_empty() || entry_price <= 0.0 || current_price <= 0.0 {
        return None;
    }
    let target_pct = risk.roi_target_pct(elapsed_minutes)?;
    let cur_pct = (current_price / entry_price - 1.0) * 100.0;
    if cur_pct >= target_pct {
        Some(format!(
            "시간별 목표 익절 도달 (ROI {elapsed_minutes}분 · 현재 {cur_pct:+.2}% ≥ 목표 {target_pct:+.1}%)"
        ))
    } else {
        None
    }
}

pub fn elapsed_minutes_since(entry_date_or_iso: Option<&str>, now: DateTime<Utc>) -> u64 {
    let Some(raw) = entry_date_or_iso else { return 0 };
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return (now - dt.with_timezone(&Utc)).num_minutes().max(0) as u64;
    }
    if let Ok(d) = NaiveDate::parse_from_str(raw.get(..10).unwrap_or(raw), "%Y-%m-%d") {
        if let Some(dt) = d.and_hms_opt(0, 0, 0).map(|ndt| ndt.and_utc()) {
            return (now - dt).num_minutes().max(0) as u64;
        }
    }
    0
}

fn parse_trade_time(t: &Value) -> Option<DateTime<Utc>> {
    let raw = t
        .get("exit_at")
        .and_then(|v| v.as_str())
        .or_else(|| t.get("exit_date").and_then(|v| v.as_str()))?;
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&Utc));
    }
    NaiveDate::parse_from_str(raw.get(..10).unwrap_or(raw), "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(23, 59, 59))
        .map(|ndt| ndt.and_utc())
}

fn parse_explicit_exit_at(t: &Value) -> Option<DateTime<Utc>> {
    let raw = t.get("exit_at").and_then(|v| v.as_str())?;
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn extend_lock_until(st: &mut Value, candidate: DateTime<Utc>, reason: &str) {
    let keep_existing = st
        .get("lock_until")
        .and_then(|v| v.as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|existing| existing.with_timezone(&Utc) >= candidate);
    if !keep_existing {
        st["lock_until"] = json!(candidate.to_rfc3339());
        st["lock_reason"] = json!(reason);
    }
}

fn extend_symbol_lock(st: &mut Value, sym: &str, candidate: DateTime<Utc>) {
    if !st["symbol_locks"].is_object() {
        st["symbol_locks"] = json!({});
    }
    let keep_existing = st["symbol_locks"]
        .get(sym)
        .and_then(|v| v.as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|existing| existing.with_timezone(&Utc) >= candidate);
    if !keep_existing {
        st["symbol_locks"][sym] = json!(candidate.to_rfc3339());
    }
}

/// Evaluates Freqtrade-style multi-layer protections (StoplossGuard window, SymbolCooldown, LowProfitGuard)
/// against recent closed trades and returns an active lock reason if blocked at `now`.
pub fn check_multilayer_locks(
    bot: &Value,
    st: &Value,
    symbol: Option<&str>,
    now: DateTime<Utc>,
) -> Option<String> {
    // 1. Persisted bot-level temporary lock (from StoplossGuard / LowProfitGuard)
    if let Some(lock_until) = st.get("lock_until").and_then(|v| v.as_str()) {
        if let Ok(dt) = DateTime::parse_from_rfc3339(lock_until) {
            if now < dt.with_timezone(&Utc) {
                let reason = st
                    .get("lock_reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("다층 보호막 임시 잠금");
                return Some(format!(
                    "{reason} (~{})",
                    dt.with_timezone(&Utc).format("%m-%d %H:%M UTC")
                ));
            }
        }
    }

    // 2. Per-symbol cooldown lock (case-insensitive symbol key lookup)
    if let Some(sym) = symbol.filter(|s| !s.is_empty()) {
        let sym_up = sym.to_uppercase();
        if let Some(until) = st
            .get("symbol_locks")
            .and_then(|m| m.get(&sym_up).or_else(|| m.get(sym)))
            .and_then(|v| v.as_str())
        {
            if let Ok(dt) = DateTime::parse_from_rfc3339(until) {
                if now < dt.with_timezone(&Utc) {
                    return Some(format!(
                        "{sym_up} 종목 단기 손절 쿨다운 보호 중 (~{})",
                        dt.with_timezone(&Utc).format("%m-%d %H:%M UTC")
                    ));
                }
            }
        }
    }

    // 3. Real-time check on recent trades if guard configured (works even before evaluate_after_step persists lock)
    let g = guard_of(bot);
    let trades = st
        .get("trades")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let is_closed = |t: &&Value| {
        t.get("exit_date").is_some_and(|v| !v.is_null())
            && t.get("pnl").is_some_and(|v| !v.is_null())
    };
    let total_closed = trades.iter().filter(is_closed).count() as u64;
    let reset_t_idx = st
        .get("guard_reset_trade_idx")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let effective_trades = if reset_t_idx <= trades.len() {
        &trades[reset_t_idx..]
    } else {
        &[][..]
    };
    let closed: Vec<&Value> = effective_trades.iter().filter(is_closed).collect();

    let sl_already_handled = st
        .get("last_stoploss_lock_closed")
        .and_then(|v| v.as_u64())
        == Some(total_closed);
    if !sl_already_handled && g.stoploss_window_hours > 0 && g.stoploss_limit_count > 0 {
        let cutoff = now - Duration::hours(g.stoploss_window_hours);
        let loss_cnt = closed
            .iter()
            .filter(|t| {
                t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) < 0.0
                    && parse_trade_time(t).is_some_and(|dt| dt >= cutoff)
            })
            .count();
        if loss_cnt >= g.stoploss_limit_count {
            return Some(format!(
                "단기 손절 보호막 작동 (최근 {}시간 내 {}회 손실 ≥ 한도 {}회)",
                g.stoploss_window_hours, loss_cnt, g.stoploss_limit_count
            ));
        }
    }

    let sym_already_handled = st
        .get("last_symbol_lock_closed")
        .and_then(|v| v.as_u64())
        == Some(total_closed);
    if !sym_already_handled && g.symbol_cooldown_hours > 0 {
        if let Some(sym) = symbol.filter(|s| !s.is_empty()) {
            let cutoff = now - Duration::hours(g.symbol_cooldown_hours);
            let recent_sym_loss = closed.iter().rev().any(|t| {
                let ts = t
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .or_else(|| bot.get("symbol").and_then(|v| v.as_str()))
                    .unwrap_or("");
                ts.eq_ignore_ascii_case(sym)
                    && t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) < 0.0
                    && parse_trade_time(t).is_some_and(|dt| dt >= cutoff)
            });
            if recent_sym_loss {
                return Some(format!(
                    "{} 종목 단기 쿨다운 보호 ({}시간 내 손절 이력)",
                    sym.to_uppercase(),
                    g.symbol_cooldown_hours
                ));
            }
        }
    }

    let lp_already_handled = st
        .get("last_low_profit_lock_closed")
        .and_then(|v| v.as_u64())
        == Some(total_closed);
    if !lp_already_handled && g.low_profit_min_trades > 0 && closed.len() >= g.low_profit_min_trades {
        let slice = &closed[closed.len() - g.low_profit_min_trades..];
        let expired_by_exit_at = if g.low_profit_lock_hours > 0 {
            slice
                .iter()
                .filter_map(|t| parse_explicit_exit_at(t))
                .max()
                .is_some_and(|latest| now >= latest + Duration::hours(g.low_profit_lock_hours))
        } else {
            false
        };
        if !expired_by_exit_at {
            let rets: Vec<f64> = slice
                .iter()
                .filter_map(|t| t.get("return_pct").and_then(|v| v.as_f64()))
                .collect();
            if rets.len() == g.low_profit_min_trades {
                let avg = rets.iter().sum::<f64>() / rets.len() as f64;
                if avg < g.low_profit_min_pct {
                    return Some(format!(
                        "저수익 구간 자동 보호 작동 (최근 {}회 평균 {avg:+.2}% < 기준 {:+.1}%)",
                        g.low_profit_min_trades, g.low_profit_min_pct
                    ));
                }
            }
        }
    }

    None
}

/// Pure check: returns a Korean block reason if `today` falls within `[-avoid_days, +avoid_days]`
/// of the upcoming `earnings_date` (`YYYY-MM-DD`).
pub fn check_earnings_avoidance(
    avoid_days: i64,
    today: &str,
    earnings_date: Option<&str>,
) -> Option<String> {
    if avoid_days <= 0 {
        return None;
    }
    let ed_str = earnings_date?;
    let td = NaiveDate::parse_from_str(today.get(..10).unwrap_or(today), "%Y-%m-%d").ok()?;
    let ed = NaiveDate::parse_from_str(ed_str.get(..10).unwrap_or(ed_str), "%Y-%m-%d").ok()?;
    let diff = (ed - td).num_days();
    if diff.abs() <= avoid_days {
        let d_tag = if diff > 0 {
            format!("D-{diff}")
        } else if diff == 0 {
            "D-Day".to_string()
        } else {
            format!("D+{}", -diff)
        };
        return Some(format!(
            "실적발표일({ed_str}, {d_tag}) 전후 {avoid_days}일 신규 진입 회피 보호 작동"
        ));
    }
    None
}

pub async fn check_symbol_buy_allowed(
    state: &AppState,
    bot: &Value,
    st: &Value,
    today: &str,
    current_equity: Option<f64>,
    market: Market,
    symbol: &str,
) -> Option<String> {
    if let Some(blk) = check_buy_allowed(bot, st, today, current_equity) {
        return Some(blk);
    }
    if let Some(blk) = check_multilayer_locks(bot, st, Some(symbol), Utc::now()) {
        return Some(blk);
    }
    let g = guard_of(bot);
    if g.avoid_earnings_days > 0 && !symbol.is_empty() {
        let ed = crate::market::research::next_earnings_date(state, market, symbol).await;
        if let Some(blk) = check_earnings_avoidance(g.avoid_earnings_days, today, ed.as_deref()) {
            return Some(blk);
        }
    }
    None
}

pub fn acknowledge_on_enable(bot: &mut Value) {
    let capital = bot["capital"].as_f64().unwrap_or(0.0);
    for m in ["paper", "live"] {
        if let Some(st) = bot
            .get_mut("state")
            .and_then(|s| s.get_mut(m))
            .and_then(|s| s.as_object_mut())
        {
            let had_tripped = st.remove("tripped").is_some();
            let had_lock_until = st
                .remove("lock_until")
                .and_then(|v| v.as_str().map(|s| !s.is_empty()))
                .unwrap_or(false);
            let _ = st.remove("lock_reason");
            let had_sym_locks = st
                .remove("symbol_locks")
                .and_then(|v| v.as_object().map(|map| !map.is_empty()))
                .unwrap_or(false);
            if had_tripped || had_lock_until || had_sym_locks {
                st.remove("last_symbol_lock_closed");
                st.remove("last_stoploss_lock_closed");
                st.remove("last_low_profit_lock_closed");
                let tr_len = st
                    .get("trades")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                st.insert("guard_reset_trade_idx".to_string(), json!(tr_len));
            }
            if had_tripped {
                let eq_len = st
                    .get("equity")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                let baseline = st
                    .get("equity")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.last())
                    .and_then(|e| e.get("value"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(capital);
                st.insert("guard_reset_equity_idx".to_string(), json!(eq_len));
                st.insert("guard_reset_baseline".to_string(), json!(baseline));
            }
        }
    }
}

pub fn check_buy_allowed(
    bot: &Value,
    st: &Value,
    today: &str,
    current_equity: Option<f64>,
) -> Option<String> {
    if let Some(tripped) = st.get("tripped").filter(|v| !v.is_null()) {
        let reason = tripped.get("reason").and_then(|v| v.as_str()).unwrap_or("");
        return Some(format!("서킷브레이커 보호 잠금 중 ({reason})"));
    }
    let g = guard_of(bot);
    if g.cooldown_days > 0 {
        if let Some(cd_until) = st.get("cooldown_until").and_then(|v| v.as_str()) {
            if !cd_until.is_empty() && today <= cd_until {
                return Some(format!("손절 후 쿨다운 휴식 중 (~{cd_until})"));
            }
        }
    }
    if g.daily_loss_limit_pct > 0.0 {
        let eqs = st
            .get("equity")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut prev_eq = eqs
            .iter()
            .rev()
            .find(|e| e.get("date").and_then(|d| d.as_str()).unwrap_or("") < today)
            .and_then(|e| e.get("value"))
            .and_then(|v| v.as_f64());
        if prev_eq.is_none() && !eqs.is_empty() {
            prev_eq = Some(bot["capital"].as_f64().unwrap_or(0.0));
        }
        let cur = current_equity.or_else(|| {
            eqs.last()
                .and_then(|e| e.get("value"))
                .and_then(|v| v.as_f64())
        });
        if let (Some(pe), Some(ce)) = (prev_eq, cur) {
            if pe > 0.0 {
                let drop_pct = (1.0 - ce / pe) * 100.0;
                if drop_pct >= g.daily_loss_limit_pct {
                    return Some(format!(
                        "일일 손실 한도 도달 (-{drop_pct:.1}% ≤ -{}%)",
                        fmt_g(g.daily_loss_limit_pct)
                    ));
                }
            }
        }
    }
    None
}

pub fn fmt_g(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub async fn trip_bot(state: &AppState, bot: &mut Value, today: &str, reason: &str) {
    bot["enabled"] = json!(false);
    let mode = bot["mode"].as_str().unwrap_or("paper").to_string();
    let sk = bots::state_key(&mode).to_string();
    let has_pending = bot["state"][&sk]["pending"]
        .as_array()
        .is_some_and(|a| !a.is_empty());
    bot["state"][&sk]["tripped"] = json!({
        "at": now_iso(),
        "date": today,
        "reason": reason,
    });
    if (mode == "live" || mode == "semi") && has_pending {
        let _ = executor::cancel_live_pending(state, bot).await;
    }
    bot["state"][&sk]["pending"] = json!([]);
    bots::log(
        state,
        bot,
        "protection",
        &format!("🛑 서킷브레이커 발동 — 봇 자동 일시정지: {reason}"),
        "warn",
        None,
    )
    .await;
}

pub async fn evaluate_after_step(
    state: &AppState,
    bot: &mut Value,
    today: &str,
) -> Option<String> {
    let g = guard_of(bot);
    let mode = bot["mode"].as_str().unwrap_or("paper").to_string();
    let sk = bots::state_key(&mode).to_string();

    // 1. Post-loss cooldown
    let trades = bot["state"][&sk]["trades"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let closed: Vec<&Value> = trades
        .iter()
        .filter(|t| {
            t.get("exit_date").is_some_and(|v| !v.is_null())
                && t.get("pnl").is_some_and(|v| !v.is_null())
        })
        .collect();
    if g.cooldown_days > 0 {
        if let Some(last_t) = closed.last() {
            let pnl = last_t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let exit_date = last_t.get("exit_date").and_then(|v| v.as_str()).unwrap_or("");
            let last_cd = bot["state"][&sk]
                .get("last_cooldown_exit")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if pnl < 0.0 && exit_date > last_cd {
                if let Ok(d) = NaiveDate::parse_from_str(&exit_date[..exit_date.len().min(10)], "%Y-%m-%d") {
                    let until = (d + Duration::days(g.cooldown_days)).to_string();
                    bot["state"][&sk]["cooldown_until"] = json!(until);
                    bot["state"][&sk]["last_cooldown_exit"] = json!(exit_date);
                }
            }
        }
    }

    // 2. Max drawdown circuit breaker
    let eqs = bot["state"][&sk]["equity"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if g.max_drawdown_pct > 0.0 && !eqs.is_empty() {
        let reset_idx = bot["state"][&sk]
            .get("guard_reset_equity_idx")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        if reset_idx < eqs.len() {
            let window = &eqs[reset_idx..];
            let capital = bot["capital"].as_f64().unwrap_or(0.0);
            let baseline = if reset_idx == 0 {
                capital
            } else {
                bot["state"][&sk]
                    .get("guard_reset_baseline")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(capital)
            };
            let mut peak = baseline;
            for e in window {
                let val = e.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if val > peak {
                    peak = val;
                }
            }
            let cur = window
                .last()
                .and_then(|e| e.get("value"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            if peak > 0.0 {
                let dd_pct = (1.0 - cur / peak) * 100.0;
                if dd_pct >= g.max_drawdown_pct {
                    let reason = format!(
                        "최대 허용 낙폭 도달 (-{dd_pct:.1}% / 한도 -{}%)",
                        fmt_g(g.max_drawdown_pct)
                    );
                    trip_bot(state, bot, today, &reason).await;
                    return Some(reason);
                }
            }
        }
    }

    // 3. Consecutive losing trades circuit breaker
    if g.max_consecutive_losses > 0 && !closed.is_empty() {
        let reset_t_idx = bot["state"][&sk]
            .get("guard_reset_trade_idx")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let recent_slice = if reset_t_idx <= trades.len() {
            &trades[reset_t_idx..]
        } else {
            &[][..]
        };
        let mut streak = 0usize;
        for t in recent_slice.iter().rev() {
            if t.get("exit_date").is_some_and(|v| !v.is_null())
                && t.get("pnl").is_some_and(|v| !v.is_null())
            {
                let pnl = t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if pnl < 0.0 {
                    streak += 1;
                } else {
                    break;
                }
            }
        }
        if streak >= g.max_consecutive_losses {
            let reason = format!(
                "{streak}회 연속 손절 발생 (한도 {}회)",
                g.max_consecutive_losses
            );
            trip_bot(state, bot, today, &reason).await;
            return Some(reason);
        }
    }

    // 4. Freqtrade-style multi-layer temporary locks (StoplossGuard window, SymbolCooldown, LowProfitGuard)
    // Only evaluate newly closed trades once so locks expire properly instead of extending infinitely on every tick.
    let now = Utc::now();
    let total_closed = closed.len();
    let reset_t_idx = bot["state"][&sk]
        .get("guard_reset_trade_idx")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let effective_closed: Vec<&Value> = if reset_t_idx <= trades.len() {
        trades[reset_t_idx..]
            .iter()
            .filter(|t| {
                t.get("exit_date").is_some_and(|v| !v.is_null())
                    && t.get("pnl").is_some_and(|v| !v.is_null())
            })
            .collect()
    } else {
        Vec::new()
    };

    if g.symbol_cooldown_hours > 0 {
        let prev_closed = bot["state"][&sk]
            .get("last_symbol_lock_closed")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        if total_closed > prev_closed {
            let delta = (total_closed - prev_closed).min(effective_closed.len());
            let newly_closed = &effective_closed[effective_closed.len() - delta..];
            for t in newly_closed {
                if t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) < 0.0 {
                    let sym = t
                        .get("symbol")
                        .and_then(|v| v.as_str())
                        .or_else(|| bot.get("symbol").and_then(|v| v.as_str()))
                        .unwrap_or("")
                        .to_uppercase();
                    if !sym.is_empty() {
                        extend_symbol_lock(
                            &mut bot["state"][&sk],
                            &sym,
                            now + Duration::hours(g.symbol_cooldown_hours),
                        );
                    }
                }
            }
            bot["state"][&sk]["last_symbol_lock_closed"] = json!(total_closed);
        }
    }
    if g.stoploss_window_hours > 0 && g.stoploss_limit_count > 0 && g.stoploss_lock_hours > 0 {
        let prev_closed = bot["state"][&sk]
            .get("last_stoploss_lock_closed")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        if total_closed > prev_closed {
            let delta = (total_closed - prev_closed).min(effective_closed.len());
            let newly_closed = &effective_closed[effective_closed.len() - delta..];
            let has_new_loss = newly_closed
                .iter()
                .any(|t| t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) < 0.0);
            if has_new_loss {
                let cutoff = now - Duration::hours(g.stoploss_window_hours);
                let loss_cnt = effective_closed
                    .iter()
                    .filter(|t| {
                        t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) < 0.0
                            && parse_trade_time(t).is_some_and(|dt| dt >= cutoff)
                    })
                    .count();
                if loss_cnt >= g.stoploss_limit_count {
                    let reason = format!(
                        "단기 손절 보호막 ({}시간 내 {}회 손실 → {}시간 휴식)",
                        g.stoploss_window_hours, loss_cnt, g.stoploss_lock_hours
                    );
                    extend_lock_until(
                        &mut bot["state"][&sk],
                        now + Duration::hours(g.stoploss_lock_hours),
                        &reason,
                    );
                    bots::log(state, bot, "protection", &format!("🛡️ {reason}"), "warn", None).await;
                }
            }
            bot["state"][&sk]["last_stoploss_lock_closed"] = json!(total_closed);
        }
    }
    if g.low_profit_min_trades > 0 && g.low_profit_lock_hours > 0 {
        let prev_closed = bot["state"][&sk]
            .get("last_low_profit_lock_closed")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        if total_closed > prev_closed {
            if effective_closed.len() >= g.low_profit_min_trades {
                let slice = &effective_closed[effective_closed.len() - g.low_profit_min_trades..];
                let rets: Vec<f64> = slice
                    .iter()
                    .filter_map(|t| t.get("return_pct").and_then(|v| v.as_f64()))
                    .collect();
                if rets.len() == g.low_profit_min_trades {
                    let avg = rets.iter().sum::<f64>() / rets.len() as f64;
                    if avg < g.low_profit_min_pct {
                        let reason = format!(
                            "저수익 구간 보호막 (최근 {}회 평균 {avg:+.2}% < {:+.1}% → {}시간 휴식)",
                            g.low_profit_min_trades, g.low_profit_min_pct, g.low_profit_lock_hours
                        );
                        extend_lock_until(
                            &mut bot["state"][&sk],
                            now + Duration::hours(g.low_profit_lock_hours),
                            &reason,
                        );
                        bots::log(state, bot, "protection", &format!("🛡️ {reason}"), "warn", None).await;
                    }
                }
            }
            bot["state"][&sk]["last_low_profit_lock_closed"] = json!(total_closed);
        }
    }

    None
}

/// Stale Data Guard (*151 Trading Strategies* bot skeleton safety principle, MT-25):
/// rejects frozen/stale market feeds before any live or intraday order decision is made.
/// Skipped when `is_mock` is true so deterministic fixture tests never fail on wall clock.
pub fn check_candle_freshness(
    candles: &[Candle],
    interval: Interval,
    now: DateTime<Utc>,
    is_mock: bool,
) -> Result<(), String> {
    if is_mock {
        return Ok(());
    }
    let Some(last) = candles.last() else {
        return Err("시세 캔들이 비어 있어 주문을 보류했습니다".to_string());
    };
    if last.close <= 0.0 || !last.close.is_finite() {
        return Err("비정상 시세(0 이하/NaN)가 감지되어 주문을 보류했습니다".to_string());
    }
    let age_sec = now.timestamp() - last.time;
    let max_age_sec = match interval {
        Interval::D1 => 8 * 86400, // covers long holiday streaks (Chuseok / Lunar New Year)
        Interval::W1 => 21 * 86400,
        _ => (3 * interval.seconds()).max(900), // 3× candle width, minimum 15m feed tolerance
    };
    if age_sec > max_age_sec {
        let mins = age_sec / 60;
        return Err(format!(
            "시세 데이터 지연(Stale, {}분 경과 / 허용 {}분) 감지 — 주문을 안전하게 보류했습니다",
            mins,
            max_age_sec / 60
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_candle(ts: i64, close: f64) -> Candle {
        Candle { time: ts, open: close, high: close, low: close, close, volume: 100.0 }
    }

    #[test]
    fn stale_data_guard_blocks_frozen_intraday_and_daily_feeds() {
        let now = Utc::now();
        let fresh_5m = vec![mk_candle(now.timestamp() - 300, 70_000.0)];
        assert!(check_candle_freshness(&fresh_5m, Interval::M5, now, false).is_ok());

        let stale_5m = vec![mk_candle(now.timestamp() - 2400, 70_000.0)];
        let err = check_candle_freshness(&stale_5m, Interval::M5, now, false).unwrap_err();
        assert!(err.contains("Stale"), "expected stale msg, got: {err}");
        // Mock provider bypasses wall-clock check
        assert!(check_candle_freshness(&stale_5m, Interval::M5, now, true).is_ok());

        let stale_1d = vec![mk_candle(now.timestamp() - 10 * 86400, 70_000.0)];
        assert!(check_candle_freshness(&stale_1d, Interval::D1, now, false).is_err());
        let fresh_1d = vec![mk_candle(now.timestamp() - 2 * 86400, 70_000.0)];
        assert!(check_candle_freshness(&fresh_1d, Interval::D1, now, false).is_ok());
    }
}
