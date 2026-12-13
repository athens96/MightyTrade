use chrono::{DateTime, Duration, FixedOffset, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

use super::{
    amend,
    dispatch::{self, Kind},
};
use crate::account::toss_account::{account_client, HIGH_VALUE_KRW};
use crate::auth::otp;
use crate::errors::{ApiError, ApiResult};
use crate::integrations::broker::BrokerClient;
use crate::market::extras::{market_status, normalize};
use crate::market::models::Market;
use crate::state::AppState;
use crate::trading::ticks::{fmt_price, round_price};
use crate::users::repository as users;

static ORDER_ID_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z0-9\-_=+/]{1,128}$").unwrap());

pub fn kst_today() -> String {
    let kst = FixedOffset::east_opt(9 * 3600).unwrap();
    Utc::now().with_timezone(&kst).date_naive().to_string()
}

pub fn today_order_count(state: &AppState, uid: &str) -> usize {
    state
        .store
        .order_count(uid, &kst_today())
        .unwrap_or(state.config.trading_max_orders_per_day)
}

pub fn trading_status(state: &AppState, user: &Value) -> Value {
    let until = user.get("trading_unlocked_until").and_then(|v| v.as_str());
    let unlocked = until
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc) > Utc::now())
        .unwrap_or(false);
    let uid = user["id"].as_str().unwrap_or("");
    let cfg = &state.config;
    json!({
        "unlocked": unlocked,
        "unlocked_until": if unlocked { until } else { None },
        "today_orders": today_order_count(state, uid),
        "limits": {
            "max_orders_per_day": cfg.trading_max_orders_per_day,
            "max_order_krw": cfg.trading_max_order_krw,
            "max_order_usd": cfg.trading_max_order_usd,
            "unlock_minutes": cfg.trading_unlock_min,
        },
    })
}

pub fn unlock(state: &AppState, user: &Value, code: &str) -> ApiResult<Value> {
    let verified = otp::verify(state, user, code)?;
    let until = (Utc::now() + Duration::minutes(state.config.trading_unlock_min)).to_rfc3339();
    let uid = verified["id"].as_str().unwrap_or("");
    let updated = users::update_user(state, uid, json!({ "trading_unlocked_until": until }))?;
    Ok(trading_status(state, &updated))
}

pub fn lock(state: &AppState, user: &Value) -> ApiResult<Value> {
    let uid = user["id"].as_str().unwrap_or("");
    let updated = users::update_user(state, uid, json!({ "trading_unlocked_until": Value::Null }))?;
    Ok(trading_status(state, &updated))
}

pub fn require_unlocked(state: &AppState, user: &Value) -> ApiResult<()> {
    let unlocked = trading_status(state, user)
        .get("unlocked")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !unlocked {
        return Err(ApiError::forbidden(
            "trading_locked",
            "거래가 잠겨 있습니다. OTP로 잠금을 해제하세요",
        ));
    }
    Ok(())
}

pub fn check_order_value(state: &AppState, market: Market, value: f64) -> ApiResult<()> {
    let cap = match market {
        Market::KR => state.config.trading_max_order_krw,
        Market::US => state.config.trading_max_order_usd,
    };
    if !value.is_finite() || !cap.is_finite() || cap <= 0.0 || value <= 0.0 {
        return Err(ApiError::bad_request(
            "invalid_order_value",
            "주문 금액 또는 한도를 확인할 수 없습니다.",
        ));
    }
    if value > cap {
        let unit = if market == Market::KR {
            "원"
        } else {
            "달러"
        };
        return Err(ApiError::bad_request(
            "order_value_limit",
            format!("주문 1건 한도({cap:.0}{unit})를 넘습니다"),
        ));
    }
    Ok(())
}

pub(super) fn daily_limit_error(state: &AppState) -> ApiError {
    ApiError::too_many_requests(
        "daily_order_limit",
        format!(
            "오늘 주문 한도({}건)에 도달했습니다",
            state.config.trading_max_orders_per_day
        ),
    )
}

pub fn check_limits(state: &AppState, uid: &str, market: Market, value: f64) -> ApiResult<()> {
    if today_order_count(state, uid) >= state.config.trading_max_orders_per_day {
        return Err(daily_limit_error(state));
    }
    check_order_value(state, market, value)
}

fn parse_pos_num(v: Option<&Value>, name: &str) -> ApiResult<f64> {
    let f = v
        .and_then(|x| {
            x.as_f64()
                .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
        })
        .ok_or_else(|| {
            ApiError::bad_request("invalid_number", format!("{name}: 숫자를 입력하세요"))
        })?;
    if !f.is_finite() || f <= 0.0 {
        return Err(ApiError::bad_request(
            "invalid_number",
            format!("{name}: 0보다 커야 합니다"),
        ));
    }
    Ok(f)
}

pub(crate) fn valid_quantity(qty: f64) -> ApiResult<i64> {
    if !qty.is_finite() || !(1.0..=9_007_199_254_740_991.0).contains(&qty) || qty.fract() != 0.0 {
        return Err(ApiError::bad_request(
            "invalid_quantity",
            "수량은 1주 이상의 정수여야 합니다.",
        ));
    }
    Ok(qty as i64)
}

pub(crate) async fn reference_price(
    client: &BrokerClient,
    market: Market,
    symbol: &str,
) -> ApiResult<f64> {
    let params = HashMap::from([("symbols".to_owned(), symbol.to_owned())]);
    let data = client
        .request("GET", "/api/v1/prices", Some(&params), None, None)
        .await?;
    let rows = data
        .as_ref()
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let missing = || {
        ApiError::bad_request(
            "invalid_reference_price",
            "주문 종목의 현재가와 통화를 확인할 수 없습니다.",
        )
    };
    let [row] = rows else {
        return Err(missing());
    };
    if row["symbol"] != symbol || !market.accepts_record(row, symbol) {
        return Err(missing());
    }
    parse_pos_num(row.get("lastPrice"), "현재가").map_err(|_| missing())
}

pub async fn build_order(state: &AppState, uid: &str, body: &Value) -> ApiResult<Value> {
    let market = Market::parse(body.get("market").and_then(|v| v.as_str()).unwrap_or(""))?;
    let m = market.as_str();
    let symbol = body
        .get("symbol")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_uppercase();
    if !market.validate_symbol(&symbol) {
        return Err(ApiError::code_only(400, "invalid_symbol"));
    }
    let side = body
        .get("side")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_uppercase();
    if side != "BUY" && side != "SELL" {
        return Err(ApiError::code_only(400, "invalid_side"));
    }
    let order_type = body
        .get("order_type")
        .and_then(|v| v.as_str())
        .unwrap_or("LIMIT")
        .to_uppercase();
    if order_type != "LIMIT" && order_type != "MARKET" {
        return Err(ApiError::code_only(400, "invalid_order_type"));
    }
    let tif = body
        .get("time_in_force")
        .and_then(|v| v.as_str())
        .unwrap_or("DAY")
        .to_uppercase();
    if !matches!(tif.as_str(), "DAY" | "OPG" | "CLS")
        || (tif == "OPG" && m != "KR")
        || (tif == "CLS" && (m != "US" || order_type != "LIMIT"))
    {
        return Err(ApiError::bad_request(
            "invalid_time_in_force",
            "OPG(시가 단일가)는 국내, CLS(종가)는 미국 지정가만 가능합니다",
        ));
    }

    let qty = valid_quantity(parse_pos_num(body.get("quantity"), "수량")?)?;

    let price = if order_type == "LIMIT" {
        let raw = parse_pos_num(body.get("price"), "가격")?;
        Some(round_price(
            m,
            raw,
            if side == "BUY" { "down" } else { "up" },
        ))
    } else {
        None
    };

    let (client, seq) = account_client(state, uid)?;
    if client.is_kiwoom() {
        dispatch::check_kiwoom_route(market, &symbol, &tif)?;
    }
    let current = reference_price(&client, market, &symbol).await?;
    let est_price = price.unwrap_or(current);
    let value = (qty as f64) * est_price;
    check_order_value(state, market, value)?;
    let mut problems: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    if market == Market::KR {
        if let Some(px) = price {
            let mut pl = HashMap::new();
            pl.insert("symbol".to_string(), symbol.clone());
            let lim = normalize(
                client
                    .request("GET", "/api/v1/price-limits", Some(&pl), None, None)
                    .await?
                    .unwrap_or_else(|| json!({})),
                "",
            );
            let up = lim.get("upperLimitPrice").and_then(|v| v.as_f64());
            let lo = lim.get("lowerLimitPrice").and_then(|v| v.as_f64());
            if up.is_some_and(|u| px > u) || lo.is_some_and(|l| px < l) {
                problems.push(format!(
                    "가격이 오늘 상·하한가({:.0} ~ {:.0}) 밖입니다",
                    lo.unwrap_or(0.0),
                    up.unwrap_or(0.0)
                ));
            }
        }
    }

    let currency = if market == Market::KR { "KRW" } else { "USD" };
    if side == "BUY" {
        let mut pc = HashMap::new();
        pc.insert("currency".to_string(), currency.to_string());
        let bp = normalize(
            client
                .request("GET", "/api/v1/buying-power", Some(&pc), None, Some(seq))
                .await?
                .unwrap_or_else(|| json!({})),
            "",
        );
        let cash = bp
            .get("cashBuyingPower")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        if !cash.is_finite() || value > cash {
            problems.push(format!(
                "매수 가능 금액({cash:.2} {currency})이 부족합니다 (필요 약 {value:.2})"
            ));
        }
        if order_type == "MARKET" {
            warnings.push("시장가 매수는 체결 가격이 현재가와 다를 수 있습니다".to_string());
        }
    } else {
        let mut ps = HashMap::new();
        ps.insert("symbol".to_string(), symbol.clone());
        let sellable = client
            .request(
                "GET",
                "/api/v1/sellable-quantity",
                Some(&ps),
                None,
                Some(seq),
            )
            .await?
            .and_then(|v| v.get("sellableQuantity").cloned())
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .unwrap_or(0.0);
        if !sellable.is_finite() || (qty as f64) > sellable {
            problems.push(format!("매도 가능 수량({sellable}주)보다 많습니다"));
        }
    }

    if let Some(px) = price {
        if current > 0.0 && (px / current - 1.0).abs() > 0.1 {
            warnings.push(format!(
                "주문가가 현재가와 {:.1}% 차이 납니다",
                (px / current - 1.0).abs() * 100.0
            ));
        }
    }

    let session_status = match market_status(state, uid, m).await {
        Ok(st) => {
            if !st.get("open").and_then(|v| v.as_bool()).unwrap_or(false) {
                let lbl = st
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("장 마감");
                warnings.push(format!(
                    "현재 {lbl} — 주문이 거부되거나 다음 거래 시간에 처리될 수 있습니다"
                ));
            }
            st
        }
        Err(_) => Value::Null,
    };

    if !problems.is_empty() {
        return Err(ApiError::bad_request("order_invalid", problems.join(" / ")));
    }

    let high_value = market == Market::KR && value >= HIGH_VALUE_KRW;
    let confirm_hv = body
        .get("confirm_high_value")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if high_value && !confirm_hv {
        return Err(ApiError::bad_request(
            "confirm_high_value_required",
            "1억 원 이상 주문입니다. 고액 주문 확인에 체크하세요",
        ));
    }

    let mut payload = json!({
        "clientOrderId": Uuid::new_v4().simple().to_string(),
        "symbol": symbol,
        "side": side,
        "orderType": order_type,
        "timeInForce": tif,
        "quantity": qty.to_string(),
    });
    if let Some(px) = price {
        payload
            .as_object_mut()
            .unwrap()
            .insert("price".to_string(), json!(fmt_price(m, px)));
    }
    if high_value {
        payload
            .as_object_mut()
            .unwrap()
            .insert("confirmHighValueOrder".to_string(), json!(true));
    }

    Ok(json!({
        "market": m,
        "destination": client.order_destination(),
        "payload": payload,
        "checks": {
            "current_price": current,
            "price": price,
            "estimated_value": value,
            "currency": currency,
            "session": session_status,
        },
        "warnings": warnings,
    }))
}

pub async fn submit(state: &AppState, built: &Value, uid: &str, source: &str) -> ApiResult<Value> {
    dispatch::send(state, uid, source, Kind::Order, built, None).await
}

pub async fn list_orders(
    state: &AppState,
    uid: &str,
    status: &str,
    symbol: Option<&str>,
) -> ApiResult<Value> {
    let account = dispatch::account_stamp(state, uid);
    let (client, seq) = account_client(state, uid)?;
    let mut warnings = Vec::<String>::new();
    let mut params = HashMap::new();
    params.insert("status".to_string(), status.to_string());
    params.insert("limit".to_string(), "100".to_string());
    if let Some(s) = symbol {
        params.insert("symbol".to_string(), s.to_string());
    }
    if status == "CLOSED" {
        let kst = FixedOffset::east_opt(9 * 3600).unwrap();
        let from_date =
            (Utc::now().with_timezone(&kst).date_naive() - Duration::days(30)).to_string();
        params.insert("from".to_string(), from_date);
    }

    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for page in 0..5 {
        if let Some(ref c) = cursor {
            params.insert("cursor".to_string(), c.clone());
        }
        let r = client
            .request("GET", "/api/v1/orders", Some(&params), None, Some(seq))
            .await?
            .unwrap_or_else(|| json!({}));
        let rows = r["orders"].as_array().ok_or_else(|| {
            ApiError::bad_gateway(
                "invalid_order_list",
                "증권사 주문 목록을 확인할 수 없습니다. 잠시 뒤 다시 조회하세요.",
            )
        })?;
        if let Some(notes) = r["warnings"].as_array().filter(|_| client.is_kiwoom()) {
            warnings.extend(notes.iter().filter_map(|v| v.as_str().map(str::to_owned)));
        }
        for row in rows {
            let mut row = normalize(row.clone(), "orders");
            if !row.is_object() {
                return Err(ApiError::bad_gateway(
                    "invalid_order_list",
                    "주문 내역을 읽을 수 없습니다.",
                ));
            }
            row["destination"] = json!(client.order_destination());
            if status == "OPEN"
                && row["orderId"]
                    .as_str()
                    .is_some_and(|id| ORDER_ID_RE.is_match(id))
            {
                row["edit_token"] = json!(amend::token(state, &account, &row));
            }
            out.push(row);
        }
        cursor = r
            .get("nextCursor")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let has_next = r.get("hasNext").and_then(|v| v.as_bool()).unwrap_or(false);
        if !has_next {
            break;
        }
        if cursor.is_none() || page == 4 {
            warnings.push(
                "표시한 주문 외에 추가 내역이 있습니다. 증권사 내역을 함께 확인하세요.".into(),
            );
            break;
        }
    }
    if account != dispatch::account_stamp(state, uid) {
        return Err(dispatch::changed_account());
    }
    Ok(json!({"items":out, "warnings":warnings}))
}

fn check_order_id(order_id: &str) -> ApiResult<()> {
    if !ORDER_ID_RE.is_match(order_id) {
        return Err(ApiError::code_only(400, "invalid_order_id"));
    }
    Ok(())
}

pub async fn get_order(state: &AppState, uid: &str, order_id: &str) -> ApiResult<Value> {
    check_order_id(order_id)?;
    let (client, seq) = account_client(state, uid)?;
    Ok(normalize(
        client
            .request(
                "GET",
                &format!("/api/v1/orders/{order_id}"),
                None,
                None,
                Some(seq),
            )
            .await?
            .unwrap_or_else(|| json!({})),
        "",
    ))
}

pub async fn cancel(state: &AppState, uid: &str, order_id: &str, body: &Value) -> ApiResult<Value> {
    check_order_id(order_id)?;
    let account = dispatch::account_stamp(state, uid);
    let (client, seq) = account_client(state, uid)?;
    amend::verify(state, &account, order_id, body, None)?;
    if dispatch::account_stamp(state, uid) != account {
        return Err(dispatch::changed_account());
    }
    amend::receipt(
        client
            .request(
                "POST",
                &format!("/api/v1/orders/{order_id}/cancel"),
                None,
                Some(&json!({})),
                Some(seq),
            )
            .await?,
    )
}

pub async fn modify(state: &AppState, uid: &str, order_id: &str, body: &Value) -> ApiResult<Value> {
    check_order_id(order_id)?;
    let account = dispatch::account_stamp(state, uid);
    let current = get_order(state, uid, order_id).await?;
    let invalid = || {
        ApiError::bad_request(
            "invalid_original_order",
            "원주문의 종목, 통화 또는 수량을 확인할 수 없습니다.",
        )
    };
    let m = match current["currency"].as_str() {
        Some("KRW") => "KR",
        Some("USD") => "US",
        _ => return Err(invalid()),
    };
    let market = Market::parse(m)?;
    let symbol = current["symbol"]
        .as_str()
        .filter(|s| market.validate_symbol(s))
        .ok_or_else(invalid)?;
    if current["orderId"] != order_id || !matches!(current["side"].as_str(), Some("BUY" | "SELL")) {
        return Err(invalid());
    }
    amend::verify(state, &account, order_id, body, Some(&current))?;
    let remaining = amend::remaining(&current)?;
    let order_type = body
        .get("order_type")
        .and_then(|v| v.as_str())
        .or_else(|| current.get("orderType").and_then(|v| v.as_str()))
        .unwrap_or("LIMIT")
        .to_uppercase();
    if order_type != "LIMIT" && order_type != "MARKET" {
        return Err(ApiError::code_only(400, "invalid_order_type"));
    }

    let mut payload = json!({ "orderType": order_type });
    let mut price: Option<f64> = None;
    if order_type == "LIMIT" {
        let px = round_price(m, parse_pos_num(body.get("price"), "가격")?, "nearest");
        price = Some(px);
        payload
            .as_object_mut()
            .unwrap()
            .insert("price".to_string(), json!(fmt_price(m, px)));
    }
    let mut qty = remaining;
    if let Some(raw) = body.get("quantity") {
        let requested = valid_quantity(parse_pos_num(Some(raw), "수량")?)?;
        if requested > remaining || (market == Market::US && requested != remaining) {
            return Err(ApiError::bad_request(
                "invalid_amend_quantity",
                "남은 수량을 초과하거나 변경할 수 없는 수량입니다.",
            ));
        }
        qty = requested;
    }
    if market == Market::KR {
        payload["quantity"] = json!(qty.to_string());
    }
    let (client, seq) = account_client(state, uid)?;
    if client.is_kiwoom() && order_type != "LIMIT" {
        return Err(ApiError::bad_request(
            "invalid_order_type",
            "키움 주문은 지정가로만 정정할 수 있습니다.",
        ));
    }
    if market == Market::KR {
        if let Some(px) = price {
            let mut pl = HashMap::new();
            pl.insert("symbol".to_string(), symbol.to_owned());
            let lim = normalize(
                client
                    .request("GET", "/api/v1/price-limits", Some(&pl), None, None)
                    .await?
                    .unwrap_or_else(|| json!({})),
                "",
            );
            let up = lim.get("upperLimitPrice").and_then(|v| v.as_f64());
            let lo = lim.get("lowerLimitPrice").and_then(|v| v.as_f64());
            if up.is_some_and(|u| px > u) || lo.is_some_and(|l| px < l) {
                return Err(ApiError::bad_request(
                    "order_invalid",
                    format!(
                        "가격이 오늘 상·하한가({:.0} ~ {:.0}) 밖입니다",
                        lo.unwrap_or(0.0),
                        up.unwrap_or(0.0)
                    ),
                ));
            }
        }
    }

    let est_price = match price {
        Some(px) => px,
        None => reference_price(&client, market, symbol).await?,
    };
    let estimated = qty as f64 * est_price;
    check_order_value(state, market, estimated)?;
    if market == Market::KR && estimated >= HIGH_VALUE_KRW && body["confirm_high_value"] != true {
        return Err(ApiError::bad_request(
            "confirm_high_value_required",
            "1억 원 이상 주문의 정정 금액을 확인하세요.",
        ));
    }
    if dispatch::account_stamp(state, uid) != account {
        return Err(dispatch::changed_account());
    }
    let user =
        users::get_user(state, uid).ok_or_else(|| ApiError::code_only(403, "trading_locked"))?;
    require_unlocked(state, &user)?;

    amend::receipt(
        client
            .request(
                "POST",
                &format!("/api/v1/orders/{order_id}/modify"),
                None,
                Some(&payload),
                Some(seq),
            )
            .await?,
    )
}
