//! Integrated Market Research Hub: Macro indicators (VIX, USD/KRW, US10Y, DXY),
//! Corporate Events (Earnings Calendar, Ex-Dividend, Revenue/EPS growth), and News snapshots (MT-37).

use chrono::{Duration as ChronoDuration, NaiveDate, Utc};
use dashmap::DashMap;
use once_cell::sync::Lazy;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::market::models::Market;
use crate::quant::fundamentals;
use crate::state::AppState;

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";
const MACRO_TTL_SECS: f64 = 900.0;
const RESEARCH_TTL_SECS: f64 = 1800.0;
const MAX_RESEARCH_CACHE: usize = 512;

static HTTP: Lazy<Client> = Lazy::new(|| {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(6))
        .build()
        .expect("research http client")
});

static MACRO_CACHE: Lazy<DashMap<String, (f64, Value)>> = Lazy::new(DashMap::new);
static RESEARCH_CACHE: Lazy<DashMap<String, (f64, Value)>> = Lazy::new(DashMap::new);

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Only allows `http://` or `https://` URLs; rejects `javascript:`, `data:`, `vbscript:`, etc.
pub fn sanitize_http_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match reqwest::Url::parse(trimmed) {
        Ok(u) if matches!(u.scheme(), "https" | "http") && u.host_str().is_some() => trimmed.to_string(),
        _ => String::new(),
    }
}

fn is_safe_symbol_segment(sym: &str) -> bool {
    !sym.is_empty()
        && sym.len() <= 24
        && sym
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'^' | b'='))
        && !sym.contains("..")
}

pub fn classify_macro_temperature(vix: Option<f64>) -> (&'static str, &'static str, &'static str) {
    match vix {
        Some(v) if v < 16.0 => (
            "calm",
            "안정 (저변동성)",
            "시장 공포지수(VIX)가 16 미만으로 안정적입니다. 추세 전략과 정상 비중 운용에 우호적인 환경입니다.",
        ),
        Some(v) if v < 24.0 => (
            "neutral",
            "보통 (정상 변동성)",
            "시장 변동성이 평균 범위입니다. 개별 종목 실적 일정과 손절 기준을 지키며 정상 매매가 가능합니다.",
        ),
        Some(v) if v < 32.0 => (
            "caution",
            "경계 (변동성 확대)",
            "공포지수가 높아져 장중 흔들림이 커질 수 있습니다. 분할 진입·보수적 비중 축소를 권장합니다.",
        ),
        Some(_) => (
            "fear",
            "공포 (극단적 급변동)",
            "VIX 32 이상의 극단적 변동성 구간입니다. 신규 공격 진입을 자제하고 현금·방어 비중 점검이 필요합니다.",
        ),
        None => (
            "neutral",
            "데이터 확인 중",
            "거시 지표를 불러오는 중이거나 모의 데이터로 표시 중입니다.",
        ),
    }
}

async fn fetch_yahoo_last_quote(yahoo_symbol: &str) -> Option<(f64, f64)> {
    let encoded = urlencoding::encode(yahoo_symbol);
    let url = format!("https://query1.finance.yahoo.com/v8/finance/chart/{encoded}");
    let resp = HTTP
        .get(&url)
        .query(&[("range", "5d"), ("interval", "1d")])
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    let res = val.get("chart")?.get("result")?.as_array()?.first()?;
    let closes: Vec<f64> = res
        .get("indicators")?
        .get("quote")?
        .as_array()?
        .first()?
        .get("close")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_f64().filter(|x| x.is_finite() && *x > 0.0))
        .collect();
    let last = *closes.last()?;
    let prev = if closes.len() >= 2 {
        closes[closes.len() - 2]
    } else {
        last
    };
    let chg_pct = if prev > 0.0 {
        round2((last / prev - 1.0) * 100.0)
    } else {
        0.0
    };
    Some((round2(last), chg_pct))
}

fn mock_macro_snapshot() -> Value {
    let (temp, label, summary) = classify_macro_temperature(Some(17.4));
    json!({
        "source": "mock",
        "updated_at": Utc::now().to_rfc3339(),
        "temperature": temp,
        "temperature_label": label,
        "summary": summary,
        "indicators": [
            { "id": "vix", "name": "VIX 공포지수", "symbol": "^VIX", "value": 17.4, "change_pct": -1.8, "unit": "pt", "help": "미국 S&P500 옵션에서 계산한 시장 공포 온도계입니다 (20 이하 안정, 30 이상 공포)." },
            { "id": "usdkrw", "name": "달러/원 환율", "symbol": "KRW=X", "value": 1385.5, "change_pct": 0.25, "unit": "원", "help": "원/달러 환율이 급등하면 외국인 수급이 위축될 수 있습니다." },
            { "id": "us10y", "name": "미국 10년물 금리", "symbol": "^TNX", "value": 4.22, "change_pct": -0.45, "unit": "%", "help": "성장주·기술주 밸류에이션에 직접 영향을 주는 글로벌 기준 금리입니다." },
            { "id": "dxy", "name": "달러 인덱스 (DXY)", "symbol": "DX-Y.NYB", "value": 104.3, "change_pct": 0.12, "unit": "pt", "help": "주요 6개국 통화 대비 달러 강세 정도를 나타냅니다." }
        ]
    })
}

pub async fn get_macro_snapshot(state: &AppState) -> Value {
    let is_mock = crate::market::provider_name(state, Market::KR) == "mock"
        && crate::market::provider_name(state, Market::US) == "mock";
    if is_mock {
        return mock_macro_snapshot();
    }
    let now = now_secs();
    if let Some(hit) = MACRO_CACHE.get("macro") {
        if hit.0 > now {
            return hit.1.clone();
        }
    }

    let (vix, usdkrw, us10y, dxy) = tokio::join!(
        fetch_yahoo_last_quote("^VIX"),
        fetch_yahoo_last_quote("KRW=X"),
        fetch_yahoo_last_quote("^TNX"),
        fetch_yahoo_last_quote("DX-Y.NYB"),
    );

    // Yahoo ^TNX returns yield * 10 on some feeds (e.g. 42.5 -> 4.25%); normalize if > 20
    let us10y_norm = us10y.map(|(v, c)| (if v > 20.0 { round2(v / 10.0) } else { v }, c));
    let (temp, label, summary) = classify_macro_temperature(vix.map(|x| x.0));

    let snap = json!({
        "source": "yahoo",
        "updated_at": Utc::now().to_rfc3339(),
        "temperature": temp,
        "temperature_label": label,
        "summary": summary,
        "indicators": [
            {
                "id": "vix",
                "name": "VIX 공포지수",
                "symbol": "^VIX",
                "value": vix.map(|x| x.0),
                "change_pct": vix.map(|x| x.1),
                "unit": "pt",
                "help": "미국 S&P500 옵션에서 계산한 시장 공포 온도계입니다 (20 이하 안정, 30 이상 공포)."
            },
            {
                "id": "usdkrw",
                "name": "달러/원 환율",
                "symbol": "KRW=X",
                "value": usdkrw.map(|x| x.0),
                "change_pct": usdkrw.map(|x| x.1),
                "unit": "원",
                "help": "원/달러 환율이 급등하면 외국인 수급이 위축될 수 있습니다."
            },
            {
                "id": "us10y",
                "name": "미국 10년물 금리",
                "symbol": "^TNX",
                "value": us10y_norm.map(|x| x.0),
                "change_pct": us10y_norm.map(|x| x.1),
                "unit": "%",
                "help": "성장주·기술주 밸류에이션에 직접 영향을 주는 글로벌 기준 금리입니다."
            },
            {
                "id": "dxy",
                "name": "달러 인덱스 (DXY)",
                "symbol": "DX-Y.NYB",
                "value": dxy.map(|x| x.0),
                "change_pct": dxy.map(|x| x.1),
                "unit": "pt",
                "help": "주요 6개국 통화 대비 달러 강세 정도를 나타냅니다."
            }
        ]
    });
    MACRO_CACHE.insert("macro".to_string(), (now + MACRO_TTL_SECS, snap.clone()));
    snap
}

async fn fetch_yahoo_news(query: &str) -> Vec<Value> {
    let resp = HTTP
        .get("https://query1.finance.yahoo.com/v1/finance/search")
        .query(&[
            ("q", query),
            ("quotesCount", "0"),
            ("newsCount", "6"),
            ("enableFuzzyQuery", "false"),
        ])
        .send()
        .await;
    let Ok(resp) = resp else { return Vec::new() };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(val) = resp.json::<Value>().await else {
        return Vec::new();
    };
    val.get("news")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .take(6)
                .filter_map(|item| {
                    let title = item.get("title")?.as_str()?.trim().to_string();
                    if title.is_empty() {
                        return None;
                    }
                    let publisher = item
                        .get("publisher")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Yahoo Finance");
                    let link = sanitize_http_url(
                        item.get("link").and_then(|v| v.as_str()).unwrap_or(""),
                    );
                    let published_at = item
                        .get("providerPublishTime")
                        .and_then(|v| v.as_i64())
                        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                        .map(|d| d.to_rfc3339());
                    Some(json!({
                        "title": title,
                        "publisher": publisher,
                        "link": link,
                        "published_at": published_at,
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn fetch_naver_kr_news(symbol: &str) -> Vec<Value> {
    if !is_safe_symbol_segment(symbol) {
        return Vec::new();
    }
    let encoded_sym = urlencoding::encode(symbol);
    let url = format!("https://m.stock.naver.com/api/news/stock/{encoded_sym}");
    let resp = HTTP
        .get(&url)
        .query(&[("pageSize", "6"), ("page", "1")])
        .send()
        .await;
    let Ok(resp) = resp else { return Vec::new() };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(val) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(groups) = val.as_array() {
        for grp in groups {
            if let Some(items) = grp.get("items").and_then(|v| v.as_array()) {
                for it in items {
                    if out.len() >= 6 {
                        break;
                    }
                    let title = it
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if title.is_empty() {
                        continue;
                    }
                    let publisher = it
                        .get("officeName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("네이버 금융");
                    let office_id = it.get("officeId").and_then(|v| v.as_str()).unwrap_or("");
                    let article_id = it.get("articleId").and_then(|v| v.as_str()).unwrap_or("");
                    let safe_ids = !office_id.is_empty()
                        && !article_id.is_empty()
                        && office_id.bytes().all(|b| b.is_ascii_digit())
                        && article_id.bytes().all(|b| b.is_ascii_digit());
                    let link = if safe_ids {
                        format!("https://n.news.naver.com/mnews/article/{office_id}/{article_id}")
                    } else {
                        String::new()
                    };
                    let published_at = it.get("datetime").and_then(|v| v.as_str()).map(|s| s.to_string());
                    out.push(json!({
                        "title": title,
                        "publisher": publisher,
                        "link": link,
                        "published_at": published_at,
                    }));
                }
            }
        }
    }
    out
}

async fn fetch_yahoo_calendar_and_growth(symbol: &str) -> (Option<String>, Option<String>, Option<f64>, Option<f64>) {
    if !is_safe_symbol_segment(symbol) {
        return (None, None, None, None);
    }
    let ysym = symbol.replace('.', "-");
    let encoded = urlencoding::encode(&ysym);
    let url = format!("https://query1.finance.yahoo.com/v10/finance/quoteSummary/{encoded}");
    let resp = HTTP
        .get(&url)
        .query(&[("modules", "calendarEvents,financialData")])
        .send()
        .await;
    let Ok(resp) = resp else {
        return (None, None, None, None);
    };
    if !resp.status().is_success() {
        return (None, None, None, None);
    }
    let Ok(val) = resp.json::<Value>().await else {
        return (None, None, None, None);
    };
    let Some(res) = val
        .get("quoteSummary")
        .and_then(|v| v.get("result"))
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
    else {
        return (None, None, None, None);
    };
    let earnings_date = res
        .pointer("/calendarEvents/earnings/earningsDate/0/fmt")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let ex_div = res
        .pointer("/calendarEvents/exDividendDate/fmt")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let rev_growth = res
        .pointer("/financialData/revenueGrowth/raw")
        .and_then(|v| v.as_f64())
        .map(|x| round2(x * 100.0));
    let eps_growth = res
        .pointer("/financialData/earningsGrowth/raw")
        .and_then(|v| v.as_f64())
        .map(|x| round2(x * 100.0));
    (earnings_date, ex_div, rev_growth, eps_growth)
}

fn days_until(date_str: Option<&str>) -> Option<i64> {
    let ds = date_str?;
    let target = NaiveDate::parse_from_str(ds.get(..10).unwrap_or(ds), "%Y-%m-%d").ok()?;
    let today = Utc::now().date_naive();
    Some((target - today).num_days())
}

/// Returns the next known earnings date (`YYYY-MM-DD`) for a symbol.
/// Checks local SQLite `earnings_events` first (so manually recorded or cached dates work offline/in tests),
/// then falls back to Yahoo quoteSummary for live providers.
pub async fn next_earnings_date(state: &AppState, market: Market, symbol: &str) -> Option<String> {
    let sym = symbol.trim().to_uppercase();
    if let Some((date, _src, updated_ts)) = state.ohlcv_cache.get_earnings_date(market.as_str(), &sym) {
        // Accept manual/test records unconditionally, and upstream records for 24h
        if Utc::now().timestamp() - updated_ts <= 86400 || _src == "manual" {
            return Some(date);
        }
    }
    if crate::market::provider_name(state, market) == "mock" {
        return None;
    }
    let query_sym = if market == Market::KR {
        format!("{sym}.KS")
    } else {
        sym.clone()
    };
    let (ed, _, _, _) = fetch_yahoo_calendar_and_growth(&query_sym).await;
    if let Some(ref d) = ed {
        state
            .ohlcv_cache
            .set_earnings_date(market.as_str(), &sym, d, "yahoo");
    }
    ed
}

pub async fn get_stock_research(state: &AppState, market: Market, symbol: &str) -> Value {
    let sym = symbol.trim().to_uppercase();
    let cache_key = format!("{}:{}", market.as_str(), sym);
    let is_mock = crate::market::provider_name(state, market) == "mock";
    let cache_info = state.ohlcv_cache.symbol_summary(market.as_str(), &sym);

    if is_mock {
        let macro_snap = get_macro_snapshot(state).await;
        let stored_ed = state
            .ohlcv_cache
            .get_earnings_date(market.as_str(), &sym)
            .map(|x| x.0)
            .unwrap_or_else(|| (Utc::now().date_naive() + ChronoDuration::days(12)).to_string());
        let ex_div = (Utc::now().date_naive() + ChronoDuration::days(28)).to_string();
        return json!({
            "market": market.as_str(),
            "symbol": sym,
            "source": "mock",
            "updated_at": Utc::now().to_rfc3339(),
            "earnings": {
                "next_earnings_date": stored_ed,
                "days_until_earnings": days_until(Some(&stored_ed)),
                "ex_dividend_date": ex_div,
                "revenue_growth_pct": 14.8,
                "eps_growth_pct": 21.3,
                "per": 15.2,
                "pbr": 1.65,
                "roe": 12.4,
                "dividend_yield_pct": 2.1,
                "market_cap": if market == Market::KR { 420_000_000_000_000.0 } else { 2_800_000_000_000.0 },
            },
            "news": [
                {
                    "title": format!("[리서치] {sym} 분기 실적 컨센서스 및 업황 점검"),
                    "publisher": "MightyTrade Mock Desk",
                    "link": "",
                    "published_at": Utc::now().to_rfc3339(),
                },
                {
                    "title": format!("[수급] {sym} 기관·외국인 최근 매매 동향 요약"),
                    "publisher": "MightyTrade Mock Desk",
                    "link": "",
                    "published_at": Utc::now().to_rfc3339(),
                }
            ],
            "macro": macro_snap,
            "cache": cache_info,
        });
    }

    let now = now_secs();
    if let Some(hit) = RESEARCH_CACHE.get(&cache_key) {
        if hit.0 > now {
            let mut val = hit.1.clone();
            val["macro"] = get_macro_snapshot(state).await;
            val["cache"] = cache_info;
            return val;
        }
    }

    let y_sym = if market == Market::KR {
        format!("{sym}.KS")
    } else {
        sym.clone()
    };

    // Fetch macro snapshot concurrently with stock-specific calendar, fundamentals, and news
    let (macro_snap, cal_res, fund_map, news) = tokio::join!(
        get_macro_snapshot(state),
        fetch_yahoo_calendar_and_growth(&y_sym),
        fundamentals::get_fundamentals(market.as_str(), std::slice::from_ref(&sym), false),
        async {
            if market == Market::KR {
                let kr_news = fetch_naver_kr_news(&sym).await;
                if !kr_news.is_empty() {
                    return kr_news;
                }
            }
            fetch_yahoo_news(&y_sym).await
        }
    );

    let (fetched_ed, ex_div, rev_growth, eps_growth) = cal_res;
    let stored_ed = state
        .ohlcv_cache
        .get_earnings_date(market.as_str(), &sym)
        .map(|x| x.0);
    let next_ed: Option<String> = fetched_ed.or(stored_ed);
    if let Some(ref d) = next_ed {
        state
            .ohlcv_cache
            .set_earnings_date(market.as_str(), &sym, d, "yahoo");
    }

    let f = fund_map.get(&sym);
    let out = json!({
        "market": market.as_str(),
        "symbol": sym,
        "source": if market == Market::KR { "naver+yahoo" } else { "yahoo" },
        "updated_at": Utc::now().to_rfc3339(),
        "earnings": {
            "next_earnings_date": next_ed,
            "days_until_earnings": days_until(next_ed.as_deref()),
            "ex_dividend_date": ex_div,
            "revenue_growth_pct": rev_growth,
            "eps_growth_pct": eps_growth,
            "per": f.and_then(|x| x.get("per")).and_then(|v| v.as_f64()),
            "pbr": f.and_then(|x| x.get("pbr")).and_then(|v| v.as_f64()),
            "roe": f.and_then(|x| x.get("roe")).and_then(|v| v.as_f64()),
            "dividend_yield_pct": f.and_then(|x| x.get("dividend_yield")).and_then(|v| v.as_f64()),
            "market_cap": f.and_then(|x| x.get("market_cap")).and_then(|v| v.as_f64()),
        },
        "news": news,
        "macro": macro_snap,
        "cache": cache_info,
    });

    cache_research_entry(cache_key, now + RESEARCH_TTL_SECS, now, out.clone());
    out
}

fn cache_research_entry(key: String, expires_at: f64, now: f64, val: Value) {
    if RESEARCH_CACHE.len() >= MAX_RESEARCH_CACHE {
        RESEARCH_CACHE.retain(|_, (exp, _)| *exp > now);
        if RESEARCH_CACHE.len() >= MAX_RESEARCH_CACHE {
            // Evict soonest-expiring half to cap memory without dropping the entire working set
            let mut entries: Vec<(String, f64)> = RESEARCH_CACHE
                .iter()
                .map(|r| (r.key().clone(), r.value().0))
                .collect();
            entries.sort_by(|a, b| a.1.total_cmp(&b.1));
            let drop_count = (entries.len() / 2).max(1);
            for (k, _) in entries.into_iter().take(drop_count) {
                RESEARCH_CACHE.remove(&k);
            }
        }
    }
    RESEARCH_CACHE.insert(key, (expires_at, val));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn research_cache_prunes_expired_and_caps_memory_growth() {
        RESEARCH_CACHE.clear();
        let now = 10_000.0;
        // Fill past MAX_RESEARCH_CACHE with half expired and half active
        for i in 0..(MAX_RESEARCH_CACHE + 120) {
            let exp = if i < 200 {
                now - 10.0 // already expired
            } else {
                now + 100.0 + i as f64 // active, monotonically newer expiry
            };
            cache_research_entry(format!("TEST:{i}"), exp, now, json!({ "i": i }));
            assert!(
                RESEARCH_CACHE.len() <= MAX_RESEARCH_CACHE,
                "RESEARCH_CACHE exceeded cap: {} > {}",
                RESEARCH_CACHE.len(),
                MAX_RESEARCH_CACHE
            );
        }
        // Expired entries must have been pruned and freshest entries retained
        assert!(RESEARCH_CACHE.get("TEST:0").is_none());
        let newest_key = format!("TEST:{}", MAX_RESEARCH_CACHE + 119);
        assert!(RESEARCH_CACHE.get(&newest_key).is_some());
        RESEARCH_CACHE.clear();
    }
}
