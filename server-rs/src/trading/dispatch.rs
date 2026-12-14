//! Broker submission and the durable, account-scoped daily quota.
use crate::account::toss_account::account_client;
use crate::errors::{ApiError, ApiResult};
use crate::market::{extras::normalize, models::Market};
use crate::state::AppState;
use crate::storage::OrderReservation;
use crate::users::{credentials, repository as users};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::orders;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Order,
    Conditional,
    Oco,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Order => "order",
            Self::Conditional => "conditional_single",
            Self::Oco => "conditional_oco",
        }
    }

    fn endpoint(self) -> &'static str {
        if self == Self::Order {
            "/api/v1/orders"
        } else {
            "/api/v1/conditional-orders"
        }
    }

    fn result_key(self) -> &'static str {
        if self == Self::Order {
            "orderId"
        } else {
            "conditionalOrderId"
        }
    }
}

/// Changes if the active broker, account, or credentials change. Never expose credential data.
pub fn account_stamp(state: &AppState, uid: &str) -> String {
    let name = credentials::active_broker(state, uid).as_str();
    let record = state
        .store
        .get(credentials::CREDENTIALS, uid)
        .unwrap_or(Value::Null);
    let material = json!([uid, name, record[name]]);
    format!("{:x}", Sha256::digest(material.to_string()))
}

pub fn changed_account() -> ApiError {
    ApiError::conflict(
        "account_changed",
        "거래 계좌가 변경되었습니다. 새 계좌에서 다시 확인하세요.",
    )
}

fn invalid() -> ApiError {
    ApiError::bad_request(
        "order_invalid",
        "종목, 수량, 가격 또는 주문 식별자를 확인할 수 없습니다.",
    )
}

fn positive(v: &Value) -> ApiResult<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|f: &f64| f.is_finite() && *f > 0.0)
        .ok_or_else(invalid)
}

fn amount(market: Market, kind: Kind, built: &Value) -> ApiResult<f64> {
    let payload = &built["payload"];
    if !market.validate_symbol(payload["symbol"].as_str().unwrap_or("")) {
        return Err(invalid());
    }
    let qty = positive(&payload["quantity"])?;
    if qty.fract() != 0.0 || qty > 9_007_199_254_740_991.0 {
        return Err(invalid());
    }
    let checks = &built["checks"];
    let estimated = positive(if kind == Kind::Oco {
        &checks["order_value"]
    } else {
        &checks["estimated_value"]
    })?;
    let mut value = estimated;
    match kind {
        Kind::Order => {
            if !matches!(payload["side"].as_str(), Some("BUY" | "SELL")) {
                return Err(invalid());
            }
            match payload["orderType"].as_str() {
                Some("MARKET") => (),
                Some("LIMIT") => value = value.max(qty * positive(&payload["price"])?),
                _ => return Err(invalid()),
            }
        }
        Kind::Conditional | Kind::Oco => {
            let legs: &[&str] = if kind == Kind::Oco {
                &["first", "second"]
            } else {
                &["first"]
            };
            for &key in legs {
                let leg = &payload[key];
                if !matches!(leg["orderSide"].as_str(), Some("BUY" | "SELL")) {
                    return Err(invalid());
                }
                value = value.max(qty * positive(&leg["triggerPrice"])?);
                if kind == Kind::Oco {
                    value = value.max(qty * positive(&leg["orderPrice"])?);
                }
            }
        }
    }
    Ok(value)
}

fn unknown() -> ApiError {
    ApiError::conflict("order_unconfirmed", "증권사 접수 여부가 확인되지 않았습니다. 재주문 전에 계좌의 미체결·체결 내역과 예약 주문을 확인하세요.")
}

fn duplicate(previous: &Value, intent: &Value) -> ApiError {
    let same = ["user_id", "kind", "market", "source", "payload"]
        .iter()
        .all(|&k| previous[k] == intent[k]);
    if !same {
        return ApiError::conflict(
            "order_id_conflict",
            "이미 사용한 식별자입니다. 기존 주문 내역을 확인하세요.",
        );
    }
    match previous["submission"].as_str() {
        Some("pending" | "unconfirmed") => unknown(),
        Some("rejected") => ApiError::conflict(
            "order_rejected",
            "거절된 주문입니다. 조건을 다시 확인하세요.",
        ),
        _ => ApiError::conflict(
            "order_already_submitted",
            "이미 접수한 주문입니다. 계좌에서 주문 내역을 확인하세요.",
        ),
    }
}

fn confirmed(kind: Kind, result: &Value, cid: &str) -> bool {
    let has_id = result[kind.result_key()]
        .as_str()
        .is_some_and(|id| !id.trim().is_empty());
    let same_id = result["clientOrderId"].is_null() || result["clientOrderId"] == cid;
    has_id && same_id
}

/// The broker adapter can only route six numeric digits to the KR order API.
/// Mixed domestic codes are supported for data, never inferred as US orders.
pub(crate) fn check_kiwoom_route(market: Market, symbol: &str, tif: &str) -> ApiResult<()> {
    if (market == Market::KR) != crate::integrations::kiwoom::is_kr_symbol(symbol) {
        return Err(ApiError::bad_request(
            "unsupported_order_symbol",
            "키움 국내 주문은 숫자 6자리 종목만 지원합니다. 이 종목은 시세만 조회할 수 있습니다.",
        ));
    }
    if !matches!((market, tif), (_, "DAY") | (Market::US, "CLS")) {
        return Err(ApiError::bad_request(
            "invalid_time_in_force",
            "키움에서 이 주문 시간 조건을 지원하지 않습니다.",
        ));
    }
    Ok(())
}

pub async fn send(
    state: &AppState,
    uid: &str,
    source: &str,
    kind: Kind,
    built: &Value,
    expected_account: Option<&str>,
) -> ApiResult<Value> {
    let market = Market::parse(built["market"].as_str().unwrap_or(""))?;
    let value = amount(market, kind, built)?;
    orders::check_order_value(state, market, value)?;
    let payload = &built["payload"];
    let cid = payload["clientOrderId"]
        .as_str()
        .filter(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(invalid)?;
    let (client, seq) = account_client(state, uid)?;
    if client.is_kiwoom() {
        if kind != Kind::Order {
            return Err(ApiError::not_implemented(
                "kiwoom_oco_unsupported",
                "키움 연동에서는 예약 주문을 지원하지 않습니다.",
            ));
        }
        check_kiwoom_route(
            market,
            payload["symbol"].as_str().unwrap_or(""),
            payload["timeInForce"].as_str().unwrap_or("DAY"),
        )?;
    }
    if expected_account.is_some_and(|stamp| stamp != account_stamp(state, uid))
        || built
            .get("destination")
            .is_some_and(|route| route != client.order_destination())
    {
        return Err(changed_account());
    }
    if source == "manual" {
        let user = users::get_user(state, uid)
            .ok_or_else(|| ApiError::code_only(403, "trading_locked"))?;
        orders::require_unlocked(state, &user)?;
    }
    let side = if kind == Kind::Order {
        &payload["side"]
    } else {
        &payload["first"]["orderSide"]
    };
    let mut record = json!({
        "id":cid, "user_id":uid, "kind":kind.name(), "source":source, "broker":client.kind().as_str(),
        "destination":client.order_destination(),
        "market":market.as_str(), "symbol":payload["symbol"], "side":side, "payload":payload,
        "date":orders::kst_today(), "created_at":users::now_iso(), "submission":"pending",
        "estimated_value":value,
    });
    // A polling bot may issue a different clientOrderId on the next tick. Reserve
    // the entry scope atomically with the ID, even across a restart or a second worker.
    // The scope spans a market session (including US trades across midnight in Korea).
    if side == "BUY" && source.starts_with("bot:") && built["checks"]["intraday"] == true {
        let session_date = market.local_date(chrono::Utc::now());
        let scope = json!([
            uid,
            source,
            market.as_str(),
            session_date,
            payload["symbol"]
        ]);
        record["entry_guard"] = json!(format!(
            "{:x}",
            Sha256::digest(scope.to_string().as_bytes())
        ));
    }
    let limit = state.config.trading_max_orders_per_day;
    match state.store.reserve_order(&record, limit) {
        Ok(OrderReservation::Reserved) => (),
        Ok(OrderReservation::UnresolvedEntry) => return Err(unknown()),
        Ok(OrderReservation::DailyLimit) => return Err(orders::daily_limit_error(state)),
        Ok(OrderReservation::Existing(prior)) => return Err(duplicate(&prior, &record)),
        Err(_) => {
            return Err(ApiError::internal(
                "order_storage_unavailable",
                "주문 기록을 확인할 수 없어 전송하지 않았습니다.",
            ))
        }
    }
    // The local reservation survives cancellation, a transport timeout or process restart.
    // No database or file lock spans the network request.
    let response = client
        .request("POST", kind.endpoint(), None, Some(payload), Some(seq))
        .await;
    let outcome = match response {
        Ok(Some(value)) if confirmed(kind, &value, cid) && value["status"] != "REJECTED" => {
            let result = normalize(value, "");
            record["submission"] = json!("accepted");
            record["result"] = result.clone();
            Ok(result)
        }
        Ok(Some(value))
            if value["status"] == "REJECTED"
                && (value["clientOrderId"].is_null() || value["clientOrderId"] == cid) =>
        {
            record["submission"] = json!("rejected");
            Err(ApiError::bad_request(
                "order_rejected",
                "증권사에서 주문을 거절했습니다.",
            ))
        }
        Err(err) if matches!(err.status.as_u16(), 400 | 401 | 403 | 404 | 422 | 429) => {
            record["submission"] = json!("rejected");
            Err(err)
        }
        _ => {
            record["submission"] = json!("unconfirmed");
            Err(unknown())
        }
    };
    record["updated_at"] = json!(users::now_iso());
    state.store.settle_order(&record).map_err(|_| unknown())?;
    outcome
}
/// This is the local dispatch journal. Broker execution status must be read separately.
pub fn receipts(state: &AppState, uid: &str) -> ApiResult<Vec<Value>> {
    let rows = state.store.recent_orders(uid, 100).map_err(|_| {
        ApiError::internal(
            "order_storage_unavailable",
            "주문 전송 기록을 읽을 수 없습니다.",
        )
    })?;
    Ok(rows.iter().filter(|r| r["user_id"] == uid).map(|r| {
        let payload = &r["payload"];
        let result = &r["result"];
        let regular = r["kind"] == "order";
        let key = if regular { "orderId" } else { "conditionalOrderId" };
        let source = if r["source"].as_str().is_some_and(|s| s.starts_with("bot:")) { "bot" } else { "manual" };
        let status = match r["submission"].as_str() {
            Some("accepted") => "accepted",
            Some("rejected") => "rejected",
            Some("pending") => {
                let recent = r["created_at"].as_str()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .is_some_and(|t| (0..120).contains(&(chrono::Utc::now().timestamp() - t.timestamp())));
                if recent { "pending" } else { "unconfirmed" }
            }
            None => "legacy",
            _ => "unconfirmed",
        };
        let quantity = payload["quantity"].as_u64().or_else(|| payload["quantity"].as_str()?.parse().ok());
        json!({
            "created_at":r["created_at"], "status":status, "source":source,
            "side":r["side"], "symbol":r["symbol"], "market":r["market"],
            "kind":r["kind"], "broker":r["broker"], "destination":r["destination"].as_str(),
            "broker_order_id":result[key].as_str(),
            "quantity":quantity, "order_type":payload["orderType"], "estimated_value":r["estimated_value"].as_f64(),
        })
    }).collect())
}
