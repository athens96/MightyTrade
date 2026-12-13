use super::*;
use crate::config::Config;
use crate::integrations::toss::TossHttpOverride;
use crate::users::credentials;
use async_trait::async_trait;
use serde_json::json;

struct Broker;

fn price(symbol: &str, price: f64) -> Value {
    json!({
        "symbol": symbol, "market":"US", "currency":"USD", "lastPrice":price,
        "prevClose":101, "openPrice":100, "highPrice":105, "lowPrice":97, "name":"Example"
    })
}

fn bar() -> Value {
    json!({
        "timestamp":"2026-11-09T09:30:00-05:00", "openPrice":"10",
        "highPrice":12.0, "lowPrice":9.0, "closePrice":11.5, "volume":40,
    })
}

#[async_trait]
impl TossHttpOverride for Broker {
    async fn request(
        &self,
        _method: &str,
        path: &str,
        params: Option<&HashMap<String, String>>,
        _body: Option<&Value>,
        _seq: Option<i64>,
    ) -> ApiResult<Option<Value>> {
        let params = params.unwrap();
        Ok(Some(match path {
            "/api/v1/prices" => {
                let mut rows = vec![];
                for sym in params["symbols"].split(',') {
                    let mut row = price(sym, 102.0);
                    match sym {
                        "WRONG" => row["symbol"] = json!("QQQ"),
                        "UNIT" => row["currency"] = json!("KRW"),
                        "PLACE" => row["market"] = json!("KR"),
                        "DUP" => rows.push(price(sym, 999.0)),
                        "NOTIME" => row["timestamp"] = json!("not a date"),
                        _ => {}
                    }
                    rows.push(row);
                }
                Value::Array(rows)
            }
            "/api/v1/candles" => {
                let symbol = &params["symbol"];
                let mut row = bar();
                if symbol == "WRONG" {
                    row["symbol"] = json!("SPY");
                }
                json!({"symbol":symbol,"market":"US","currency":"USD","candles":[row]})
            }
            _ => json!([]),
        }))
    }
}

fn test_state() -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::new(Config::test_default(dir.path().to_owned())).unwrap();
    state.toss_override = Some(Arc::new(Broker));
    credentials::save_toss(&state, "u1", "cid", "csec", Some(1));
    (dir, state)
}

#[tokio::test]
async fn single_prices_require_one_matching_row_and_batches_isolate_bad_prices() {
    let (_dir, state) = test_state();
    let provider = TossMarketProvider::new();
    let invalid = ["WRONG", "UNIT", "DUP", "PLACE", "NOTIME"];
    for sym in invalid {
        assert!(
            provider
                .get_quote(&state, "u1", Market::US, sym)
                .await
                .is_err(),
            "{sym}"
        );
    }
    let symbols: Vec<_> = invalid
        .iter()
        .chain([&"AAPL"])
        .map(|s| s.to_string())
        .collect();
    let batch = provider
        .get_quotes(&state, "u1", Market::US, &symbols)
        .await
        .unwrap();
    for sym in invalid {
        assert!(batch[sym].is_err(), "{sym}");
    }
    assert_eq!(batch["AAPL"].as_ref().unwrap().price, 102.);
    assert_eq!(batch["AAPL"].as_ref().unwrap().reported_time, None);
}

#[tokio::test]
async fn overlapping_market_codes_do_not_share_quotes_candles_or_history() {
    let (_dir, state) = test_state();
    let provider = TossMarketProvider::new();
    let sym = "ABC123";
    assert!(Market::US.validate_symbol(sym) && Market::KR.validate_symbol(sym));
    let symbols = vec![sym.to_owned()];
    for market in [Market::US, Market::KR] {
        let quotes = provider
            .get_quotes(&state, "u1", market, &symbols)
            .await
            .unwrap();
        let daily = provider
            .get_candles(&state, "u1", market, sym, Interval::D1, 2)
            .await;
        let history = provider
            .get_history(&state, "u1", market, sym, Interval::D1, 0)
            .await;
        if market == Market::US {
            assert_eq!(quotes[sym].as_ref().unwrap().currency, "USD");
            assert_eq!(daily.unwrap().len(), 1);
            assert_eq!(history.unwrap().len(), 1);
        } else {
            assert!(quotes[sym].is_err());
            assert!(daily.is_err());
            assert!(history.is_err());
        }
    }
    assert!(provider
        .get_candles(&state, "u1", Market::US, "WRONG", Interval::D1, 2)
        .await
        .is_err());
}

#[tokio::test]
async fn watchlist_aliases_stay_with_the_owner() {
    let (_dir, state) = test_state();
    let provider = TossMarketProvider::new();
    let symbols = vec!["PRIVXX".to_owned()];
    for (user, label) in [("u1", "개인 별칭 A"), ("u2", "개인 별칭 B")] {
        state.store.put(
            "watchlists",
            user,
            json!({"items":[{"market":"US","symbol":"PRIVXX","name":label}]}),
        );
        let names = provider
            .resolve_symbol_names(&state, user, Market::US, &symbols)
            .await;
        assert_eq!(names["PRIVXX"], label);
        assert_eq!(provider.cached_name(Market::US, "PRIVXX"), None);
    }
}

#[tokio::test]
async fn a_late_quote_must_not_regress_a_fresher_cached_price() {
    let (_dir, state) = test_state();
    let provider = TossMarketProvider::new();
    for (when, px) in [
        ("2026-11-09T14:32:00Z", 103.),
        ("2026-11-09T14:31:00Z", 101.),
    ] {
        let mut row = price("ABC", px);
        row["timestamp"] = json!(when);
        provider
            .build_quote(&state, "u1", "toss", Market::US, "ABC", &row)
            .await
            .unwrap();
    }
    let batch = provider
        .get_quotes(&state, "u1", Market::US, &["ABC".to_owned()])
        .await
        .unwrap();
    let quote = batch["ABC"].as_ref().unwrap();
    assert_eq!(quote.price, 103.);
    assert_eq!(quote.reported_time, Some(quote.time));
}

#[test]
fn rejects_broken_ohlc_and_invalid_volume_before_caching() {
    let valid = bar();
    assert_eq!(to_candle(&valid, "1d").unwrap().close, 11.5);
    for (k, v) in [
        ("closePrice", json!("NaN")),
        ("highPrice", json!(10)),
        ("lowPrice", json!(11)),
        ("volume", json!(-1)),
        ("volume", json!("inf")),
        ("openPrice", json!("0")),
    ] {
        let mut invalid = valid.clone();
        invalid[k] = v;
        assert!(to_candle(&invalid, "1d").is_none(), "{k}");
    }
}
