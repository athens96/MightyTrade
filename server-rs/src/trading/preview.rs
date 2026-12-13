//! A short-lived, authenticated copy of the broker payload that was actually shown.
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::dispatch::{self, Kind};
use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;

const LIFETIME_SECONDS: i64 = 120;

#[derive(Serialize, Deserialize)]
struct Preview {
    purpose: String,
    uid: String,
    account: String,
    market: String,
    payload: Value,
    expires: i64,
}

fn mismatch() -> ApiError {
    ApiError::conflict(
        "order_preview_changed",
        "주문 미리보기와 요청이 다릅니다. 주문 조건을 다시 확인하세요.",
    )
}

fn fingerprint(key: &Value, uid: &str, kind: Kind) -> ApiResult<String> {
    let key = key
        .as_str()
        .filter(|key| {
            (8..=64).contains(&key.len())
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .ok_or_else(|| {
            ApiError::bad_request("invalid_client_order_id", "주문 식별자 형식을 확인하세요.")
        })?;
    let hash = Sha256::digest(json!(["manual-intent", uid, kind.name(), key]).to_string());
    Ok(format!("{hash:x}")[..32].to_owned())
}

pub fn prepare(
    state: &AppState,
    uid: &str,
    kind: Kind,
    account: &str,
    body: &Value,
    built: &mut Value,
) -> ApiResult<bool> {
    if account != dispatch::account_stamp(state, uid) {
        return Err(dispatch::changed_account());
    }
    let dry = body.get("dry_run").and_then(Value::as_bool) != Some(false);
    let purpose = format!("order-preview-v1:{}", kind.name());
    let now = Utc::now().timestamp();
    let key = body
        .get("client_order_id")
        .or_else(|| body.get("clientOrderId"));
    if let Some(key) = key {
        built["payload"]["clientOrderId"] = json!(fingerprint(key, uid, kind)?);
    }
    if dry {
        let preview = Preview {
            purpose,
            uid: uid.to_owned(),
            account: account.to_owned(),
            market: built["market"].as_str().ok_or_else(mismatch)?.to_owned(),
            payload: built["payload"].clone(),
            expires: now + LIFETIME_SECONDS,
        };
        let raw = serde_json::to_string(&preview).map_err(|_| mismatch())?;
        built["preview_token"] = json!(state.crypto.encrypt(&raw));
        built["preview_expires_at"] = json!(preview.expires);
    } else if let Some(token) = body.get("preview_token") {
        let text = token
            .as_str()
            .filter(|v| v.len() <= 8192)
            .ok_or_else(mismatch)?;
        let raw = state.crypto.decrypt(text).map_err(|_| mismatch())?;
        let preview: Preview = serde_json::from_str(&raw).map_err(|_| mismatch())?;
        if preview.uid != uid || preview.purpose != purpose || preview.market != built["market"] {
            return Err(mismatch());
        }
        if preview.account != account {
            return Err(dispatch::changed_account());
        }
        if preview.expires <= now {
            return Err(ApiError::conflict(
                "order_preview_expired",
                "미리보기 유효 시간이 지났습니다. 주문을 다시 확인하세요.",
            ));
        }
        if key.is_none() {
            built["payload"]["clientOrderId"] = preview.payload["clientOrderId"].clone();
        }
        if preview.payload != built["payload"] {
            return Err(mismatch());
        }
    }
    // The browser always sends a preview token. Pre-existing API clients may send
    // a stable client_order_id alone. Requests with neither remain distinct intents.
    Ok(dry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn request() -> Value {
        json!({"market":"US","payload":{"symbol":"AAPL","clientOrderId":"123","quantity":"1","price":"4"}})
    }

    #[test]
    fn proof_is_scoped_to_kind_user_intent_and_deadline() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::new(Config::test_default(tmp.path().to_path_buf())).unwrap();
        let stamp = dispatch::account_stamp(&state, "u");
        let mut preview = request();
        prepare(&state, "u", Kind::Order, &stamp, &json!({}), &mut preview).unwrap();
        let mut body = json!({"preview_token":preview["preview_token"], "dry_run":false});
        let check = |body: &Value, kind, user| {
            let stamp = dispatch::account_stamp(&state, user);
            prepare(&state, user, kind, &stamp, body, &mut request())
        };
        assert!(!check(&body, Kind::Order, "u").unwrap());
        assert!(check(&body, Kind::Oco, "u").is_err());
        assert!(check(&body, Kind::Order, "v").is_err());
        let raw = state
            .crypto
            .decrypt(body["preview_token"].as_str().unwrap())
            .unwrap();
        let mut value: Preview = serde_json::from_str(&raw).unwrap();
        value.expires = Utc::now().timestamp();
        body["preview_token"] = json!(state
            .crypto
            .encrypt(&serde_json::to_string(&value).unwrap()));
        assert_eq!(
            check(&body, Kind::Order, "u").unwrap_err().code,
            "order_preview_expired"
        );
        for bad in [json!(null), json!(""), json!("invalid")] {
            body["preview_token"] = bad;
            assert!(check(&body, Kind::Order, "u").is_err());
        }
    }

    #[test]
    fn api_id_is_stable_and_user_scoped() {
        let raw = json!("test-order-123");
        let id = fingerprint(&raw, "a", Kind::Order).unwrap();
        assert_eq!(id, fingerprint(&raw, "a", Kind::Order).unwrap());
        assert_ne!(id, fingerprint(&raw, "b", Kind::Order).unwrap());
        assert_ne!(id, fingerprint(&raw, "a", Kind::Oco).unwrap());
        assert_eq!(id.len(), 32);
        assert!(fingerprint(&json!(""), "a", Kind::Order).is_err());
    }
}
