use super::Failure;
use crate::market::models::Market;
use crate::market::public_http::read_limited;
use async_trait::async_trait;
use reqwest::{header::HeaderValue, Client, RequestBuilder, StatusCode};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Semaphore};

pub(super) enum Request<'a> {
    Bls,
    Treasury {
        month: String,
    },
    SecIndex,
    SecSubmissions(u64),
    SecFacts(u64),
    DartIndex,
    DartFilings {
        corp: &'a str,
        start: String,
        end: String,
    },
    DartAccounts {
        corp: &'a str,
        year: i32,
    },
}

#[async_trait]
pub(super) trait Transport: Send + Sync {
    fn configured(&self, market: Market) -> bool;
    async fn fetch(&self, request: Request<'_>) -> Result<Vec<u8>, Failure>;
}

struct Gate {
    next: Mutex<Instant>,
    active: Semaphore,
    spacing: Duration,
}

impl Gate {
    fn new() -> Self {
        Self::paced(Duration::from_millis(250))
    }

    fn paced(spacing: Duration) -> Self {
        Self {
            spacing,
            next: Mutex::new(Instant::now()),
            active: Semaphore::new(3),
        }
    }

    async fn download(
        &self,
        builder: RequestBuilder,
        max_bytes: usize,
    ) -> Result<Vec<u8>, Failure> {
        let _permit = tokio::time::timeout(Duration::from_secs(2), self.active.acquire())
            .await
            .map_err(|_| Failure::Busy)?
            .map_err(|_| Failure::Busy)?;
        {
            // At most four starts a second per provider, with a shared pause on 429.
            let mut next = self.next.lock().await;
            let delay = next.saturating_duration_since(Instant::now());
            if delay > Duration::from_millis(300) {
                return Err(Failure::RateLimited);
            }
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            *next = Instant::now() + self.spacing;
        }
        // Request URLs can contain the DART key. Never log or expose the reqwest error/body.
        let response = builder.send().await.map_err(|_| Failure::Unavailable)?;
        match response.status() {
            StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN => {
                let seconds = response
                    .headers()
                    .get("retry-after")
                    .and_then(|h| h.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(120)
                    .clamp(60, 3600);
                let mut next = self.next.lock().await;
                *next = (*next).max(Instant::now() + Duration::from_secs(seconds));
                return Err(Failure::RateLimited);
            }
            StatusCode::NOT_FOUND => return Err(Failure::NotFound),
            _ => {}
        }
        read_limited(response, max_bytes)
            .await
            .ok_or(Failure::Unavailable)
    }
}

// Credentials are private, read once at startup, and deliberately excluded from Debug and responses.
pub(super) struct Live {
    http: Client,
    sec_contact: Option<HeaderValue>,
    dart_key: Option<String>,
    sec: Gate,
    dart: Gate,
    treasury: Gate,
    bls: Gate,
}

impl Live {
    pub fn new(testing: bool) -> Result<Self, String> {
        let setting = |name| {
            if testing {
                None
            } else {
                std::env::var(name)
                    .ok()
                    .map(|v| v.trim().to_owned())
                    .filter(|s| !s.is_empty())
            }
        };
        let sec_contact = setting("SEC_USER_AGENT")
            .filter(|s| s.len() <= 200 && s.contains('@'))
            .and_then(|s| HeaderValue::from_str(&s).ok());
        let dart_key = setting("OPENDART_API_KEY")
            .filter(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_alphanumeric()));
        Ok(Self {
            http: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(12))
                .connect_timeout(Duration::from_secs(4))
                .user_agent(concat!("MightyTrade/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|_| "공개 자료 조회를 준비하지 못했습니다.".to_owned())?,
            sec_contact,
            dart_key,
            sec: Gate::new(),
            dart: Gate::new(),
            treasury: Gate::new(),
            // The anonymous BLS limit is 25 queries per day. Pace failures and cancellations too.
            bls: Gate::paced(Duration::from_secs(75 * 60)),
        })
    }

    fn sec_get(&self, url: &str) -> Result<RequestBuilder, Failure> {
        let contact = self.sec_contact.clone().ok_or(Failure::Configuration)?;
        Ok(self
            .http
            .get(url)
            .header(reqwest::header::USER_AGENT, contact))
    }

    fn dart_get(&self, endpoint: &str) -> Result<RequestBuilder, Failure> {
        let key = self.dart_key.as_deref().ok_or(Failure::Configuration)?;
        Ok(self
            .http
            .get(format!("https://opendart.fss.or.kr/api/{endpoint}"))
            .query(&[("crtfc_key", key)]))
    }
}

#[async_trait]
impl Transport for Live {
    fn configured(&self, market: Market) -> bool {
        match market {
            Market::US => self.sec_contact.is_some(),
            Market::KR => self.dart_key.is_some(),
        }
    }

    async fn fetch(&self, request: Request<'_>) -> Result<Vec<u8>, Failure> {
        const MIB: usize = 1024 * 1024;
        let is_dart = matches!(
            &request,
            Request::DartIndex | Request::DartFilings { .. } | Request::DartAccounts { .. }
        );
        let (gate, req, max) = match request {
            Request::Bls => (
                &self.bls,
                self.http.post("https://api.bls.gov/publicAPI/v1/timeseries/data/")
                    .json(&serde_json::json!({ "seriesid": super::bls::IDS })),
                MIB,
            ),
            Request::Treasury { month } => (
                &self.treasury,
                self.http.get("https://home.treasury.gov/resource-center/data-chart-center/interest-rates/pages/xml")
                    .query(&[("data", "daily_treasury_yield_curve"), ("field_tdr_date_value_month", month.as_str())]),
                MIB,
            ),
            Request::SecIndex => (&self.sec, self.sec_get("https://www.sec.gov/files/company_tickers.json")?, 4*MIB),
            Request::SecSubmissions(cik) => (
                &self.sec,
                self.sec_get(&format!("https://data.sec.gov/submissions/CIK{cik:010}.json"))?,
                4*MIB,
            ),
            Request::SecFacts(cik) => (
                &self.sec,
                self.sec_get(&format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{cik:010}.json"))?,
                12*MIB,
            ),
            Request::DartIndex => (&self.dart, self.dart_get("corpCode.xml")?, 16*MIB),
            Request::DartFilings { corp, start, end } => (
                &self.dart,
                self.dart_get("list.json")?.query(&[
                    ("corp_code", corp), ("bgn_de", start.as_str()), ("end_de", end.as_str()),
                    ("sort", "date"), ("sort_mth", "desc"), ("page_count", "40"),
                ]),
                MIB,
            ),
            Request::DartAccounts { corp, year } => (
                &self.dart,
                self.dart_get("fnlttSinglAcnt.json")?.query(&[
                    ("corp_code", corp), ("bsns_year", year.to_string().as_str()), ("reprt_code", "11011"),
                ]),
                2*MIB,
            ),
        };
        let bytes = gate.download(req, max).await?;
        if is_dart && bytes.len() < 4096 {
            // OpenDART can return HTTP 200 with an API-level quota or key error.
            let status = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| v["status"].as_str().map(str::to_owned));
            match status.as_deref() {
                Some("020") => {
                    *self.dart.next.lock().await = Instant::now() + Duration::from_secs(600);
                    return Err(Failure::RateLimited);
                }
                Some("010" | "011" | "012") => return Err(Failure::Configuration),
                _ => {}
            }
        }
        Ok(bytes)
    }
}
