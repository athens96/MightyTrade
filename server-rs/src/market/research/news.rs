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

fn flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => match n.as_u64()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "y" | "yes" | "1" => Some(true),
            "false" | "n" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

// Both feeds expose public headlines. An absent access flag says nothing about the
// full article. Never follow publisher links to test a subscription or fetch a body.
#[derive(PartialEq)]
enum Access {
    Restricted,
    Headline,
    Public,
}

fn article_access(item: &Value, title: &str, publisher: &str, url: &str) -> Access {
    let restricted = [
        "isPremium",
        "premium",
        "isPaid",
        "paid",
        "paidYn",
        "isPaywalled",
        "paywall",
        "isSubscriberOnly",
        "subscriptionRequired",
        "requiresSubscription",
    ];
    let free = [flag(&item["isAccessibleForFree"]), flag(&item["isFree"])];
    let access = item["access"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let publisher = publisher.trim().to_ascii_lowercase();
    let headline = title.trim_start().to_ascii_lowercase();
    if restricted.iter().any(|key| flag(&item[*key]) == Some(true))
        || free.contains(&Some(false))
        || matches!(
            access.as_str(),
            "premium"
                | "paid"
                | "subscription"
                | "subscription_only"
                | "subscriber_only"
                | "paywall"
        )
        || [
            "[유료]",
            "[유료기사]",
            "[구독자 전용]",
            "[회원 전용]",
            "[프리미엄]",
            "[premium]",
            "[subscribers only]",
        ]
        .iter()
        .any(|tag| headline.starts_with(tag))
        || matches!(
            publisher.as_str(),
            "bloomberg"
                | "bloomberg news"
                | "the wall street journal"
                | "wall street journal"
                | "wsj"
                | "barron's"
                | "financial times"
                | "yahoo finance premium"
        )
    {
        return Access::Restricted;
    }
    if let Ok(parsed) = reqwest::Url::parse(url) {
        let host = parsed.host_str().unwrap_or_default().trim_end_matches('.');
        if parsed.path().starts_with("/premium/")
            || [
                "bloomberg.com",
                "wsj.com",
                "barrons.com",
                "ft.com",
                "premium.naver.com",
            ]
            .iter()
            .any(|domain| {
                host == *domain || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'))
            })
        {
            return Access::Restricted;
        }
    }
    if free.contains(&Some(true)) || matches!(access.as_str(), "free" | "public") {
        Access::Public
    } else {
        Access::Headline
    }
}

fn yahoo_news(data: &Value) -> Option<Vec<Value>> {
    let items = data.get("news")?.as_array()?;
    Some(items.iter().take(12).filter_map(|item| {
        let title = title(item)?;
        let publisher = item.get("publisher").and_then(Value::as_str).unwrap_or("Yahoo Finance");
        let raw = item["link"].as_str().unwrap_or_default();
        let link = match article_access(item, &title, publisher, raw) {
            Access::Restricted => return None,
            Access::Headline => String::new(),
            Access::Public => sanitize_http_url(raw),
        };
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
            let url = item["mobileNewsUrl"].as_str().unwrap_or_default();
            if article_access(item, &title, publisher, url) == Access::Restricted {
                continue;
            }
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
        if link.is_empty() {
            let publisher = v["publisher"].as_str().unwrap_or("");
            let title = v["title"].as_str().unwrap_or("");
            seen.insert(format!("{publisher}|{title}"))
        } else {
            seen.insert(link.to_owned())
        }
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

    #[test]
    fn public_feed_excludes_restricted_stories_before_deduplication() {
        let feed = json!({"news": [
            {"title":"Subscribers only", "isPremium":true, "link":"https://example.com/story"},
            {"title":"Paid story", "isAccessibleForFree":false},
            {"title":"Restricted", "access":"SUBSCRIPTION_ONLY"},
            {"title":"Syndicated story", "publisher":"Bloomberg", "link":"https://finance.yahoo.com/news/1"},
            {"title":"Subscriber link", "link":"https://www.wsj.com/markets/2"},
            {"title":"Public release", "isAccessibleForFree":true, "link":"https://example.com/story"},
            {"title":"Premium smartphone sales", "publisher":"Company News", "link":"https://finance.yahoo.com/news/3"}
        ]});
        let result = yahoo_news(&feed).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0]["link"], "https://example.com/story");
        assert_eq!(result[1]["title"], "Premium smartphone sales");
        assert_eq!(result[1]["link"], "");
    }

    #[test]
    fn naver_skips_subscriber_content_and_preserves_public_news_on_subscriptions() {
        let feed = json!([{"items":[
            {"title":"구독 전용", "isPaid":"Y", "articleId":"4", "officeId":"001"},
            {"title":"[유료] 증권 분석", "articleId":"5", "officeId":"001"},
            {"title":"회원 전용", "isPaywalled":true, "articleId":"6", "officeId":"001"},
            {"title":"동영상 유료 구독자 증가", "articleId":"7", "officeId":"001"},
        ]}]);
        let result = naver_news(&feed).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0]["link"],
            "https://n.news.naver.com/mnews/article/001/7"
        );
    }

    #[test]
    fn restrictions_override_free_flags_and_headlines_keep_their_publisher() {
        let feed = json!({"news":[
            {"title":"Reports", "publisher":"A", "link":"https://example.org/1"},
            {"title":"Reports", "publisher":"B", "link":"https://example.org/2"},
            {"title":"Reports", "publisher":"A", "link":"https://example.org/3"},
            {"title":"Paid", "isFree":true, "isPremium":1},
            {"title":"Paid", "isFree":true, "link":"https://finance.yahoo.com/premium/4"},
            {"title":"Private", "isFree":"false", "access":"PUBLIC"},
            {"title":"Unsafe", "access":"public", "link":"javascript:example"},
            {"title":"Public", "isFree":"Y", "link":"https://notwsj.com/public"}
        ]});
        let result = deduplicate(yahoo_news(&feed).unwrap());
        assert_eq!(result.len(), 4);
        assert_eq!(result[0]["publisher"], "A");
        assert_eq!(result[1]["publisher"], "B");
        assert_eq!(result[2]["link"], "");
        assert_eq!(result[3]["link"], "https://notwsj.com/public");
    }
}
