//! Semi-automated '1-Click Confirm-to-Trade' ('승인 후 주문') staging & execution (MT-8).

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

use crate::account::toss_account::account_client;
use crate::autotrade::{bots, executor, protections};
use crate::autotrade::intraday::{self, Session, Trigger};
use crate::errors::{ApiError, ApiResult};
use crate::market::extras::normalize;
use crate::market::models::Market;
use crate::quant::data::cost_defaults;
use crate::state::AppState;
use crate::trading::orders as trading;
use crate::trading::ticks::{fmt_price, round_price};

const LIVE_BUY_HEADROOM: f64 = 0.005;

fn cid(bot_id: &str, approval_id: &str, idx: usize) -> String {
    crate::autotrade::sha256_hex32(&format!("{bot_id}:semi:{approval_id}:{idx}"))
}

pub fn is_expired(proposal: Option<&Value>, now: Option<DateTime<Utc>>) -> bool {
    let Some(prop) = proposal.filter(|v| v.is_object()) else {
        return true;
    };
    let Some(exp) = prop.get("expires_at").and_then(|v| v.as_str()) else {
        return false;
    };
    let now_dt = now.unwrap_or_else(Utc::now);
    DateTime::parse_from_rfc3339(exp)
        .map(|d| now_dt >= d.with_timezone(&Utc))
        .unwrap_or(false)
}

pub fn active_proposal(st: &Value, now: Option<DateTime<Utc>>) -> Option<Value> {
    let prop = st.get("pending_approval")?;
    if prop.is_null() || is_expired(Some(prop), now) {
        None
    } else {
        Some(prop.clone())
    }
}

// A multi-symbol condition becomes a market order only while the quote still satisfies it.
// Single-symbol limits and stops stay native orders and must have a valid level.
fn approval_valid(
    item: &Value,
    session: Option<Session>,
    step: i64,
    multi: bool,
    quote: Option<f64>,
) -> bool {
    let buy = item["side"] == "BUY";
    if buy
        && !session.is_some_and(|s| {
            item["signal_bar_time"]
                .as_i64()
                .is_some_and(|t| s.accepts_signal(t, step))
        })
    {
        return false;
    }
    match item["kind"].as_str() {
        Some("stop" | "limit") => !multi && item["level"].as_f64().is_some_and(intraday::positive),
        Some("market") if !item["price_trigger"].is_null() => {
            serde_json::from_value::<Trigger>(item["price_trigger"].clone())
                .is_ok_and(|t| quote.is_some_and(|p| t.reached(p)))
        }
        Some("market") => !buy || !multi,
        _ => false,
    }
}

// Bind web actions to the proposal the user reviewed. Legacy clients may still
// omit the id for proposals without the short, rolling intraday window.
pub(super) fn check_approval_id(bot: &Value, request: &Value) -> ApiResult<()> {
    let sk = bots::state_key(bot["mode"].as_str().unwrap_or("semi"));
    let pending = &bot["state"][sk]["pending_approval"];
    if !request["approval_id"].is_null() || pending["intraday_step"].is_number() {
        let id = request["approval_id"].as_str().filter(|id| !id.is_empty());
        if id.is_none() || id != pending["id"].as_str() {
            return Err(ApiError::conflict(
                "approval_changed",
                "승인 대기 주문이 바뀌었습니다. 새로고침 후 종목과 주문 조건을 다시 확인해 주세요.",
            ));
        }
    }
    Ok(())
}

fn approval_deadline(staged: &[Value], step: Option<i64>, end: DateTime<Utc>) -> DateTime<Utc> {
    let Some(step) = step else {
        return end;
    };
    // A stale buy in a mixed proposal is rejected per order. Don't expire a protective exit.
    if staged.iter().any(|o| o["side"] == "SELL") {
        return end;
    }
    let cutoff = end - chrono::Duration::minutes(intraday::FLATTEN_MINUTES);
    staged
        .iter()
        .filter_map(|o| {
            let expiry = o["signal_bar_time"].as_i64()?.checked_add(2 * step)?;
            DateTime::from_timestamp(expiry, 0)
        })
        .fold(cutoff, std::cmp::min)
}

pub async fn stage_from_scheduler(
    state: &AppState,
    bot: &mut Value,
    today: &str,
    session_end: DateTime<Utc>,
    now: Option<DateTime<Utc>>,
) -> ApiResult<Value> {
    let bar_step = intraday::strategy_step(bot);
    let is_intra = executor::is_intraday(bot);
    let is_scalp = executor::is_scalp(bot);
    let is_mdt = executor::is_multi_daytrade(bot);
    let is_cb = executor::is_closing_bet(bot);
    let sk = bots::state_key(bot["mode"].as_str().unwrap_or("semi")).to_string();
    if !is_intra && !is_cb && bot["state"][&sk]["last_run_date"].as_str() == Some(today) {
        return Ok(json!({ "skipped": "already_staged" }));
    }
    if (is_scalp || is_mdt) && active_proposal(&bot["state"][&sk], now).is_some() {
        return Ok(json!({ "skipped": "approval_pending" }));
    }

    let _ = executor::reconcile_live(state, bot, today).await;
    let pv = if is_mdt {
        crate::autotrade::multi_daytrade::preview_mut(state, bot, today, false).await?
    } else {
        executor::preview(state, bot, today).await?
    };
    if is_intra && !is_scalp && !is_mdt {
        // Deduplicate on the exact closed bar used in this preview, including across a bar boundary.
        let Some(bar_time) = pv["signal_bar_time"].as_i64() else {
            return Ok(json!({ "skipped": "waiting_for_bar" }));
        };
        if bot["state"][&sk]["last_bar_time"].as_i64() == Some(bar_time) {
            return Ok(json!({ "skipped": "already_staged_bar" }));
        }
        bot["state"][&sk]["last_bar_time"] = json!(bar_time);
    }

    bot["state"][&sk]["last_run_date"] = json!(today);
    let raw_orders = pv
        .get("orders")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if raw_orders.is_empty() {
        let bar_d = pv.get("bar_date").and_then(|v| v.as_str()).unwrap_or(today);
        bots::log(
            state,
            bot,
            "decision",
            &format!("[반자동] {bar_d} 기준 주문 신호 없음"),
            "info",
            None,
        )
        .await;
        bots::save(state, bot);
        return Ok(json!({ "staged": 0 }));
    }

    let buy_block = protections::check_buy_allowed(bot, &bot["state"][&sk], today, None);
    let uid = bot["user_id"].as_str().unwrap_or("").to_string();
    let (client, seq) = account_client(state, &uid)?;
    let m_str = bot["market"].as_str().unwrap_or("KR").to_string();
    let market = Market::parse(&m_str)?;
    let currency = if m_str == "KR" { "KRW" } else { "USD" };
    let d_cost = cost_defaults(state, &uid, market).await;
    let headroom = ((d_cost["slippage_pct"].as_f64().unwrap_or(0.05)
        + d_cost["commission_pct"].as_f64().unwrap_or(0.015))
        / 100.0)
        .max(LIVE_BUY_HEADROOM);

    let mut bp_p = HashMap::new();
    bp_p.insert("currency".to_string(), currency.to_string());
    let bp = normalize(
        client
            .request("GET", "/api/v1/buying-power", Some(&bp_p), None, Some(seq))
            .await?
            .unwrap_or_else(|| json!({})),
        "",
    );
    let avail_cash = bp.get("cashBuyingPower").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let kind = bots::bot_kind(bot).to_string();
    let eff_cap = bots::live_effective_capital(bot);
    let mut rem_budget = avail_cash.min(bots::live_remaining_budget(bot));
    let slot_cap: Option<f64> = if matches!(kind.as_str(), "multi_daytrade" | "scalp") {
        let max_pos = bot
            .get("max_positions")
            .and_then(|v| v.as_u64())
            .unwrap_or(if kind == "multi_daytrade" { 2 } else { 1 })
            .clamp(1, 5) as f64;
        Some(eff_cap / max_pos)
    } else {
        None
    };

    let mut staged: Vec<Value> = Vec::new();
    for o in &raw_orders {
        let side = o
            .get("side")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_uppercase();
        if side == "BUY" {
            if let Some(ref blk) = buy_block {
                bots::log(
                    state,
                    bot,
                    "skip",
                    &format!("[반자동] 신규 매수 보류: {blk}"),
                    "warn",
                    None,
                )
                .await;
                continue;
            }
        }
        let sym = o
            .get("symbol")
            .and_then(|v| v.as_str())
            .or_else(|| bot.get("symbol").and_then(|v| v.as_str()))
            .unwrap_or("")
            .trim()
            .to_uppercase();

        let mut pp = HashMap::new();
        pp.insert("symbols".to_string(), sym.clone());
        let p_rows = client
            .request("GET", "/api/v1/prices", Some(&pp), None, None)
            .await?
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let broker_px = p_rows
            .first()
            .and_then(|r| r.get("lastPrice"))
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .filter(|p| intraday::positive(*p));
        let cur_px = broker_px
            .or_else(|| o.get("price").and_then(|v| v.as_f64()))
            .or_else(|| pv.get("last").and_then(|v| v.as_f64()))
            .unwrap_or(0.0);

        let o_kind = o.get("kind").and_then(|v| v.as_str()).unwrap_or("market");
        let level: Option<f64> = if o_kind == "limit" {
            o.get("limit").and_then(|v| v.as_f64())
        } else if let Some(st_v) = o.get("stop").and_then(|v| v.as_f64()) {
            Some(st_v)
        } else if let Some(sfo) = o.get("stop_from_open").and_then(|v| v.as_f64()) {
            let base = pv.get("today_open").and_then(|v| v.as_f64()).unwrap_or(cur_px);
            Some(base + sfo)
        } else {
            None
        };

        if bar_step.is_some() {
            if !o["price_trigger"].is_null() {
                let Ok(trigger) = serde_json::from_value::<Trigger>(o["price_trigger"].clone())
                else {
                    continue;
                };
                if !broker_px.is_some_and(|px| trigger.reached(px)) {
                    continue;
                }
            }
            if (o_kind == "limit" || o_kind == "stop") && !level.is_some_and(intraday::positive) {
                continue;
            }
        }
        let qty: i64 = if side == "BUY" {
            let ref_px = level.unwrap_or(cur_px);
            if ref_px <= 0.0 {
                continue;
            }
            let order_budget = match slot_cap {
                Some(sc) => rem_budget.min(sc),
                None => rem_budget,
            };
            let max_q = (order_budget / (ref_px * (1.0 + headroom))).floor() as i64;
            let req_q = o.get("qty").and_then(|v| v.as_i64()).unwrap_or(max_q);
            let q = req_q.min(max_q);
            if q <= 0 {
                continue;
            }
            rem_budget = (rem_budget - (q as f64) * ref_px * (1.0 + headroom)).max(0.0);
            q
        } else {
            let mut sq = HashMap::new();
            sq.insert("symbol".to_string(), sym.clone());
            let sellable = client
                .request("GET", "/api/v1/sellable-quantity", Some(&sq), None, Some(seq))
                .await?
                .and_then(|v| v.get("sellableQuantity").cloned())
                .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .unwrap_or(0.0) as i64;
            let held_q = if matches!(kind.as_str(), "rebalance" | "rotation" | "scalp" | "multi_daytrade") {
                bot["state"][&sk]["positions"]
                    .get(&sym)
                    .and_then(|p| p.get("qty"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0) as i64
            } else {
                bot["state"][&sk]["position"]["qty"].as_f64().unwrap_or(0.0) as i64
            };
            let req_q = o.get("qty").and_then(|v| v.as_i64()).unwrap_or(held_q);
            let q = req_q.min(held_q).min(sellable);
            if q <= 0 {
                continue;
            }
            q
        };

        let default_text = format!(
            "{sym} {} {qty}주",
            if side == "BUY" { "매수" } else { "매도" }
        );
        staged.push(json!({
            "symbol": sym,
            "side": side,
            "kind": o_kind,
            "qty": qty,
            "price_trigger": o.get("price_trigger"),
            "signal_bar_time": o.get("signal_bar_time").or_else(|| pv.get("signal_bar_time")),
            "signal_price": (cur_px * 10000.0).round() / 10000.0,
            "level": level.map(|l| (l * 10000.0).round() / 10000.0),
            "reason": o.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
            "text": o.get("text").and_then(|v| v.as_str()).unwrap_or(&default_text),
        }));
    }

    if staged.is_empty() {
        bots::log(
            state,
            bot,
            "skip",
            "[반자동] 실행 가능한 주문 수량이 없어 승인 대기를 생략했습니다",
            "info",
            None,
        )
        .await;
        bots::save(state, bot);
        return Ok(json!({ "staged": 0 }));
    }

    let app_id = Uuid::new_v4().simple().to_string()[..12].to_string();
    let created_at = now.unwrap_or_else(Utc::now).to_rfc3339();
    for item in &mut staged {
        if bar_step.is_some() && item["side"] == "BUY" {
            let expires = approval_deadline(std::slice::from_ref(item), bar_step, session_end);
            item["signal_expires_at"] = json!(expires.to_rfc3339());
        }
    }
    let proposal = json!({
        "id": app_id,
        "date": today,
        "created_at": created_at,
        "expires_at": approval_deadline(&staged, bar_step, session_end).to_rfc3339(),
        "intraday_step": bar_step,
        "reason": pv.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
        "orders": staged,
    });
    let mut summary = staged
        .iter()
        .take(3)
        .map(|x| {
            format!(
                "{} {} {}주",
                x["symbol"].as_str().unwrap_or(""),
                if x["side"].as_str() == Some("BUY") { "매수" } else { "매도" },
                x["qty"].as_i64().unwrap_or(0)
            )
        })
        .collect::<Vec<_>>()
        .join(" / ");
    if staged.len() > 3 {
        summary.push_str(&format!(" 외 {}건", staged.len() - 3));
    }
    bot["state"][&sk]["pending_approval"] = proposal;
    bots::log(
        state,
        bot,
        "approval",
        &format!("✋ [승인 대기] {summary} — 화면에서 [1클릭 승인] 시 실제 주문 전송"),
        "info",
        None,
    )
    .await;
    bots::save(state, bot);
    Ok(json!({ "staged": staged.len(), "approval_id": app_id }))
}

pub async fn approve_proposal(
    state: &AppState,
    bot: &mut Value,
    now: Option<DateTime<Utc>>,
) -> ApiResult<Value> {
    let sk = bots::state_key(bot["mode"].as_str().unwrap_or("semi")).to_string();
    let prop = bot["state"][&sk]
        .get("pending_approval")
        .filter(|v| !v.is_null())
        .cloned()
        .ok_or_else(|| ApiError::not_found("no_pending_approval", "승인 대기 중인 주문이 없습니다"))?;
    if is_expired(Some(&prop), now) {
        if let Some(obj) = bot["state"][&sk].as_object_mut() {
            obj.remove("pending_approval");
        }
        bots::save(state, bot);
        return Err(ApiError::new(
            410,
            "approval_expired",
            "주문 신호의 승인 가능 시간이 지났습니다",
        ));
    }

    // Clear proposal BEFORE sending orders so a network failure cannot double-approve
    if let Some(obj) = bot["state"][&sk].as_object_mut() {
        obj.remove("pending_approval");
    }
    bots::save(state, bot);

    let m = bot["market"].as_str().unwrap_or("KR").to_string();
    let today = prop["date"].as_str().unwrap_or("").to_string();
    let kind = bots::bot_kind(bot).to_string();
    let bot_id = bot["id"].as_str().unwrap_or("").to_string();
    let uid = bot["user_id"].as_str().unwrap_or("").to_string();
    let prop_id = prop["id"].as_str().unwrap_or("").to_string();
    let orders = prop["orders"].as_array().cloned().unwrap_or_default();

    let bar_step = intraday::strategy_step(bot);
    let session = if bar_step.is_some()
        && orders
            .iter()
            .any(|o| o["side"] == "BUY" || !o["price_trigger"].is_null())
    {
        Session::for_preview(state, bot, &today).await
    } else {
        None
    };
    let mut sent = 0usize;
    for (idx, item) in orders.iter().enumerate() {
        let sym = item["symbol"].as_str().unwrap_or("").to_string();
        let side = item["side"].as_str().unwrap_or("BUY").to_string();
        let qty = item["qty"].as_i64().unwrap_or(0);
        let sig_px = item.get("signal_price").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let o_kind = item.get("kind").and_then(|v| v.as_str()).unwrap_or("market");
        let level = item.get("level").and_then(|v| v.as_f64());
        let order_cid = cid(&bot_id, &prop_id, idx);

        let res: ApiResult<()> = async {
            let mut sig_px = sig_px;
            if let Some(step) = bar_step {
                if prop["intraday_step"].as_i64() != Some(step) {
                    return Err(ApiError::conflict(
                        "invalid_signal",
                        "이전 설정의 신호입니다. 다음 점검을 기다려 주세요",
                    ));
                }
                let market = Market::parse(&m)?;
                if side == "BUY" {
                    if let Some(reason) = protections::check_symbol_buy_allowed(
                        state,
                        bot,
                        &bot["state"][&sk],
                        &today,
                        None,
                        market,
                        &sym,
                    )
                    .await
                    {
                        return Err(ApiError::conflict("buy_blocked", reason));
                    }
                }
                let needs_price =
                    !item["price_trigger"].is_null() || (side == "BUY" && o_kind == "market");
                let quote = if needs_price {
                    Some(
                        state
                            .market_toss
                            .get_quote(state, &uid, market, &sym)
                            .await?,
                    )
                } else {
                    None
                };
                let active = session.map(|s| Session {
                    now: Utc::now().timestamp(),
                    ..s
                });
                let price = quote
                    .filter(|q| {
                        active.is_some_and(|s| {
                            if side == "BUY" {
                                item["signal_bar_time"]
                                    .as_i64()
                                    .is_some_and(|t| s.confirms_entry(q, t, step))
                            } else {
                                s.valid_quote(q)
                            }
                        })
                    })
                    .map(|q| q.price);
                if (needs_price && price.is_none())
                    || !approval_valid(item, active, step, kind == "multi_daytrade", price)
                {
                    return Err(ApiError::conflict(
                        "invalid_signal",
                        "현재 시각이나 가격이 주문 조건을 벗어났습니다",
                    ));
                }
                sig_px = price.unwrap_or(sig_px);
            }
            if let ("limit", Some(limit)) = (o_kind, level) {
                let px = round_price(&m, limit, if side == "BUY" { "down" } else { "up" });
                let payload = json!({
                    "clientOrderId": order_cid,
                    "symbol": sym,
                    "side": side,
                    "orderType": "LIMIT",
                    "timeInForce": "DAY",
                    "quantity": qty.to_string(),
                    "price": fmt_price(&m, px),
                });
                let built = json!({
                    "market": m,
                    "payload": payload,
                    "checks": intraday::order_checks(bot, qty as f64 * px),
                });
                let r = trading::submit(state, &built, &uid, &format!("bot:{bot_id}")).await?;
                bot["state"][&sk]["pending"].as_array_mut().unwrap().push(json!({
                    "kind": "order",
                    "id": r["orderId"],
                    "symbol": sym,
                    "side": side,
                    "qty": qty,
                    "date": today,
                    "synced": 0.0,
                    "signal_price": px,
                }));
            } else if let ("stop", Some(lvl)) = (o_kind, level) {
                let r = executor::send_conditional(state, bot, &side, qty, lvl, &today, &order_cid).await?;
                bot["state"][&sk]["pending"].as_array_mut().unwrap().push(json!({
                    "kind": "conditional",
                    "id": r["conditionalOrderId"],
                    "symbol": sym,
                    "side": side,
                    "qty": qty,
                    "date": today,
                    "synced": 0.0,
                    "signal_price": lvl,
                }));
            } else {
                let payload = json!({
                    "clientOrderId": order_cid,
                    "symbol": sym,
                    "side": side,
                    "orderType": "MARKET",
                    "timeInForce": "DAY",
                    "quantity": qty.to_string(),
                });
                let built = json!({
                    "market": m,
                    "payload": payload,
                    "checks": intraday::order_checks(bot, qty as f64 * sig_px.max(1.0)),
                });
                let r = trading::submit(state, &built, &uid, &format!("bot:{bot_id}")).await?;
                bot["state"][&sk]["pending"].as_array_mut().unwrap().push(json!({
                    "kind": "order",
                    "id": r["orderId"],
                    "symbol": sym,
                    "side": side,
                    "qty": qty,
                    "date": today,
                    "synced": 0.0,
                    "signal_price": sig_px,
                }));
            }
            Ok(())
        }
        .await;

        match res {
            Ok(()) => {
                sent += 1;
                bots::log(
                    state,
                    bot,
                    "order",
                    &format!(
                        "[반자동 승인 전송] {sym} {} {qty}주",
                        if side == "BUY" { "매수" } else { "매도" }
                    ),
                    "info",
                    None,
                )
                .await;
            }
            Err(e) => {
                bots::log(
                    state,
                    bot,
                    "error",
                    &format!("[반자동 승인 실패] {sym}: {}", e.message),
                    "error",
                    Some(json!({ "code": e.code })),
                )
                .await;
            }
        }
    }

    if sent > 0 {
        if kind == "rebalance" || kind == "rotation" {
            bot["state"][&sk]["last_rebalance_date"] = json!(today);
            let tw = bot["state"][&sk]
                .get("target_weights")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if let Some(rebs) = bot["state"][&sk]
                .get_mut("rebalances")
                .and_then(|v| v.as_array_mut())
            {
                rebs.push(json!({
                    "date": today,
                    "reason": prop.get("reason").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("반자동 승인 리밸런싱"),
                    "trades": sent,
                    "weights": tw,
                }));
            }
        } else if kind == "dca" {
            bot["state"][&sk]["last_dca_date"] = json!(today);
        }
    }
    bots::save(state, bot);
    Ok(json!({ "sent": sent }))
}

pub async fn skip_proposal(state: &AppState, bot: &mut Value) -> ApiResult<()> {
    let sk = bots::state_key(bot["mode"].as_str().unwrap_or("semi")).to_string();
    let removed = bot["state"][&sk]
        .as_object_mut()
        .and_then(|m| m.remove("pending_approval"))
        .is_some_and(|v| !v.is_null());
    if !removed {
        return Err(ApiError::not_found(
            "no_pending_approval",
            "건너뛸 승인 대기 주문이 없습니다",
        ));
    }
    bots::log(
        state,
        bot,
        "skip",
        "[반자동] 사용자가 오늘 승인 대기 주문을 건너뛰었습니다",
        "info",
        None,
    )
    .await;
    bots::save(state, bot);
    Ok(())
}

#[cfg(test)]
mod intraday_tests {
    use super::*;

    #[test]
    fn rolling_intraday_proposals_require_the_reviewed_id() {
        let mut bot = json!({"mode":"semi","state":{"live":{"pending_approval":{
            "id":"new-proposal","intraday_step":300
        }}}});
        for request in [
            json!({}),
            json!({"approval_id":"old"}),
            json!({"approval_id":42}),
        ] {
            assert_eq!(
                check_approval_id(&bot, &request).unwrap_err().code,
                "approval_changed"
            );
        }
        assert!(check_approval_id(&bot, &json!({"approval_id":"new-proposal"})).is_ok());
        bot["state"]["live"]["pending_approval"] = Value::Null;
        assert!(check_approval_id(&bot, &json!({"approval_id":"new-proposal"})).is_err());
    }

    #[test]
    fn intraday_buy_expires_at_the_next_bar_or_before_flattening() {
        let end = DateTime::from_timestamp(20_000, 0).unwrap();
        let buy = json!({"side":"BUY","signal_bar_time":1000});
        let late = json!({"side":"BUY","signal_bar_time":19_000});
        let sell = json!({"side":"SELL"});
        assert_eq!(
            approval_deadline(std::slice::from_ref(&buy), Some(300), end).timestamp(),
            1600
        );
        assert_eq!(
            approval_deadline(&[late], Some(300), end).timestamp(),
            19_400
        );
        assert_eq!(
            approval_deadline(std::slice::from_ref(&buy), None, end),
            end
        );
        assert_eq!(approval_deadline(&[buy, sell], Some(300), end), end);
    }

    #[test]
    fn intraday_approval_rechecks_time_price_and_exit_exemptions() {
        let mut s = Session {
            start: 1000,
            now: 1310,
            end: 20000,
        };
        let mut buy = json!({
            "side":"BUY", "kind":"market", "signal_bar_time":1000,
            "price_trigger":Trigger::AtOrAbove(10500.),
        });
        assert!(approval_valid(&buy, Some(s), 300, true, Some(10500.)));
        assert!(!approval_valid(&buy, Some(s), 300, true, Some(10499.)));
        assert!(!approval_valid(&buy, Some(s), 300, true, None));
        assert!(!approval_valid(&buy, None, 300, true, Some(10600.)));
        assert!(!approval_valid(&buy, Some(s), 300, true, Some(f64::NAN)));
        s.now = 1600;
        assert!(!approval_valid(&buy, Some(s), 300, true, Some(10600.)));
        buy["signal_bar_time"] = json!(1300);
        buy["price_trigger"] = Value::Null;
        assert!(!approval_valid(&buy, Some(s), 300, true, Some(10600.)));
        buy["kind"] = json!("stop");
        assert!(!approval_valid(&buy, Some(s), 300, false, None));
        buy["level"] = json!(10500.);
        assert!(approval_valid(&buy, Some(s), 300, false, None));

        s.now = 1010;
        let mut sell = json!({"side":"SELL","kind":"market"});
        assert!(approval_valid(&sell, Some(s), 300, true, None));
        sell["price_trigger"] = json!(Trigger::AtOrBelow(9900.));
        assert!(approval_valid(&sell, Some(s), 300, true, Some(9800.)));
        assert!(!approval_valid(&sell, Some(s), 300, true, Some(10000.)));
        sell["price_trigger"] = json!({"direction":"invalid"});
        assert!(!approval_valid(&sell, Some(s), 300, true, Some(9800.)));
    }
}
