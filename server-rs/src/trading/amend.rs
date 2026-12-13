//! Checks shared by order amendments and cancellations.
use crate::errors::{ApiError, ApiResult};
use crate::market::extras::normalize;
use crate::state::AppState;
use serde_json::{json, Value};

use super::{dispatch, orders};

fn identity(order: &Value) -> Value {
    json!([
        order["symbol"],
        order["currency"],
        order["side"],
        order["quantity"].as_f64(),
        order["price"].as_f64()
    ])
}

// A browser tab can outlive a change of broker or account. Never pass this token to a broker.
pub fn token(state: &AppState, stamp: &str, order: &Value) -> String {
    state.crypto.encrypt(
        &json!([
            "order-edit-v1",
            stamp,
            orders::kst_today(),
            order["orderId"],
            identity(order)
        ])
        .to_string(),
    )
}

pub fn verify(
    state: &AppState,
    stamp: &str,
    order_id: &str,
    body: &Value,
    current: Option<&Value>,
) -> ApiResult<()> {
    // Older clients use only the order ID. The web client always returns the list token.
    let Some(token) = body.get("edit_token") else {
        return Ok(());
    };
    let invalid = || {
        ApiError::conflict(
            "stale_order",
            "주문 내역이 바뀌었거나 이전 조회입니다. 계좌를 새로고침하세요.",
        )
    };
    let text = token
        .as_str()
        .filter(|s| s.len() <= 4096)
        .ok_or_else(invalid)?;
    let raw = state.crypto.decrypt(text).map_err(|_| invalid())?;
    let data: Value = serde_json::from_str(&raw).map_err(|_| invalid())?;
    if data[0] != "order-edit-v1" || data[2] != orders::kst_today() || data[3] != order_id {
        return Err(invalid());
    }
    if data[1] != stamp {
        return Err(dispatch::changed_account());
    }
    if current.is_some_and(|order| identity(order) != data[4]) {
        return Err(invalid());
    }
    Ok(())
}

fn unavailable() -> ApiError {
    ApiError::conflict(
        "order_not_open",
        "남은 주문 수량을 확인할 수 없습니다. 증권사 미체결 내역을 다시 확인하세요.",
    )
}

pub fn remaining(order: &Value) -> ApiResult<i64> {
    let status = order["status"].as_str().unwrap_or_default();
    if !matches!(
        status,
        "PENDING" | "OPEN" | "ACCEPTED" | "PARTIAL" | "PARTIAL_FILLED" | "PARTIALLY_FILLED"
    ) {
        return Err(unavailable());
    }
    let total = orders::valid_quantity(order["quantity"].as_f64().ok_or_else(unavailable)?)?;
    let mut filled = None;
    for v in [
        &order["execution"]["filledQuantity"],
        &order["filledQuantity"],
    ] {
        if v.is_null() {
            continue;
        }
        let n = v
            .as_f64()
            .filter(|q| q.is_finite() && *q >= 0.0 && q.fract() == 0.0 && *q < total as f64)
            .ok_or_else(unavailable)? as i64;
        if filled.is_some_and(|other| other != n) {
            return Err(unavailable());
        }
        filled = Some(n);
    }
    if status.starts_with("PARTIAL") && filled.unwrap_or(0) == 0 {
        return Err(unavailable());
    }
    Ok(total - filled.unwrap_or(0))
}

pub fn receipt(response: Option<Value>) -> ApiResult<Value> {
    let Some(row) = response.filter(|row| {
        row["orderId"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
    }) else {
        return Err(ApiError::conflict(
            "order_unconfirmed",
            "주문 변경의 접수 번호가 없습니다. 다시 요청하기 전에 증권사 내역을 확인하세요.",
        ));
    };
    if matches!(
        row["status"].as_str(),
        Some("REJECTED" | "CANCEL_REJECTED" | "REPLACE_REJECTED")
    ) {
        return Err(ApiError::conflict(
            "order_rejected",
            "증권사가 주문 변경을 거절했습니다. 미체결 내역을 확인하세요.",
        ));
    }
    Ok(normalize(row, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_tokens_are_scoped_to_the_account_and_original_order() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::new(crate::config::Config::test_default(
            dir.path().to_path_buf(),
        ))
        .unwrap();
        let mut order = json!({"orderId":"001", "symbol":"005930","side":"BUY","quantity":2,"price":70000,"currency":"KRW"});
        let body = json!({"edit_token":token(&state, "one", &order)});
        verify(&state, "one", "001", &body, Some(&order)).unwrap();
        assert_eq!(
            verify(&state, "two", "001", &body, None).unwrap_err().code,
            "account_changed"
        );
        assert!(verify(&state, "one", "002", &body, None).is_err());
        order["symbol"] = json!("000660");
        assert!(verify(&state, "one", "001", &body, Some(&order)).is_err());
    }

    #[test]
    fn partial_fills_must_be_consistent_whole_shares_before_an_edit() {
        let mut order =
            json!({"quantity":5,"status":"PARTIAL_FILLED","execution":{"filledQuantity":2}});
        assert_eq!(remaining(&order).unwrap(), 3);
        for bad in [json!(-1), json!(1), json!(2.5), json!(5), json!("")] {
            order["filledQuantity"] = bad;
            assert!(remaining(&order).is_err());
        }
        order["filledQuantity"] = Value::Null;
        order["execution"] = Value::Null;
        assert!(remaining(&order).is_err());
        for status in [
            "FILLED",
            "PENDING_CANCEL",
            "REPLACED",
            "REJECTED",
            "UNKNOWN",
            "CANCELED",
        ] {
            order["status"] = json!(status);
            assert!(remaining(&order).is_err());
        }
        order["status"] = json!("PENDING");
        assert_eq!(remaining(&order).unwrap(), 5);
    }

    #[test]
    fn never_infer_a_receipt_from_an_empty_response_or_rejection() {
        for bad in [
            None,
            Some(json!({})),
            Some(json!({"orderId":" "})),
            Some(json!({"orderId":"x","status":"CANCEL_REJECTED"})),
        ] {
            assert!(receipt(bad).is_err());
        }
        assert_eq!(
            receipt(Some(json!({"orderId":"000012"}))).unwrap()["orderId"],
            "000012"
        );
    }
}
