use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use std::time::Duration;

use super::{fundamentals, is_safe_symbol_segment, public_http, round2};
use crate::market::models::Market;

#[derive(Debug, Default)]
pub(super) struct Calendar {
    pub symbol: Option<String>,
    pub earnings: Option<String>,
    pub ex_dividend: Option<String>,
    pub revenue_growth: Option<f64>,
    pub earnings_growth: Option<f64>,
    pub roe: Option<f64>,
    pub target: Option<f64>,
    pub analysts: Option<u64>,
}

fn tickers(market: Market, symbol: &str) -> Vec<String> {
    if !market.validate_symbol(symbol) || !is_safe_symbol_segment(symbol) {
        return vec![];
    }
    match market {
        Market::US => vec![symbol.replace('.', "-")],
        Market::KR => vec![format!("{symbol}.KS"), format!("{symbol}.KQ")],
    }
}

fn valid_date(v: &Value) -> Option<String> {
    v.get("fmt")
        .and_then(Value::as_str)
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .or_else(|| {
            let ts = v.get("raw")?.as_i64()?;
            Some(DateTime::<Utc>::from_timestamp(ts, 0)?.date_naive())
        })
        .map(|d| d.to_string())
}

fn parse(data: &Value, symbol: &str) -> Option<Calendar> {
    let row = data.pointer("/quoteSummary/result/0")?;
    if row.get("calendarEvents").is_none() && row.get("financialData").is_none() {
        return None;
    }
    if row
        .pointer("/price/symbol")
        .and_then(Value::as_str)
        .is_some_and(|s| s != symbol)
    {
        return None;
    }
    let percent = |path| {
        row.pointer(path)
            .and_then(Value::as_f64)
            .map(|n| round2(n * 100.0))
    };
    let earnings = row
        .pointer("/calendarEvents/earnings/earningsDate/0")
        .and_then(valid_date);
    let ex_dividend = row
        .pointer("/calendarEvents/exDividendDate")
        .and_then(valid_date);
    Some(Calendar {
        symbol: Some(symbol.to_owned()),
        earnings,
        ex_dividend,
        revenue_growth: percent("/financialData/revenueGrowth/raw"),
        earnings_growth: percent("/financialData/earningsGrowth/raw"),
        roe: percent("/financialData/returnOnEquity/raw"),
        target: row
            .pointer("/financialData/targetMeanPrice/raw")
            .and_then(Value::as_f64)
            .filter(|&x| x > 0.0),
        analysts: row
            .pointer("/financialData/numberOfAnalystOpinions/raw")
            .and_then(Value::as_u64),
    })
}

async fn fetch_inner(market: Market, symbol: &str) -> Option<Calendar> {
    let tickers = tickers(market, symbol);
    if tickers.is_empty() {
        return None;
    }
    let (client, crumb) = fundamentals::yahoo_session(false).await.ok()?;
    for ticker in tickers {
        let url = format!("https://query1.finance.yahoo.com/v10/finance/quoteSummary/{ticker}");
        let response = client
            .get(url)
            .query(&[
                ("modules", "calendarEvents,financialData,price"),
                ("crumb", crumb.as_str()),
            ])
            .send()
            .await
            .ok()?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        let bytes = public_http::read_limited(response, 1_048_576).await?;
        let data = serde_json::from_slice(&bytes).ok()?;
        if let Some(calendar) = parse(&data, &ticker) {
            return Some(calendar);
        }
    }
    None
}

pub(super) async fn fetch(market: Market, symbol: &str) -> Calendar {
    tokio::time::timeout(Duration::from_secs(7), fetch_inner(market, symbol))
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchange_suffixes_and_us_share_classes_do_not_collide() {
        assert_eq!(tickers(Market::KR, "005930"), ["005930.KS", "005930.KQ"]);
        assert_eq!(tickers(Market::US, "BRK.B"), ["BRK-B"]);
        assert!(tickers(Market::US, "AA..B").is_empty());
        assert!(tickers(Market::KR, "../bad").is_empty());
    }

    #[test]
    fn calendar_extracts_growth_not_estimates_and_checks_identity() {
        let data = serde_json::json!({"quoteSummary":{"result":[{
            "price":{"symbol":"005930.KS"},
            "calendarEvents":{"earnings":{"earningsDate":[{"fmt":"2026-03-10"}]},"exDividendDate":{"fmt":"2026-02-31"}},
            "financialData":{"earningsGrowth":{"raw":-0.163},"revenueGrowth":{"raw":0.091},"returnOnEquity":{"raw":0.14}}
        }]}});
        assert!(parse(&data, "005930.KQ").is_none());
        let cal = parse(&data, "005930.KS").unwrap();
        assert_eq!(cal.earnings.as_deref(), Some("2026-03-10"));
        assert!(cal.ex_dividend.is_none());
        assert_eq!(cal.revenue_growth, Some(9.1));
        assert_eq!(cal.earnings_growth, Some(-16.3));
        assert_eq!(cal.roe, Some(14.0));
    }
}
