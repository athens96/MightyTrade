use super::{mock, models::Market};
use crate::errors::{ApiError, ApiResult};
use crate::trading::ticks::round_price;
use serde_json::{json, Value};

pub(crate) fn compatible(row: &Value, market: Market, symbol: &str) -> bool {
    let currency = if market == Market::KR { "KRW" } else { "USD" };
    row.is_object()
        && (row["symbol"].is_null() || row["symbol"] == symbol)
        && (row["market"].is_null() || row["market"] == market.as_str())
        && (row["currency"].is_null() || row["currency"] == currency)
}

pub(crate) fn has_trade_time(row: &Value) -> bool {
    row["timestamp"].as_str().is_some_and(|s| {
        (s.len() == 6
            && s.bytes().all(|c| c.is_ascii_digit())
            && chrono::NaiveTime::parse_from_str(s, "%H%M%S").is_ok())
            || chrono::DateTime::parse_from_rfc3339(s).is_ok()
    })
}

fn is_level(level: &Value) -> bool {
    level["price"]
        .as_f64()
        .is_some_and(|p| p.is_finite() && p > 0.0)
        && level["volume"]
            .as_f64()
            .is_some_and(|v| v.is_finite() && v >= 0.0)
}

pub(super) fn snapshot(
    market: Market,
    symbol: &str,
    provider: &str,
    mut book: Value,
    trades: Option<Value>,
) -> ApiResult<Value> {
    if !compatible(&book, market, symbol)
        || !["asks", "bids"].iter().all(|&key| {
            book[key]
                .as_array()
                .is_some_and(|rows| rows.len() <= 100 && rows.iter().all(is_level))
        })
    {
        return Err(ApiError::bad_gateway(
            "invalid_orderbook",
            "종목과 호가 자료를 확인할 수 없습니다.",
        ));
    }
    book["currency"] = json!(if market == Market::KR { "KRW" } else { "USD" });
    let rows = trades.as_ref().and_then(|v| {
        v.as_array()
            .or_else(|| v["trades"].as_array())
            .or_else(|| v["items"].as_array())
    });
    let recent: Vec<&Value> = rows
        .into_iter()
        .flatten()
        .take(30)
        .filter(|row| {
            compatible(row, market, symbol)
                && is_level(row)
                && has_trade_time(row)
                && row["volume"].as_f64().is_some_and(|v| v > 0.0)
        })
        .collect();
    Ok(json!({
        "provider":provider,"market":market.as_str(),"symbol":symbol,
        "orderbook":book,"trades":recent,"trades_available":!recent.is_empty(),
    }))
}

pub(super) fn example(market: Market, symbol: &str) -> Value {
    let quote = mock::get_quote(market, symbol);
    let m = market.as_str();
    let step = if market == Market::KR { 1.0 } else { 0.01 };
    let mut asks = Vec::new();
    let mut bids = Vec::new();
    let mut ask = quote.price;
    let mut bid = quote.price;
    for i in 1..=10 {
        ask = round_price(m, ask + step, "up");
        bid = round_price(m, bid - step, "down");
        asks.push(json!({"price":ask, "volume":(i*37)%190 + 8}));
        if bid > 0.0 {
            bids.push(json!({"price":bid, "volume":(i*51)%160 + 12}));
        }
    }
    json!({
        "market":m, "symbol":symbol, "provider":"mock",
        "orderbook":{"currency":quote.currency, "asks":asks, "bids":bids},
        "trades":[], "trades_available":false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_book_survives_partial_tape_outage_but_rejects_unrelated_quotes() {
        let book = json!({"asks":[{"price":72100, "volume":30}], "bids":[]});
        let result = snapshot(Market::KR, "005930", "toss", book.clone(), None).unwrap();
        assert_eq!(result["trades_available"], false);
        assert_eq!(result["orderbook"]["currency"], "KRW");
        let trades = json!({"items":[
            {"price":72000,"volume":25,"symbol":"005930","timestamp":"110500"},
            {"price":72000,"volume":20,"symbol":"000660","timestamp":"110505"},
            {"price":73000,"volume":120,"timestamp":"999999"},
            {"price":73000,"volume":45000000,"timestamp":"20261208"},
            {"price":72000,"volume":11,"currency":"USD"}
        ]});
        let result = snapshot(Market::KR, "005930", "toss", book.clone(), Some(trades)).unwrap();
        assert_eq!(result["trades"].as_array().unwrap().len(), 1);
        for (key, v) in [
            ("market", json!("US")),
            ("currency", json!("USD")),
            ("symbol", json!("AAPL")),
            ("bids", json!([{"price":-2,"volume":50}])),
        ] {
            let mut invalid = book.clone();
            invalid[key] = v;
            assert!(snapshot(Market::KR, "005930", "toss", invalid, None).is_err());
        }
    }

    #[test]
    fn a_simulated_ladder_is_sorted_non_crossed_and_has_no_execution_history() {
        for (market, symbol) in [(Market::KR, "005930"), (Market::US, "AAPL")] {
            let value = example(market, symbol);
            let book = &value["orderbook"];
            let price = mock::get_quote(market, symbol).price;
            assert_eq!(value["provider"], "mock");
            assert_eq!(value["trades"], json!([]));
            let mut prev_ask = price;
            let mut prev_bid = price;
            for i in 0..10 {
                let ask = book["asks"][i]["price"].as_f64().unwrap();
                let bid = book["bids"][i]["price"].as_f64().unwrap();
                assert!(ask > prev_ask && bid < prev_bid && bid > 0.0);
                prev_ask = ask;
                prev_bid = bid;
            }
        }
    }
}
