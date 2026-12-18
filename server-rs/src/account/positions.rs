//! Read only the active account's holdings, without fetching buying power or orders.
use serde_json::{json, Value};

use super::toss_account::{account_client, read_holdings};
use crate::errors::{ApiError, ApiResult};
use crate::integrations::broker::BrokerClient;
use crate::state::AppState;
use crate::trading::dispatch::account_stamp;
use crate::users::repository::now_iso;

pub(super) async fn snapshot(state: &AppState, uid: &str) -> ApiResult<Value> {
    let account = account_stamp(state, uid);
    let (client, seq) = account_client(state, uid)?;
    let mock = matches!(&client, BrokerClient::Kiwoom(k) if k.is_mock);
    let mut warnings = Vec::new();
    let items = if mock {
        Vec::new()
    } else {
        let holdings = read_holdings(&client, seq).await?;
        if client.is_kiwoom() {
            if let Some(markets) = holdings["incomplete_markets"].as_array() {
                for m in markets {
                    let market = if m == "US" { "미국" } else { "국내" };
                    warnings.push(format!(
                        "키움 {market} 보유 종목을 모두 확인하지 못했습니다."
                    ));
                }
            }
        }
        position_rows(&holdings, &mut warnings)?
    };
    if account != account_stamp(state, uid) {
        return Err(ApiError::conflict(
            "account_changed",
            "조회 중 연결 계좌가 바뀌었습니다. 다시 조회해 주세요.",
        ));
    }
    Ok(json!({
        "broker": client.kind().as_str(),
        "kiwoom_mock": client.is_kiwoom().then_some(mock),
        "holdings": { "items": items },
        "warnings": warnings,
        "as_of": now_iso(),
    }))
}

fn position_rows(holdings: &Value, warnings: &mut Vec<String>) -> ApiResult<Vec<Value>> {
    let rows = holdings["items"]
        .as_array()
        .or_else(|| holdings["holdings"].as_array())
        .ok_or_else(|| {
            ApiError::bad_gateway(
                "holdings_unavailable",
                "증권사 보유 목록을 확인하지 못했습니다.",
            )
        })?;
    let mut items = Vec::new();
    let mut skipped = 0;
    for row in rows {
        let symbol = row["symbol"].as_str().unwrap_or("").trim();
        let quantity = row["quantity"].as_f64();
        if quantity == Some(0.0) {
            continue;
        }
        if symbol.is_empty() || !quantity.is_some_and(|q| q > 0.0) {
            skipped += 1;
            continue;
        }
        // Explicit fields only. A broker response can include account numbers and other balances.
        items.push(json!({
            "symbol": symbol.to_ascii_uppercase(),
            "name": row["name"].as_str().unwrap_or(symbol),
            "currency": row["currency"].as_str(),
            "quantity": quantity,
            "averagePurchasePrice": row["averagePurchasePrice"].as_f64().filter(|v| *v > 0.0),
            "lastPrice": row["lastPrice"].as_f64().filter(|v| *v > 0.0),
        }));
    }
    if skipped > 0 {
        warnings.push(format!(
            "종목 코드나 보유 수량을 확인할 수 없는 {skipped}건을 제외했습니다."
        ));
    }
    if holdings["nextCursor"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        warnings.push("증권사 보유 목록의 첫 페이지만 확인했습니다.".to_string());
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_list_and_invalid_positions_are_not_treated_as_an_empty_account() {
        let mut warnings = vec![];
        assert!(position_rows(&json!({}), &mut warnings).is_err());
        let rows = position_rows(&json!({"items": [
            {"symbol":" abc ", "quantity":0.25, "currency":"USD", "averagePurchasePrice":10, "lastPrice":0},
            {"symbol":"ZZZ", "quantity":0}, {"symbol":" ", "quantity":1}, {"symbol":"BAD"},
        ]}), &mut warnings).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["symbol"], "ABC");
        assert_eq!(rows[0]["quantity"], 0.25);
        assert!(rows[0]["lastPrice"].is_null());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("2건"));
    }
}
