//! Read-only disclosures, annual accounts, U.S. Treasury yields and BLS statistics.
mod bls;
mod cache;
mod dart;
mod sec;
mod transport;
mod treasury;

use super::{is_live_provider, models::Market, provider_name};
use crate::state::AppState;
use cache::{Cache, Hit};
use chrono::{Datelike, Duration, NaiveDate, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use transport::{Request, Transport};

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Failure {
    #[serde(rename = "not_configured")]
    Configuration,
    NotFound,
    Unavailable,
    RateLimited,
    Busy,
}

#[derive(Debug, Serialize)]
struct Filing {
    filed: NaiveDate,
    kind: String,
    title: String,
    details: String,
    amended: bool,
    url: Option<String>,
}

fn ordered(mut items: Vec<Filing>) -> Vec<Filing> {
    items.sort_by_key(|v| std::cmp::Reverse(v.filed));
    let mut seen = HashSet::new();
    items.retain(|v| seen.insert(v.url.clone()));
    items.truncate(40);
    items
}

#[derive(Debug, Serialize, Default)]
struct Annual {
    period_end: Option<NaiveDate>,
    filed: Option<NaiveDate>,
    url: Option<String>,
    revenue: Option<f64>,
    operating_income: Option<f64>,
    net_income: Option<f64>,
    operating_cash_flow: Option<f64>,
    assets: Option<f64>,
    liabilities: Option<f64>,
    equity: Option<f64>,
}

impl Annual {
    fn coverage(&self) -> usize {
        [
            self.revenue,
            self.operating_income,
            self.net_income,
            self.operating_cash_flow,
            self.assets,
            self.liabilities,
            self.equity,
        ]
        .iter()
        .flatten()
        .count()
    }
}

#[derive(Debug, Serialize)]
struct Statement {
    currency: &'static str,
    basis: &'static str,
    periods: Vec<Annual>,
}

fn source(market: Market) -> &'static str {
    match market {
        Market::KR => "dart",
        Market::US => "sec",
    }
}

fn feed<T: Serialize>(provider: &str, result: Result<Hit<T>, Failure>) -> Value {
    match result {
        Ok(hit) => json!({
            "source": provider, "status": if hit.stale { "stale" } else { "ready" },
            "received_at": hit.received, "data": hit.value.as_ref(),
        }),
        Err(reason) => json!({
            "source": provider, "status": reason, "received_at": null, "data": null,
        }),
    }
}

fn mock<T: Serialize>(data: T) -> Value {
    json!({ "source": "mock", "status": "mock", "received_at": Utc::now(), "data": data })
}

pub struct OfficialFeeds {
    remote: Box<dyn Transport>,
    index: Cache<HashMap<String, String>>,
    filings: Cache<Vec<Filing>>,
    accounts: Cache<Option<Statement>>,
    rates: Cache<treasury::Curve>,
    economy: Cache<bls::Economy>,
    // Limit concurrent parsing of large SEC company-facts and DART corporate directories.
    documents: tokio::sync::Semaphore,
}

enum Issuer {
    Sec(u64),
    Dart(String),
}

impl OfficialFeeds {
    pub fn new(testing: bool) -> Result<Self, String> {
        Ok(Self::with_transport(Box::new(transport::Live::new(
            testing,
        )?)))
    }

    fn with_transport(remote: Box<dyn Transport>) -> Self {
        Self {
            remote,
            index: Cache::new(2, 86_400, 86_400),
            filings: Cache::new(256, 300, 86_400),
            accounts: Cache::new(256, 6 * 3600, 7 * 86_400),
            rates: Cache::new(1, 1800, 86_400),
            economy: Cache::new(1, 2 * 3600, 7 * 86_400),
            documents: tokio::sync::Semaphore::new(2),
        }
    }

    async fn issuer(&self, market: Market, symbol: &str) -> Result<Issuer, Failure> {
        if !self.remote.configured(market) {
            return Err(Failure::Configuration);
        }
        let directory = self
            .index
            .get(source(market), || async {
                let request = if market == Market::KR {
                    Request::DartIndex
                } else {
                    Request::SecIndex
                };
                let bytes = self.remote.fetch(request).await?;
                tokio::task::spawn_blocking(move || match market {
                    Market::KR => dart::index(bytes),
                    Market::US => sec::index(
                        &serde_json::from_slice(&bytes).map_err(|_| Failure::Unavailable)?,
                    ),
                })
                .await
                .map_err(|_| Failure::Unavailable)?
            })
            .await?;
        let key = symbol.replace('.', "-");
        let code = directory.value.get(&key).ok_or(Failure::NotFound)?;
        match market {
            Market::KR => Ok(Issuer::Dart(code.clone())),
            Market::US => Ok(Issuer::Sec(code.parse().map_err(|_| Failure::Unavailable)?)),
        }
    }

    async fn load_filings(&self, market: Market, symbol: &str) -> Result<Vec<Filing>, Failure> {
        let issuer = self.issuer(market, symbol).await?;
        let today = market.local_date(Utc::now());
        let request = match &issuer {
            Issuer::Sec(id) => Request::SecSubmissions(*id),
            Issuer::Dart(corp) => Request::DartFilings {
                corp,
                start: (today - Duration::days(365)).format("%Y%m%d").to_string(),
                end: today.format("%Y%m%d").to_string(),
            },
        };
        let bytes = self.remote.fetch(request).await?;
        let payload = serde_json::from_slice(&bytes).map_err(|_| Failure::Unavailable)?;
        let mut rows = match issuer {
            Issuer::Sec(id) => sec::filings(&payload, id)?,
            Issuer::Dart(corp) => dart::filings(&payload, &corp, symbol)?,
        };
        rows.retain(|v| v.filed <= today && (today - v.filed).num_days() <= 365);
        Ok(rows)
    }

    async fn load_accounts(
        &self,
        market: Market,
        symbol: &str,
    ) -> Result<Option<Statement>, Failure> {
        match self.issuer(market, symbol).await? {
            Issuer::Sec(id) => {
                let _permit = self.documents.try_acquire().map_err(|_| Failure::Busy)?;
                let bytes = self.remote.fetch(Request::SecFacts(id)).await?;
                tokio::task::spawn_blocking(move || {
                    let payload =
                        serde_json::from_slice(&bytes).map_err(|_| Failure::Unavailable)?;
                    sec::accounts(&payload, id)
                })
                .await
                .map_err(|_| Failure::Unavailable)?
            }
            Issuer::Dart(corp) => {
                let last_year = market.local_date(Utc::now()).year() - 1;
                for year in [last_year, last_year - 1] {
                    let bytes = self
                        .remote
                        .fetch(Request::DartAccounts { corp: &corp, year })
                        .await?;
                    let payload =
                        serde_json::from_slice(&bytes).map_err(|_| Failure::Unavailable)?;
                    let statement = dart::accounts(&payload, &corp, year)?;
                    if statement.is_some() {
                        return Ok(statement);
                    }
                }
                Ok(None)
            }
        }
    }

    async fn company(&self, market: Market, symbol: &str, financials: bool) -> Value {
        let key = format!("{}:{symbol}", market.as_str());
        if financials {
            feed(
                source(market),
                self.accounts
                    .get(&key, || self.load_accounts(market, symbol))
                    .await,
            )
        } else {
            feed(
                source(market),
                self.filings
                    .get(&key, || self.load_filings(market, symbol))
                    .await,
            )
        }
    }
}

fn example_accounts(market: Market, today: NaiveDate) -> Statement {
    let scale = if market == Market::KR {
        1_000_000_000.0
    } else {
        1_000_000.0
    };
    let periods = (1..=3)
        .map(|n| {
            let year = today.year() - n;
            let annual = (14 - n) as f64 * scale;
            Annual {
                period_end: NaiveDate::from_ymd_opt(year, 12, 31),
                revenue: Some(annual * 92.0),
                operating_income: Some(annual * 15.0),
                net_income: Some(annual * 9.0),
                assets: Some(annual * 80.0),
                liabilities: Some(annual * 35.0),
                equity: Some(annual * 45.0),
                operating_cash_flow: (market == Market::US).then_some(annual * 10.0),
                ..Annual::default()
            }
        })
        .collect();
    Statement {
        currency: if market == Market::KR { "KRW" } else { "USD" },
        basis: "모의 재무제표",
        periods,
    }
}

pub async fn company(state: &AppState, market: Market, symbol: &str, financials: bool) -> Value {
    let today = market.local_date(Utc::now());
    let mut out = if !is_live_provider(&provider_name(state, market)) {
        if financials {
            mock(example_accounts(market, today))
        } else {
            mock([Filing {
                filed: today - Duration::days(3),
                kind: "정기".into(),
                title: format!("[예시] {symbol} 분기 보고서"),
                details: "모의 화면용 자료".into(),
                amended: false,
                url: None,
            }])
        }
    } else {
        state
            .official_feeds
            .company(market, symbol, financials)
            .await
    };
    out["market"] = json!(market);
    out["symbol"] = json!(symbol);
    out["search_url"] = json!(match market {
        Market::KR =>
            format!("https://dart.fss.or.kr/dsab001/main.do?autoSearch=true&textCrpNm={symbol}"),
        Market::US => format!(
            "https://www.sec.gov/edgar/browse/?CIK={}&owner=exclude",
            symbol.replace('.', "-")
        ),
    });
    out
}

fn public_feeds_enabled(state: &AppState) -> bool {
    [Market::KR, Market::US]
        .iter()
        .any(|&m| is_live_provider(&provider_name(state, m)))
}

pub async fn economy(state: &AppState) -> Value {
    let today = Market::US.local_date(Utc::now());
    if !public_feeds_enabled(state) {
        return mock(bls::example(today));
    }
    let feeds = &state.official_feeds;
    feed(
        "bls",
        feeds
            .economy
            .get("monthly", || bls::load(feeds.remote.as_ref(), today))
            .await,
    )
}

pub async fn rates(state: &AppState) -> Value {
    let today = Market::US.local_date(Utc::now());
    if !public_feeds_enabled(state) {
        return mock(treasury::example(today));
    }
    let feeds = &state.official_feeds;
    feed(
        "treasury",
        feeds
            .rates
            .get("daily", || treasury::load(feeds.remote.as_ref(), today))
            .await,
    )
}

#[cfg(test)]
mod tests;
