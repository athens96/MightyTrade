//! Public fallback headlines only. Do not follow article URLs or retain summaries.
use super::{article_access, public_http, title, Access, Market, Provider, HTTP};
use crate::quant::screener::lookup_known_name;
use chrono::{DateTime, Utc};
use quick_xml::{events::Event, Reader};
use serde_json::{json, Value};

fn search_terms(market: Market, symbol: Option<&str>, name: Option<&str>) -> String {
    match (market, symbol) {
        (Market::KR, None) => "코스피 OR 코스닥 when:7d".into(),
        (Market::US, None) => r#""stock market" OR "S&P 500" when:7d"#.into(),
        (Market::KR, Some(code)) => match name {
            Some(company) => format!(r#""{company}" OR "{code}" when:30d"#),
            None => format!(r#""{code}" 주식 when:30d"#),
        },
        (Market::US, Some(ticker)) => format!(r#""{ticker}" stock when:14d"#),
    }
}

pub(super) async fn fetch(
    provider: Provider,
    market: Market,
    symbol: Option<&str>,
) -> Option<Vec<Value>> {
    let name = symbol.and_then(|s| lookup_known_name(market, s));
    let request = match provider {
        Provider::Google => {
            let (hl, gl, ceid) = match market {
                Market::KR => ("ko", "KR", "KR:ko"),
                Market::US => ("en-US", "US", "US:en"),
            };
            let query = search_terms(market, symbol, name.as_deref());
            HTTP.get("https://news.google.com/rss/search").query(&[
                ("q", query.as_str()),
                ("hl", hl),
                ("gl", gl),
                ("ceid", ceid),
            ])
        }
        Provider::Yonhap if market == Market::KR && symbol.is_none() => {
            HTTP.get("https://www.yna.co.kr/rss/market.xml")
        }
        Provider::YahooRss if market == Market::US => {
            let ticker = symbol.unwrap_or("^GSPC").replace('.', "-");
            HTTP.get("https://feeds.finance.yahoo.com/rss/2.0/headline")
                .query(&[("s", ticker.as_str()), ("region", "US"), ("lang", "en-US")])
        }
        _ => return None,
    };
    let bytes = public_http::read_limited(request.send().await.ok()?, 512 * 1024).await?;
    let filter = symbol.filter(|_| provider == Provider::Google);
    parse(&bytes, filter, name.as_deref())
}

fn relevant(headline: &str, symbol: &str, name: Option<&str>) -> bool {
    let upper = headline.to_ascii_uppercase();
    let by_code = if symbol.len() <= 2 {
        upper.contains(&format!("({symbol})")) || upper.contains(&format!(":{symbol})"))
    } else {
        upper
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-')
            .any(|part| part.trim_matches(['.', '-']) == symbol)
    };
    by_code
        || name.is_some_and(|n| n.chars().count() >= 2 && upper.contains(&n.to_ascii_uppercase()))
}

fn story(item: Value, symbol: Option<&str>, name: Option<&str>) -> Option<Value> {
    let mut headline = title(&item)?;
    let link = item["link"].as_str().unwrap_or_default().trim();
    let site = item["publisher_url"].as_str().unwrap_or_default();
    let parsed = reqwest::Url::parse(link).ok();
    let publisher = item["source"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| parsed.as_ref()?.host_str())
        .unwrap_or("출처 미확인");
    let publisher = if publisher == "www.yna.co.kr" {
        "연합뉴스"
    } else {
        publisher
    };
    if article_access(&item, &headline, publisher, link) == Access::Restricted
        || (!site.is_empty()
            && article_access(&item, &headline, publisher, site) == Access::Restricted)
    {
        return None;
    }
    if let Some(stripped) = headline.strip_suffix(&format!(" - {publisher}")) {
        headline = stripped.trim().to_string();
    }
    if headline.is_empty() || symbol.is_some_and(|s| !relevant(&headline, s, name)) {
        return None;
    }
    let date = DateTime::parse_from_rfc2822(item["pubDate"].as_str()?.trim()).ok()?;
    Some(json!({
        "title": headline, "publisher": publisher.chars().take(100).collect::<String>(), "link": "",
        "published_at": date.with_timezone(&Utc).to_rfc3339()
    }))
}

fn parse(bytes: &[u8], symbol: Option<&str>, name: Option<&str>) -> Option<Vec<Value>> {
    let mut xml = Reader::from_str(std::str::from_utf8(bytes).ok()?);
    let mut depth = 0usize;
    let mut channel = false;
    let mut closed = false;
    let mut item = None;
    let mut field = String::new();
    let mut text = String::new();
    let mut stories = Vec::new();
    loop {
        match xml.read_event().ok()? {
            Event::DocType(_) => return None,
            Event::Start(tag) => {
                depth += 1;
                if depth > 16 || closed {
                    return None;
                }
                let local = tag.local_name();
                let key = local.as_ref();
                match (depth, key) {
                    (1, "rss") => {}
                    (1, _) => return None,
                    (2, "channel") if !channel => channel = true,
                    (2, _) => return None,
                    (3, "item") if channel => item = Some(json!({})),
                    (4, _)
                        if item.is_some()
                            && (matches!(
                                key,
                                "title"
                                    | "source"
                                    | "pubDate"
                                    | "link"
                                    | "access"
                                    | "isFree"
                                    | "isAccessibleForFree"
                            ) || super::RESTRICTED_FLAGS.contains(&key)) =>
                    {
                        if key == "source" {
                            if let Some(attr) = tag.try_get_attribute("url").ok()? {
                                item.as_mut()?["publisher_url"] = json!(attr.value);
                            }
                        }
                        field = key.to_owned();
                        text.clear();
                    }
                    _ => {}
                }
            }
            Event::Text(v) if !field.is_empty() => text.push_str(&v),
            Event::CData(v) if !field.is_empty() => text.push_str(&v),
            Event::GeneralRef(v) if !field.is_empty() => {
                let raw = format!("&{};", &*v);
                text.push_str(&quick_xml::escape::unescape(&raw).ok()?);
            }
            Event::End(tag) => {
                if depth == 4 && !field.is_empty() {
                    item.as_mut()?[&field] = json!(text.trim());
                    field.clear();
                } else if depth == 3 && tag.local_name().as_ref() == "item" {
                    if let Some(row) = story(item.take()?, symbol, name) {
                        stories.push(row);
                    }
                } else if depth == 1 {
                    closed = true;
                }
                depth = depth.checked_sub(1)?;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    (depth == 0 && channel && closed).then_some(stories)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_keeps_public_headlines_and_dates_without_bodies_or_paywalls() {
        let xml = r#"<rss><channel><title>Market</title>
            <item><title>AAPL &amp; shares - Wire</title><source url="https://news.test">Wire</source><link>https://news.test/read</link>
            <pubDate>Fri, 11 Dec 2026 22:00:00 GMT</pubDate><description>not published</description></item>
            <item><title>AAPL restricted</title><source url="https://www.bloomberg.com">Wire</source><pubDate>Fri, 11 Dec 2026 22:00:00 GMT</pubDate></item>
            <item><title>AAPL plus</title><isPremium>true</isPremium><pubDate>Fri, 11 Dec 2026 22:00:00 GMT</pubDate></item>
            <item><title>AAPL fee</title><subscriptionRequired>1</subscriptionRequired><pubDate>Fri, 11 Dec 2026 22:00:00 GMT</pubDate></item>
            <item><title>AAPL paid</title><isFree>false</isFree><pubDate>Fri, 11 Dec 2026 22:00:00 GMT</pubDate></item>
            <item><title>NotAAPL today</title><pubDate>Fri, 11 Dec 2026 22:00:00 GMT</pubDate></item>
            <item><title><![CDATA[Apple: R&D]]></title><pubDate>Fri, 11 Dec 2026 23:00:00 +0000</pubDate></item>
            </channel></rss>"#;
        let rows = parse(xml.as_bytes(), Some("AAPL"), Some("Apple")).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "AAPL & shares");
        assert_eq!(rows[0]["publisher"], "Wire");
        assert_eq!(rows[0]["link"], "");
        assert_eq!(rows[0]["published_at"], "2026-12-11T22:00:00+00:00");
        assert_eq!(rows[1]["title"], "Apple: R&D");
        assert!(!rows[0].to_string().contains("not published"));
    }

    #[test]
    fn only_well_formed_public_feeds_and_matching_companies_are_used() {
        for xml in [
            "<html></html>",
            "<rss><channel>",
            "<!DOCTYPE rss><rss><channel></channel></rss>",
        ] {
            assert!(parse(xml.as_bytes(), None, None).is_none());
        }
        assert!(parse(b"<rss><channel></channel></rss>", None, None)
            .unwrap()
            .is_empty());
        assert!(relevant("삼성전자 소식", "005930", Some("삼성전자")));
        assert!(relevant("공시 (005930)", "005930", None));
        assert!(!relevant("주가 10059300원", "005930", None));
        assert!(!relevant("A market update", "A", None));
        assert!(relevant("News from AAPL.", "AAPL", None));
        assert!(!relevant("BRK.B market news", "BRK", None));
        assert!(!relevant("BRK-B market news", "BRK", None));
        assert!(relevant("BRK.B market news", "BRK.B", None));
    }
}
