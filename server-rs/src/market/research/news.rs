use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Value};
use std::collections::HashSet;

use super::{is_safe_symbol_segment, public_http, sanitize_http_url, HTTP};
use crate::market::models::Market;

fn naver_time(raw: &str) -> Option<String> {
    if let Ok(time) = DateTime::parse_from_rfc3339(raw) {
        return Some(time.to_rfc3339());
    }
    let local = ["%Y%m%d%H%M", "%Y%m%d%H%M%S", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|fmt| NaiveDateTime::parse_from_str(raw, fmt).ok())?;
    let kst = FixedOffset::east_opt(9 * 3600)?;
    Some(kst.from_local_datetime(&local).single()?.to_rfc3339())
}

fn title(item: &Value) -> Option<String> {
    let raw = item.get("title")?.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let trimmed: String = raw.chars().filter(|c| !c.is_control()).take(300).collect();
    Some(
        trimmed
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&"),
    )
}

fn yahoo_news(data: &Value) -> Option<Vec<Value>> {
    let items = data.get("news")?.as_array()?;
    Some(items.iter().take(12).filter_map(|item| {
        let title = title(item)?;
        let publisher = item.get("publisher").and_then(Value::as_str).unwrap_or("Yahoo Finance");
        let link = sanitize_http_url(item.get("link").and_then(Value::as_str).unwrap_or(""));
        let published_at = item.get("providerPublishTime").and_then(Value::as_i64)
            .and_then(|t| DateTime::<Utc>::from_timestamp(t, 0))
            .map(|d| d.to_rfc3339());
        Some(json!({ "title": title, "publisher": publisher, "link": link, "published_at": published_at }))
    }).collect())
}

fn naver_news(data: &Value) -> Option<Vec<Value>> {
    let mut items = Vec::new();
    for group in data.as_array()? {
        let Some(rows) = group.get("items").and_then(Value::as_array) else {
            continue;
        };
        for item in rows {
            if items.len() == 12 {
                break;
            }
            let Some(title) = title(item) else { continue };
            let publisher = item
                .get("officeName")
                .and_then(Value::as_str)
                .unwrap_or("네이버 금융");
            let office = item.get("officeId").and_then(Value::as_str).unwrap_or("");
            let article = item.get("articleId").and_then(Value::as_str).unwrap_or("");
            let link = if [office, article].iter().all(|id| {
                !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
            }) {
                format!("https://n.news.naver.com/mnews/article/{office}/{article}")
            } else {
                String::new()
            };
            let published_at = item
                .get("datetime")
                .and_then(Value::as_str)
                .and_then(naver_time);
            items.push(json!({ "title": title, "publisher": publisher, "link": link, "published_at": published_at }));
        }
    }
    Some(items)
}

fn deduplicate(mut items: Vec<Value>) -> Vec<Value> {
    let mut seen = HashSet::new();
    items.sort_by_cached_key(|v| {
        std::cmp::Reverse(
            v["published_at"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok()),
        )
    });
    items.retain(|v| {
        let link = v["link"].as_str().unwrap_or("");
        let key = if link.is_empty() {
            v["title"].as_str().unwrap_or("")
        } else {
            link
        };
        seen.insert(key.to_owned())
    });
    items.truncate(8);
    items
}

pub(super) async fn fetch(market: Market, symbol: &str) -> (&'static str, Vec<Value>) {
    if !market.validate_symbol(symbol) || !is_safe_symbol_segment(symbol) {
        return ("unavailable", Vec::new());
    }
    if market == Market::KR {
        let url = format!("https://m.stock.naver.com/api/news/stock/{symbol}");
        let payload =
            public_http::json(HTTP.get(url).query(&[("pageSize", "10"), ("page", "1")])).await;
        if let Some(items) = payload.as_ref().and_then(naver_news) {
            return ("naver", deduplicate(items));
        }
    }
    let query = if market == Market::KR {
        symbol.to_owned()
    } else {
        symbol.replace('.', "-")
    };
    let payload = public_http::json(
        HTTP.get("https://query1.finance.yahoo.com/v1/finance/search")
            .query(&[
                ("q", query.as_str()),
                ("quotesCount", "0"),
                ("newsCount", "10"),
                ("enableFuzzyQuery", "false"),
            ]),
    )
    .await;
    match payload.as_ref().and_then(yahoo_news) {
        Some(items) => ("yahoo", deduplicate(items)),
        None => ("unavailable", Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn korean_news_uses_local_time_and_unique_safe_links() {
        let data = json!([{"items":[
            {"title":"먼저", "datetime":"202612081200", "articleId":"42", "officeId":"001"},
            {"title":"나중", "datetime":"20261208122511", "articleId":"42", "officeId":"001"},
            {"title":"미확인", "datetime":"not a date", "officeId":"../", "articleId":"99"},
            {"title":" "}
        ]}]);
        let items = deduplicate(naver_news(&data).unwrap());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["title"], "나중");
        assert_eq!(items[0]["published_at"], "2026-12-08T12:25:11+09:00");
        assert_eq!(
            items[0]["link"],
            "https://n.news.naver.com/mnews/article/001/42"
        );
        assert_eq!(items[1]["link"], "");
        assert!(items[1]["published_at"].is_null());
    }

    #[test]
    fn empty_feed_is_distinct_from_an_unknown_response() {
        assert!(yahoo_news(&json!({ "news": [] })).unwrap().is_empty());
        assert!(yahoo_news(&json!({ "error": true })).is_none());
    }
}
