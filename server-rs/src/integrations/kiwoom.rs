//! Kiwoom Securities Official REST API client (`openapi.kiwoom.com`).
//!
//! Supports both live (`https://api.kiwoom.com`) and official mock (`https://mockapi.kiwoom.com`)
//! environments, OAuth2 (`au10001`) shared encrypted token caching, per-client rate limiting,
//! unified canonical broker request translation (KR + US stocks), and WebSocket condition search.

use async_trait::async_trait;
use chrono::{
    DateTime, Datelike, Duration as ChronoDuration, FixedOffset, NaiveDate, NaiveDateTime,
    TimeZone, Utc, Weekday,
};
use dashmap::DashMap;
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex as SyncMutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex as AsyncMutex;
use tokio_tungstenite::tungstenite::Message;

use crate::crypto::Crypto;
use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;
use crate::storage::Store;

pub const KIWOOM_LIVE_URL: &str = "https://api.kiwoom.com";
pub const KIWOOM_MOCK_URL: &str = "https://mockapi.kiwoom.com";
pub const KIWOOM_LIVE_WS_URL: &str = "wss://api.kiwoom.com:10000/api/dostk/websocket";
pub const KIWOOM_MOCK_WS_URL: &str = "wss://mockapi.kiwoom.com:10000/api/dostk/websocket";
pub const KIWOOM_LIVE_US_WS_URL: &str = "wss://api.kiwoom.com:10000/api/us/websocket";
pub const KIWOOM_MOCK_US_WS_URL: &str = "wss://mockapi.kiwoom.com:10000/api/us/websocket";
pub const KIWOOM_TOKENS: &str = "integration_tokens";
pub const KIWOOM_LIVE_MAX_RPS: usize = 3;
pub const KIWOOM_MOCK_MAX_RPS: usize = 2;
const KIWOOM_RATE_WINDOW_MS: u64 = 1100;
const KIWOOM_MAX_ATTEMPTS: usize = 4;
const KIWOOM_MAX_RETRY_AFTER_SECS: f64 = 5.0;
const TOKEN_MARGIN_SECS: f64 = 300.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoldingsPurpose {
    Display,
    SellCheck,
}

impl HoldingsPurpose {
    fn quantity(self, raw: Option<&Value>) -> Option<f64> {
        match self {
            Self::Display => parse_kiwoom_signed(raw).filter(|n| *n >= 0.0),
            Self::SellCheck => parse_kiwoom_abs(raw),
        }
    }
}

fn parse_rps_env(var: &str, default: usize) -> usize {
    std::env::var(var)
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|n| n.clamp(1, 20))
        .unwrap_or(default)
}

pub fn kiwoom_max_rps(is_mock: bool) -> usize {
    if is_mock {
        parse_rps_env("KIWOOM_MOCK_MAX_RPS", KIWOOM_MOCK_MAX_RPS)
    } else {
        parse_rps_env("KIWOOM_LIVE_MAX_RPS", KIWOOM_LIVE_MAX_RPS)
    }
}

pub fn kiwoom_min_gap(max_per_window: usize, window: Duration) -> Duration {
    let rps = max_per_window.max(1) as u64;
    let ms = window.as_millis() as u64;
    Duration::from_millis(ms.saturating_add(rps - 1) / rps)
}

/// Sliding-window + minimum-spacing + shared-cooldown rate limiter for Kiwoom REST API.
///
/// Guarantees at most `max_per_window` requests inside any rolling `window` (default:
/// live 3 req / 1100ms with 367ms min gap; mock 2 req / 1100ms with 550ms min gap)
/// and broadcasts 429/rate-limit cooldowns instantaneously across concurrent callers.
#[derive(Debug)]
pub struct KiwoomRateLimiter {
    max_per_window: usize,
    window: Duration,
    min_gap: Duration,
    recent: AsyncMutex<VecDeque<Instant>>,
    cooldown_until: SyncMutex<Option<Instant>>,
}

impl KiwoomRateLimiter {
    pub fn new(max_per_window: usize, window: Duration) -> Self {
        let max_per_window = max_per_window.max(1);
        let min_gap = kiwoom_min_gap(max_per_window, window);
        Self {
            max_per_window,
            window,
            min_gap,
            recent: AsyncMutex::new(VecDeque::with_capacity(max_per_window + 1)),
            cooldown_until: SyncMutex::new(None),
        }
    }

    pub fn for_env(is_mock: bool) -> Self {
        Self::new(
            kiwoom_max_rps(is_mock),
            Duration::from_millis(KIWOOM_RATE_WINDOW_MS),
        )
    }

    pub fn max_per_window(&self) -> usize {
        self.max_per_window
    }

    pub fn min_gap(&self) -> Duration {
        self.min_gap
    }

    fn cooldown_remaining(&self, now: Instant) -> Duration {
        let Ok(mut guard) = self.cooldown_until.lock() else {
            return Duration::ZERO;
        };
        match *guard {
            Some(until) if until > now => until.saturating_duration_since(now),
            Some(_) => {
                *guard = None;
                Duration::ZERO
            }
            None => Duration::ZERO,
        }
    }

    /// Push back all queued and upcoming callers sharing this Kiwoom key after a 429 / return_code=5.
    pub fn penalize(&self, wait: Duration) {
        if wait.is_zero() {
            return;
        }
        let until = Instant::now() + wait;
        if let Ok(mut guard) = self.cooldown_until.lock() {
            *guard = Some(match *guard {
                Some(prev) if prev > until => prev,
                _ => until,
            });
        }
    }

    pub async fn acquire(&self) {
        let mut recent = self.recent.lock().await;
        loop {
            let now = Instant::now();
            while recent
                .front()
                .is_some_and(|t| now.saturating_duration_since(*t) >= self.window)
            {
                recent.pop_front();
            }
            let w_cd = self.cooldown_remaining(now);
            let w_gap = recent
                .back()
                .map(|last| self.min_gap.saturating_sub(now.saturating_duration_since(*last)))
                .unwrap_or(Duration::ZERO);
            let w_win = if recent.len() >= self.max_per_window {
                recent
                    .front()
                    .map(|oldest| {
                        self.window
                            .saturating_sub(now.saturating_duration_since(*oldest))
                    })
                    .unwrap_or(Duration::ZERO)
            } else {
                Duration::ZERO
            };
            let wait = w_cd.max(w_gap).max(w_win);
            if wait.is_zero() {
                recent.push_back(now);
                return;
            }
            tokio::time::sleep(wait).await;
        }
    }
}

fn shared_kiwoom_limiter(tok_id: &str, is_mock: bool) -> Arc<KiwoomRateLimiter> {
    static LIMITERS: OnceLock<DashMap<String, Arc<KiwoomRateLimiter>>> = OnceLock::new();
    let map = LIMITERS.get_or_init(DashMap::new);
    map.entry(tok_id.to_string())
        .or_insert_with(|| Arc::new(KiwoomRateLimiter::for_env(is_mock)))
        .clone()
}

pub fn is_kiwoom_rate_limit(status: u16, ret_code: i64, msg: &str) -> bool {
    if status == 429 || ret_code == 5 {
        return true;
    }
    let lower = msg.to_lowercase();
    msg.contains("허용된 요청")
        || msg.contains("요청 개수")
        || msg.contains("요청개수")
        || msg.contains("호출 횟수")
        || msg.contains("호출횟수")
        || msg.contains("유량")
        || msg.contains("초당")
        || msg.contains("조회 제한")
        || msg.contains("조회제한")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
}

fn rate_limit_backoff(attempt: usize, retry_after_secs: Option<f64>) -> Duration {
    let exp_ms = match attempt {
        0 => 1_000,
        1 => 2_000,
        _ => 3_500,
    };
    let base = Duration::from_millis(exp_ms);
    let from_hdr = retry_after_secs
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| Duration::from_secs_f64(s.min(KIWOOM_MAX_RETRY_AFTER_SECS)));
    from_hdr.map_or(base, |h| h.max(base))
}

fn is_fatal_kiwoom_err(e: &ApiError) -> bool {
    e.status == 429
        || e.code == "kiwoom_rate_limited"
        || e.code == "kiwoom_unreachable"
        || e.code == "kiwoom_retry_exhausted"
        || e.code.starts_with("kiwoom_auth_")
}

#[async_trait]
pub trait KiwoomHttpOverride: Send + Sync {
    async fn tr_post(
        &self,
        is_mock: bool,
        path: &str,
        api_id: &str,
        body: &Value,
        cont_yn: &str,
        next_key: &str,
    ) -> ApiResult<Value>;

    async fn verify(&self, _is_mock: bool, _appkey: &str, _secretkey: &str) -> ApiResult<()> {
        Ok(())
    }

    async fn ws_conditions(&self, _is_mock: bool) -> ApiResult<Vec<(String, String)>> {
        Ok(vec![])
    }

    async fn ws_condition_matches(&self, _is_mock: bool, _seq: &str) -> ApiResult<Vec<Value>> {
        Ok(vec![])
    }
}

pub fn kiwoom_token_id(appkey: &str, is_mock: bool) -> String {
    let prefix = if is_mock { "mock" } else { "live" };
    let digest = Sha256::digest(format!("{prefix}:{appkey}").as_bytes());
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!("kiwoom_{prefix}_{hex}")
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub fn parse_kiwoom_signed(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    if let Some(f) = val.as_f64() {
        return f.is_finite().then_some(f);
    }
    let s = val.as_str()?.trim().replace(',', "");
    if s.is_empty() {
        return None;
    }
    let clean = s.trim_start_matches('+');
    clean.parse::<f64>().ok().filter(|f| f.is_finite())
}

pub fn parse_kiwoom_abs(v: Option<&Value>) -> Option<f64> {
    parse_kiwoom_signed(v).map(|f| f.abs())
}

pub fn strip_kr_prefix(raw: &str) -> String {
    let s = raw.trim().to_uppercase();
    if s.len() == 7 && (s.starts_with('A') || s.starts_with('J') || s.starts_with('Q')) {
        let rest = &s[1..];
        if rest.chars().all(|c| c.is_ascii_digit()) {
            return rest.to_string();
        }
    }
    s
}

pub fn is_kr_symbol(sym: &str) -> bool {
    sym.len() == 6 && sym.chars().all(|c| c.is_ascii_digit())
}

fn verify_stock_code(row: &Value, expected: &str, domestic: bool) -> ApiResult<()> {
    if row["stk_cd"].is_null() {
        return Ok(());
    }
    let code = row["stk_cd"].as_str().unwrap_or("").trim();
    if code.eq_ignore_ascii_case(expected)
        || (domestic && expected.len() == 6 && code.len() == 7
            && code.starts_with(['A', 'J', 'Q']) && code[1..].eq_ignore_ascii_case(expected))
    {
        return Ok(());
    }
    Err(ApiError::bad_gateway(
        "kiwoom_symbol_mismatch",
        "키움증권에서 받은 종목 코드가 요청한 종목과 다릅니다.",
    ))
}

pub fn guess_us_exch(symbol: &str) -> &'static str {
    const AMEX_ETFS: &[&str] = &[
        "SPY", "VOO", "VTI", "SCHD", "JEPI", "JEPQ", "GLD", "SLV", "DBC", "XLE", "XLF", "XLK",
        "XLV", "XLI", "XLP", "XLY", "XLU", "XLB", "XLRE", "XLC", "BIL", "SGOV", "USO", "VNQ",
        "EFA", "EEM", "VEA", "VWO", "AGG", "LQD", "HYG", "TIP", "SOXL", "SOXS", "DIA", "IWM",
        "ARKK",
    ];
    const NYSE_SYMS: &[&str] = &[
        "BRK.B", "JPM", "V", "MA", "KO", "PG", "XOM", "JNJ", "WMT", "BAC", "DIS", "TSM", "UNH",
        "LLY", "ORCL", "IBM", "GE", "CAT", "BA", "NKE", "HD", "CVX", "ABBV", "MRK", "PFE", "MCD",
        "CRM", "ACN", "TMO", "ABT", "PLTR", "UBER", "SPOT", "SNOW",
    ];
    if AMEX_ETFS.contains(&symbol) {
        "NA"
    } else if NYSE_SYMS.contains(&symbol) {
        "NY"
    } else {
        "ND"
    }
}

fn parse_expires_dt(raw: &str) -> Option<f64> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 14 {
        return None;
    }
    let dt = NaiveDateTime::parse_from_str(&digits[..14], "%Y%m%d%H%M%S").ok()?;
    let kst = FixedOffset::east_opt(9 * 3600)?;
    let aware = kst.from_local_datetime(&dt).single()?;
    Some(aware.timestamp() as f64)
}

fn first_str<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(|v| v.as_str()) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    None
}

fn first_arr<'a>(obj: &'a Value, keys: &[&str]) -> &'a [Value] {
    for k in keys {
        if let Some(arr) = obj.get(*k).and_then(|v| v.as_array()) {
            return arr.as_slice();
        }
    }
    &[]
}

fn order_page(
    page: ApiResult<(Value, String, String)>,
    keys: &[&str],
    market: &str,
    warnings: &mut Vec<String>,
) -> Option<Value> {
    match page {
        Ok((data, more, _)) if keys.iter().any(|key| data[*key].is_array()) => {
            if more == "Y" {
                warnings.push(format!("키움 {market} 주문은 첫 페이지까지 표시됩니다. 나머지는 증권사에서 확인하세요."));
            }
            Some(data)
        }
        _ => {
            warnings.push(format!("키움 {market} 주문을 불러오지 못했습니다. 증권사에서 해당 시장의 주문을 확인하세요."));
            None
        }
    }
}

fn order_side(raw: &str) -> &'static str {
    if raw.contains("매도") || raw.eq_ignore_ascii_case("SELL") {
        "SELL"
    } else if raw.contains("매수") || raw.eq_ignore_ascii_case("BUY") {
        "BUY"
    } else {
        "UNKNOWN"
    }
}

fn order_number(receipt: &Value) -> ApiResult<&str> {
    first_str(receipt, &["ord_no", "order_no", "odno"]).ok_or_else(||
        ApiError::conflict("order_unconfirmed", "키움 접수 번호를 확인할 수 없습니다. 다시 요청하기 전에 증권사 내역을 확인하세요."))
}

fn find_order(list: &Value, id: &str) -> ApiResult<Option<Value>> {
    let mut matches = first_arr(list, &["orders"]).iter().filter(|row| row["orderId"] == id);
    let first = matches.next();
    if matches.next().is_some() {
        return Err(ApiError::conflict("ambiguous_order", "같은 주문 번호가 여러 건입니다. 증권사에서 종목과 주문 번호를 확인하세요."));
    }
    if first.is_none() && list["warnings"].as_array().is_some_and(|rows| !rows.is_empty()) {
        return Err(ApiError::bad_gateway("order_lookup_incomplete", "일부 주문을 확인하지 못했습니다. 증권사 주문 내역을 확인하세요."));
    }
    Ok(first.cloned())
}

fn parse_yyyymmdd_utc(raw: &str) -> Option<String> {
    let d: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() < 8 {
        return None;
    }
    let nd = NaiveDate::parse_from_str(&d[..8], "%Y%m%d").ok()?;
    Some(format!("{nd}T00:00:00Z"))
}

fn parse_kst_minute_rfc3339(raw: &str) -> Option<String> {
    let d: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() < 12 {
        return None;
    }
    let padded = if d.len() >= 14 {
        d[..14].to_string()
    } else {
        format!("{}00", &d[..12])
    };
    let ndt = NaiveDateTime::parse_from_str(&padded, "%Y%m%d%H%M%S").ok()?;
    let kst = FixedOffset::east_opt(9 * 3600)?;
    let aware = kst.from_local_datetime(&ndt).single()?;
    Some(aware.with_timezone(&Utc).to_rfc3339())
}

fn parse_us_et_minute_rfc3339(raw: &str) -> Option<String> {
    let d: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() < 12 {
        return None;
    }
    let padded = if d.len() >= 14 {
        d[..14].to_string()
    } else {
        format!("{}00", &d[..12])
    };
    let ndt = NaiveDateTime::parse_from_str(&padded, "%Y%m%d%H%M%S").ok()?;
    let et = us_eastern_offset_local(ndt);
    let aware = et.from_local_datetime(&ndt).single()?;
    Some(aware.with_timezone(&Utc).to_rfc3339())
}

fn nth_weekday_of_month(year: i32, month: u32, wd: Weekday, n: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    let diff = (wd.num_days_from_monday() + 7 - first.weekday().num_days_from_monday()) % 7;
    first + ChronoDuration::days((diff + 7 * (n - 1)) as i64)
}

fn last_weekday_of_month(year: i32, month: u32, wd: Weekday) -> NaiveDate {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let last = NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - ChronoDuration::days(1);
    let diff = (last.weekday().num_days_from_monday() + 7 - wd.num_days_from_monday()) % 7;
    last - ChronoDuration::days(diff as i64)
}

fn easter_sunday(year: i32) -> NaiveDate {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = ((h + l - 7 * m + 114) / 31) as u32;
    let day = (((h + l - 7 * m + 114) % 31) + 1) as u32;
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn observed_us_fixed(year: i32, month: u32, day: u32) -> NaiveDate {
    let d = NaiveDate::from_ymd_opt(year, month, day).unwrap();
    match d.weekday() {
        Weekday::Sat => d - ChronoDuration::days(1),
        Weekday::Sun => d + ChronoDuration::days(1),
        _ => d,
    }
}

fn us_dst_dates(year: i32) -> (NaiveDate, NaiveDate) {
    // Energy Policy Act rules: 2nd Sunday of March to 1st Sunday of November
    let start = nth_weekday_of_month(year, 3, Weekday::Sun, 2);
    let end = nth_weekday_of_month(year, 11, Weekday::Sun, 1);
    (start, end)
}

/// Exact UTC-aware US Eastern offset (`EDT -04:00` vs `EST -05:00`).
/// DST transitions occur at 02:00 EST (07:00 UTC) and 02:00 EDT (06:00 UTC).
pub fn us_eastern_offset_utc(utc: DateTime<Utc>) -> FixedOffset {
    let (start_d, end_d) = us_dst_dates(utc.year());
    let start_utc = Utc.from_utc_datetime(&start_d.and_hms_opt(7, 0, 0).unwrap());
    let end_utc = Utc.from_utc_datetime(&end_d.and_hms_opt(6, 0, 0).unwrap());
    let hrs = if utc >= start_utc && utc < end_utc { -4 } else { -5 };
    FixedOffset::east_opt(hrs * 3600).unwrap()
}

fn us_eastern_offset_local(ndt: NaiveDateTime) -> FixedOffset {
    let (start_d, end_d) = us_dst_dates(ndt.year());
    let start_local = start_d.and_hms_opt(2, 0, 0).unwrap();
    let end_local = end_d.and_hms_opt(2, 0, 0).unwrap();
    let hrs = if ndt >= start_local && ndt < end_local { -4 } else { -5 };
    FixedOffset::east_opt(hrs * 3600).unwrap()
}

/// Official NYSE / NASDAQ full-day market holidays.
pub fn is_us_market_holiday(d: NaiveDate) -> bool {
    let y = d.year();
    // New Year's Day (NYSE Rule 7.2: if Jan 1 is Saturday, Fri Dec 31 is NOT closed)
    let jan1 = NaiveDate::from_ymd_opt(y, 1, 1).unwrap();
    let new_years = match jan1.weekday() {
        Weekday::Sat => None,
        Weekday::Sun => Some(NaiveDate::from_ymd_opt(y, 1, 2).unwrap()),
        _ => Some(jan1),
    };
    if new_years == Some(d) {
        return true;
    }
    let mlk = nth_weekday_of_month(y, 1, Weekday::Mon, 3);
    let presidents = nth_weekday_of_month(y, 2, Weekday::Mon, 3);
    let good_friday = easter_sunday(y) - ChronoDuration::days(2);
    let memorial = last_weekday_of_month(y, 5, Weekday::Mon);
    let juneteenth = observed_us_fixed(y, 6, 19);
    let independence = observed_us_fixed(y, 7, 4);
    let labor = nth_weekday_of_month(y, 9, Weekday::Mon, 1);
    let thanksgiving = nth_weekday_of_month(y, 11, Weekday::Thu, 4);
    let christmas = observed_us_fixed(y, 12, 25);

    [
        mlk,
        presidents,
        good_friday,
        memorial,
        juneteenth,
        independence,
        labor,
        thanksgiving,
        christmas,
    ]
    .contains(&d)
}

/// Official NYSE / NASDAQ 13:00 ET early-close trading days.
pub fn is_us_early_close(d: NaiveDate) -> bool {
    if matches!(d.weekday(), Weekday::Sat | Weekday::Sun) || is_us_market_holiday(d) {
        return false;
    }
    let y = d.year();
    // Day before Independence Day (July 3 if Mon-Thu; if Jul 4 is Sat, Jul 3 is already full holiday)
    if d.month() == 7 && d.day() == 3 && !matches!(d.weekday(), Weekday::Fri) {
        return true;
    }
    // Day after Thanksgiving (Black Friday: Friday after 4th Thursday of November)
    let black_friday = nth_weekday_of_month(y, 11, Weekday::Thu, 4) + ChronoDuration::days(1);
    if d == black_friday {
        return true;
    }
    // Christmas Eve (Dec 24 if Mon-Thu; if Dec 25 is Sat, Dec 24 is already full holiday)
    if d.month() == 12 && d.day() == 24 && !matches!(d.weekday(), Weekday::Fri) {
        return true;
    }
    false
}

fn is_market_closed_day(market: &str, d: NaiveDate) -> bool {
    if matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
        return true;
    }
    market != "KR" && is_us_market_holiday(d)
}

fn prev_business_day(market: &str, mut d: NaiveDate) -> NaiveDate {
    loop {
        d -= ChronoDuration::days(1);
        if !is_market_closed_day(market, d) {
            return d;
        }
    }
}

fn next_business_day(market: &str, mut d: NaiveDate) -> NaiveDate {
    loop {
        d += ChronoDuration::days(1);
        if !is_market_closed_day(market, d) {
            return d;
        }
    }
}

fn build_day_sessions(market: &str, d: NaiveDate) -> Value {
    if is_market_closed_day(market, d) {
        return json!({ "date": d.to_string() });
    }
    if market == "KR" {
        let kst = FixedOffset::east_opt(9 * 3600).unwrap();
        let mk = |h: u32, m: u32| {
            kst.from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
                .single()
                .unwrap()
                .with_timezone(&Utc)
                .to_rfc3339()
        };
        json!({
            "date": d.to_string(),
            "integrated": {
                "preMarket": { "startTime": mk(8, 0), "endTime": mk(8, 50) },
                "regularMarket": { "startTime": mk(9, 0), "endTime": mk(15, 30) },
                "afterMarket": { "startTime": mk(15, 40), "endTime": mk(20, 0) },
            }
        })
    } else {
        // US 23/5 exchange schedule (Nasdaq / NYSE Arca effective Dec 6-7, 2026):
        // - Overnight / dayMarket: previous calendar day 21:00 ET -> trade date 04:00 ET
        //   (EST winter: 11:00-18:00 KST, EDT summer: 10:00-17:00 KST)
        // - preMarket: 04:00-09:30 ET (EST: 18:00-23:30 KST, EDT: 17:00-22:30 KST)
        // - regularMarket: 09:30-16:00 ET (13:00 ET on early-close days)
        //   (EST: 23:30-06:00 KST, EDT: 22:30-05:00 KST)
        // - afterMarket: 16:00-20:00 ET (13:00-17:00 ET on early-close days)
        //   (EST: 06:00-10:00 KST, EDT: 05:00-09:00 KST)
        // - Daily clearing pause: 20:00-21:00 ET (EST: 10:00-11:00 KST, EDT: 09:00-10:00 KST)
        let mk = |date: NaiveDate, h: u32, m: u32| {
            let ndt = date.and_hms_opt(h, m, 0).unwrap();
            let et = us_eastern_offset_local(ndt);
            et.from_local_datetime(&ndt)
                .single()
                .unwrap()
                .with_timezone(&Utc)
                .to_rfc3339()
        };
        let prev_cal_day = d - ChronoDuration::days(1);
        let early = is_us_early_close(d);
        let reg_end_h = if early { 13 } else { 16 };
        let after_end_h = if early { 17 } else { 20 };
        json!({
            "date": d.to_string(),
            "dayMarket": { "startTime": mk(prev_cal_day, 21, 0), "endTime": mk(d, 4, 0) },
            "preMarket": { "startTime": mk(d, 4, 0), "endTime": mk(d, 9, 30) },
            "regularMarket": { "startTime": mk(d, 9, 30), "endTime": mk(d, reg_end_h, 0) },
            "afterMarket": { "startTime": mk(d, reg_end_h, 0), "endTime": mk(d, after_end_h, 0) },
        })
    }
}

pub fn synthesize_market_calendar_at(market: &str, now: DateTime<Utc>) -> Value {
    let today = if market == "KR" {
        let kst = FixedOffset::east_opt(9 * 3600).unwrap();
        now.with_timezone(&kst).date_naive()
    } else {
        let et = us_eastern_offset_utc(now);
        now.with_timezone(&et).date_naive()
    };
    json!({
        "previousBusinessDay": build_day_sessions(market, prev_business_day(market, today)),
        "today": build_day_sessions(market, today),
        "nextBusinessDay": build_day_sessions(market, next_business_day(market, today)),
    })
}

pub fn synthesize_market_calendar(market: &str) -> Value {
    synthesize_market_calendar_at(market, Utc::now())
}

pub struct KiwoomClient {
    pub is_mock: bool,
    base_url: String,
    ws_url: String,
    us_ws_url: String,
    appkey: String,
    secretkey: String,
    pub account_no: String,
    store: Arc<dyn Store>,
    crypto: Arc<Crypto>,
    http: Client,
    tok_id: String,
    mem: AsyncMutex<(Option<String>, f64)>,
    limiter: Arc<KiwoomRateLimiter>,
    us_exch_cache: DashMap<String, String>,
    override_backend: Option<Arc<dyn KiwoomHttpOverride>>,
}

impl KiwoomClient {
    pub fn new(
        appkey: String,
        secretkey: String,
        account_no: String,
        is_mock: bool,
        store: Arc<dyn Store>,
        crypto: Arc<Crypto>,
        http: Client,
        override_backend: Option<Arc<dyn KiwoomHttpOverride>>,
    ) -> ApiResult<Self> {
        if appkey.trim().is_empty() || secretkey.trim().is_empty() {
            return Err(ApiError::internal(
                "kiwoom_not_configured",
                "키움 App Key / Secret Key가 비어 있습니다",
            ));
        }
        let base_url = if is_mock {
            KIWOOM_MOCK_URL.to_string()
        } else {
            KIWOOM_LIVE_URL.to_string()
        };
        let ws_url = if is_mock {
            KIWOOM_MOCK_WS_URL.to_string()
        } else {
            KIWOOM_LIVE_WS_URL.to_string()
        };
        let us_ws_url = if is_mock {
            KIWOOM_MOCK_US_WS_URL.to_string()
        } else {
            KIWOOM_LIVE_US_WS_URL.to_string()
        };
        let tok_id = kiwoom_token_id(&appkey, is_mock);
        let limiter = if override_backend.is_some() {
            Arc::new(KiwoomRateLimiter::for_env(is_mock))
        } else {
            shared_kiwoom_limiter(&tok_id, is_mock)
        };
        Ok(Self {
            is_mock,
            base_url,
            ws_url,
            us_ws_url,
            appkey,
            secretkey,
            account_no,
            store,
            crypto,
            http,
            tok_id,
            mem: AsyncMutex::new((None, 0.0)),
            limiter,
            us_exch_cache: DashMap::new(),
            override_backend,
        })
    }

    pub fn limiter(&self) -> &Arc<KiwoomRateLimiter> {
        &self.limiter
    }

    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }

    pub fn us_ws_url(&self) -> &str {
        &self.us_ws_url
    }

    pub async fn resolve_us_exch(&self, sym: &str) -> String {
        let key = sym.trim().to_uppercase();
        if let Some(hit) = self.us_exch_cache.get(&key) {
            return hit.value().clone();
        }
        if let Ok((v, _, _)) = self
            .tr_post("/api/us/stkinfo", "usa10098", &json!({ "stk_cd": key }), "N", "")
            .await
        {
            let rows = first_arr(&v, &["list", "result_list", "output"]);
            if let Some(exch) = rows
                .first()
                .and_then(|r| first_str(r, &["stex_tp"]))
                .filter(|s| matches!(*s, "ND" | "NY" | "NA"))
            {
                self.us_exch_cache.insert(key, exch.to_string());
                return exch.to_string();
            }
        }
        guess_us_exch(&key).to_string()
    }

    async fn pace_request(&self) {
        if self.override_backend.is_some() {
            return;
        }
        self.limiter.acquire().await;
    }

    async fn issue_token(&self) -> ApiResult<(String, f64)> {
        if let Some(ref ov) = self.override_backend {
            ov.verify(self.is_mock, &self.appkey, &self.secretkey).await?;
            return Ok(("fake-kiwoom-token".to_string(), now_secs() + 3600.0));
        }
        self.pace_request().await;
        let body = json!({
            "grant_type": "client_credentials",
            "appkey": self.appkey,
            "secretkey": self.secretkey,
        });
        let resp = self
            .http
            .post(format!("{}/oauth2/token", self.base_url))
            .header("Content-Type", "application/json;charset=UTF-8")
            .header("api-id", "au10001")
            .json(&body)
            .send()
            .await
            .map_err(|e| ApiError::bad_gateway("kiwoom_unreachable", e.to_string()))?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<f64>().ok());
        let parsed: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        let ret_code = parsed
            .get("return_code")
            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        if status >= 400 || ret_code != 0 {
            let msg = parsed
                .get("return_msg")
                .or_else(|| parsed.get("error_description"))
                .and_then(|v| v.as_str())
                .unwrap_or("키움 인증 토큰 발급에 실패했습니다");
            if is_kiwoom_rate_limit(status, ret_code, msg) {
                self.limiter.penalize(rate_limit_backoff(0, retry_after));
                return Err(ApiError::too_many_requests(
                    "kiwoom_rate_limited",
                    format!("[키움 au10001] {msg}"),
                ));
            }
            return Err(ApiError::bad_gateway(
                format!("kiwoom_auth_{ret_code}"),
                msg.to_string(),
            ));
        }
        let tok = parsed
            .get("token")
            .or_else(|| parsed.get("access_token"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ApiError::bad_gateway("kiwoom_auth_missing_token", "키움 응답에 token이 없습니다")
            })?
            .to_string();
        let exp = parsed
            .get("expires_dt")
            .and_then(|v| v.as_str())
            .and_then(parse_expires_dt)
            .unwrap_or_else(|| now_secs() + 12.0 * 3600.0);
        Ok((tok, exp))
    }

    fn load_shared(&self) -> (Option<String>, f64) {
        let Some(rec) = self.store.get(KIWOOM_TOKENS, &self.tok_id) else {
            return (None, 0.0);
        };
        let enc = rec.get("token_enc").and_then(|v| v.as_str());
        let exp = rec.get("expires_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
        match enc.and_then(|s| self.crypto.decrypt(s).ok()) {
            Some(tok) => (Some(tok), exp),
            None => (None, 0.0),
        }
    }

    async fn get_token(&self, force_refresh: bool, rejected: Option<&str>) -> ApiResult<String> {
        let mut guard = self.mem.lock().await;
        if !force_refresh {
            if let Some(ref tok) = guard.0 {
                if now_secs() < guard.1 - TOKEN_MARGIN_SECS {
                    return Ok(tok.clone());
                }
            }
        }
        let (shared_tok, shared_exp) = {
            let _flock = self.store.lock(&self.tok_id);
            self.load_shared()
        };
        let usable = shared_tok.is_some() && now_secs() < shared_exp - TOKEN_MARGIN_SECS;
        let same_rejected = force_refresh && shared_tok.as_deref() == rejected;
        let (tok, exp) = if !usable || same_rejected {
            let (new_tok, new_exp) = self.issue_token().await?;
            {
                let _flock = self.store.lock(&self.tok_id);
                self.store.put(
                    KIWOOM_TOKENS,
                    &self.tok_id,
                    json!({
                        "token_enc": self.crypto.encrypt(&new_tok),
                        "expires_at": new_exp,
                    }),
                );
            }
            (new_tok, new_exp)
        } else {
            (shared_tok.unwrap(), shared_exp)
        };
        *guard = (Some(tok.clone()), exp);
        Ok(tok)
    }

    pub async fn access_token(&self, rejected: Option<&str>) -> ApiResult<String> {
        if self.override_backend.is_some() {
            return Ok("fake-kiwoom-token".to_string());
        }
        self.get_token(rejected.is_some(), rejected).await
    }

    pub async fn tr_post(
        &self,
        path: &str,
        api_id: &str,
        body: &Value,
        cont_yn: &str,
        next_key: &str,
    ) -> ApiResult<(Value, String, String)> {
        if let Some(ref ov) = self.override_backend {
            let val = ov
                .tr_post(self.is_mock, path, api_id, body, cont_yn, next_key)
                .await?;
            let c_yn = val
                .get("cont_yn")
                .and_then(|v| v.as_str())
                .unwrap_or("N")
                .to_string();
            let n_key = val
                .get("next_key")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            return Ok((val, c_yn, n_key));
        }

        let mut token = self.get_token(false, None).await?;
        // Never replay an order, change or cancellation after an upstream error.
        let read_only = !path.ends_with("/ordr");
        for attempt in 0..KIWOOM_MAX_ATTEMPTS {
            self.pace_request().await;
            let resp = self
                .http
                .post(format!("{}{}", self.base_url, path))
                .header("Content-Type", "application/json;charset=UTF-8")
                .header("authorization", format!("Bearer {token}"))
                .header("api-id", api_id)
                .header("cont-yn", cont_yn)
                .header("next-key", next_key)
                .json(body)
                .send()
                .await
                .map_err(|e| ApiError::bad_gateway("kiwoom_unreachable", e.to_string()))?;
            let status = resp.status().as_u16();
            let retry_after = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<f64>().ok());
            let resp_cont = resp
                .headers()
                .get("cont-yn")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("N")
                .to_string();
            let resp_next = resp
                .headers()
                .get("next-key")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| ApiError::bad_gateway("kiwoom_unreachable", e.to_string()))?;
            let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));

            if read_only && status == 401 && attempt == 0 {
                token = self.get_token(true, Some(&token)).await?;
                continue;
            }
            let ret_code = parsed
                .get("return_code")
                .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .unwrap_or(0);
            let msg = parsed
                .get("return_msg")
                .or_else(|| parsed.get("msg1"))
                .or_else(|| parsed.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or(if status >= 400 {
                    "키움 API 요청 실패"
                } else {
                    "키움 API 오류"
                });

            if (status >= 400 || ret_code != 0) && is_kiwoom_rate_limit(status, ret_code, msg) {
                let backoff = rate_limit_backoff(attempt, retry_after);
                self.limiter.penalize(backoff);
                if read_only && attempt + 1 < KIWOOM_MAX_ATTEMPTS {
                    continue;
                }
                return Err(ApiError::too_many_requests(
                    "kiwoom_rate_limited",
                    format!("[키움 {api_id}] {msg}"),
                ));
            }
            if status >= 400 {
                return Err(map_kiwoom_error(status, api_id, msg));
            }
            if ret_code != 0 {
                if read_only && (ret_code == 8005 || msg.contains("토큰") || msg.to_lowercase().contains("token"))
                    && attempt == 0
                {
                    token = self.get_token(true, Some(&token)).await?;
                    continue;
                }
                return Err(ApiError::bad_gateway(
                    format!("kiwoom_{api_id}_{ret_code}"),
                    format!("[키움 {api_id}] {msg}"),
                ));
            }
            return Ok((parsed, resp_cont, resp_next));
        }
        Err(ApiError::bad_gateway(
            "kiwoom_retry_exhausted",
            "키움 API 재시도 한도를 초과했습니다",
        ))
    }

    // ---------------- Phase 3: WebSocket Condition Search ----------------

    pub async fn list_conditions(&self) -> ApiResult<Vec<(String, String)>> {
        if let Some(ref ov) = self.override_backend {
            return ov.ws_conditions(self.is_mock).await;
        }
        let token = self.access_token(None).await?;
        let (mut write, mut read) = tokio::time::timeout(
            Duration::from_secs(8),
            tokio_tungstenite::connect_async(&self.ws_url),
        )
        .await
        .map_err(|_| ApiError::bad_gateway("kiwoom_ws_timeout", "키움 웹소켓 연결 시간 초과"))?
        .map_err(|e| ApiError::bad_gateway("kiwoom_ws_error", e.to_string()))?
        .0
        .split();

        write
            .send(Message::Text(json!({ "trnm": "LOGIN", "token": token }).to_string().into()))
            .await
            .map_err(|e| ApiError::bad_gateway("kiwoom_ws_error", e.to_string()))?;

        let mut sent_list = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            let Some(msg) = tokio::time::timeout(rem, read.next()).await.ok().flatten() else {
                break;
            };
            let Ok(Message::Text(txt)) = msg else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&txt) else {
                continue;
            };
            match v.get("trnm").and_then(|x| x.as_str()) {
                Some("PING") => {
                    let _ = write.send(Message::Text(txt)).await;
                }
                Some("LOGIN") => {
                    let rc = v.get("return_code").and_then(|x| x.as_i64()).unwrap_or(0);
                    if rc != 0 {
                        let m = v.get("return_msg").and_then(|x| x.as_str()).unwrap_or("로그인 실패");
                        return Err(ApiError::bad_gateway("kiwoom_ws_login_failed", m));
                    }
                    if !sent_list {
                        sent_list = true;
                        write
                            .send(Message::Text(json!({ "trnm": "CNSRLST" }).to_string().into()))
                            .await
                            .map_err(|e| ApiError::bad_gateway("kiwoom_ws_error", e.to_string()))?;
                    }
                }
                Some("CNSRLST") => {
                    let _ = write.close().await;
                    let mut out = Vec::new();
                    if let Some(arr) = v.get("data").and_then(|x| x.as_array()) {
                        for row in arr {
                            if let Some(pair) = row.as_array() {
                                let seq = pair.first().and_then(|x| x.as_str()).unwrap_or("").trim();
                                let name = pair.get(1).and_then(|x| x.as_str()).unwrap_or("").trim();
                                if !seq.is_empty() && !name.is_empty() {
                                    out.push((seq.to_string(), name.to_string()));
                                }
                            }
                        }
                    }
                    return Ok(out);
                }
                _ => {}
            }
        }
        Err(ApiError::bad_gateway(
            "kiwoom_conditions_timeout",
            "영웅문 조건검색식 목록 응답이 지연되었습니다",
        ))
    }

    pub async fn query_condition_matches(&self, seq: &str) -> ApiResult<Vec<Value>> {
        if let Some(ref ov) = self.override_backend {
            return ov.ws_condition_matches(self.is_mock, seq).await;
        }
        let token = self.access_token(None).await?;
        let (mut write, mut read) = tokio::time::timeout(
            Duration::from_secs(8),
            tokio_tungstenite::connect_async(&self.ws_url),
        )
        .await
        .map_err(|_| ApiError::bad_gateway("kiwoom_ws_timeout", "키움 웹소켓 연결 시간 초과"))?
        .map_err(|e| ApiError::bad_gateway("kiwoom_ws_error", e.to_string()))?
        .0
        .split();

        write
            .send(Message::Text(json!({ "trnm": "LOGIN", "token": token }).to_string().into()))
            .await
            .map_err(|e| ApiError::bad_gateway("kiwoom_ws_error", e.to_string()))?;

        let mut sent_req = false;
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            let Some(msg) = tokio::time::timeout(rem, read.next()).await.ok().flatten() else {
                break;
            };
            let Ok(Message::Text(txt)) = msg else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&txt) else {
                continue;
            };
            match v.get("trnm").and_then(|x| x.as_str()) {
                Some("PING") => {
                    let _ = write.send(Message::Text(txt)).await;
                }
                Some("LOGIN") => {
                    let rc = v.get("return_code").and_then(|x| x.as_i64()).unwrap_or(0);
                    if rc != 0 {
                        let m = v.get("return_msg").and_then(|x| x.as_str()).unwrap_or("로그인 실패");
                        return Err(ApiError::bad_gateway("kiwoom_ws_login_failed", m));
                    }
                    if !sent_req {
                        sent_req = true;
                        let req = json!({
                            "trnm": "CNSRREQ",
                            "seq": seq,
                            "search_type": "0",
                            "stex_tp": "K",
                        });
                        write
                            .send(Message::Text(req.to_string().into()))
                            .await
                            .map_err(|e| ApiError::bad_gateway("kiwoom_ws_error", e.to_string()))?;
                    }
                }
                Some("CNSRREQ") => {
                    let _ = write.close().await;
                    let rows = v
                        .get("data")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    return Ok(rows);
                }
                _ => {}
            }
        }
        Err(ApiError::bad_gateway(
            "kiwoom_condition_query_timeout",
            "영웅문 조건검색 결과 응답이 지연되었습니다",
        ))
    }

    // ---------------- Canonical Broker Adapter ----------------

    pub async fn canonical_request(
        &self,
        method: &str,
        path: &str,
        params: Option<&HashMap<String, String>>,
        json_body: Option<&Value>,
    ) -> ApiResult<Option<Value>> {
        let p = |k: &str| params.and_then(|m| m.get(k)).map(|s| s.as_str()).unwrap_or("");

        let domestic = |symbol: &str| match p("market") {
            "KR" => true,
            "US" => false,
            _ => is_kr_symbol(symbol),
        };

        if method == "GET" && path == "/api/v1/prices" {
            let mut seen = HashSet::new();
            let syms: Vec<&str> = p("symbols")
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && seen.insert(*s))
                .collect();
            if syms.len() == 1 {
                let row = self.fetch_price(syms[0], domestic(syms[0])).await?;
                return Ok(Some(Value::Array(vec![row])));
            }
            let mut rows = Vec::with_capacity(syms.len());
            let mut fatal_err: Option<ApiError> = None;
            for sym in syms {
                match self.fetch_price(sym, domestic(sym)).await {
                    Ok(row) => rows.push(row),
                    Err(e) => {
                        if is_fatal_kiwoom_err(&e) {
                            fatal_err = Some(e);
                            break;
                        }
                    }
                }
            }
            if rows.is_empty() {
                if let Some(err) = fatal_err {
                    return Err(err);
                }
            }
            return Ok(Some(Value::Array(rows)));
        }

        if method == "GET" && path == "/api/v1/candles" {
            let sym = p("symbol");
            let interval = p("interval");
            let before = params.and_then(|m| m.get("before")).map(|s| s.as_str());
            let count = p("count").parse::<usize>().unwrap_or(200);
            return Ok(Some(self.fetch_candles(sym, interval, count, before, domestic(sym)).await?));
        }

        if method == "GET" && path == "/api/v1/stocks/all" {
            let mkt = p("market");
            return Ok(Some(Value::Array(self.fetch_stocks_all(mkt).await?)));
        }

        if method == "GET" && path == "/api/v1/stocks" {
            return Ok(Some(json!([])));
        }

        if method == "GET" && path == "/api/v1/price-limits" {
            let sym = p("symbol");
            return Ok(Some(self.fetch_price_limits(sym).await?));
        }

        if method == "GET" && path == "/api/v1/orderbook" {
            let sym = p("symbol");
            return Ok(Some(self.fetch_orderbook(sym, domestic(sym)).await?));
        }

        if method == "GET" && path == "/api/v1/trades" {
            let sym = p("symbol");
            let count = p("count").parse::<usize>().unwrap_or(30);
            return Ok(Some(Value::Array(self.fetch_trades(sym, count, domestic(sym)).await?)));
        }

        if method == "GET" && path.starts_with("/api/v1/market-calendar/") {
            let mkt = path.trim_start_matches("/api/v1/market-calendar/");
            return Ok(Some(synthesize_market_calendar(mkt)));
        }

        if method == "GET" && path == "/api/v1/market-indicators/prices" {
            let syms: Vec<&str> = p("symbols").split(',').filter(|s| !s.is_empty()).collect();
            return Ok(Some(Value::Array(self.fetch_indices_prices(&syms).await)));
        }

        if method == "GET" && path.starts_with("/api/v1/market-indicators/") && path.ends_with("/candles") {
            let sym = path
                .trim_start_matches("/api/v1/market-indicators/")
                .trim_end_matches("/candles");
            return Ok(Some(self.fetch_index_candles(sym).await));
        }

        if method == "GET" && path.starts_with("/api/v1/stocks/") && path.ends_with("/warnings") {
            return Ok(Some(json!([])));
        }

        if method == "GET" && path.starts_with("/api/v1/stocks/") && path.ends_with("/investor-trading") {
            let sym = path
                .trim_start_matches("/api/v1/stocks/")
                .trim_end_matches("/investor-trading");
            let count = p("count").parse::<usize>().unwrap_or(20);
            return Ok(Some(self.fetch_investor_trading(sym, count).await?));
        }

        if method == "GET" && path == "/api/v1/commissions" {
            return Ok(Some(json!([])));
        }

        if method == "GET" && path == "/api/v1/holdings" {
            return Ok(Some(self.fetch_holdings(HoldingsPurpose::Display).await?));
        }

        if method == "GET" && path == "/api/v1/buying-power" {
            let cur = p("currency");
            return Ok(Some(self.fetch_buying_power(cur).await?));
        }

        if method == "GET" && path == "/api/v1/sellable-quantity" {
            let sym = p("symbol");
            return Ok(Some(self.fetch_sellable_quantity(sym).await?));
        }

        if method == "POST" && path == "/api/v1/orders" {
            let body = json_body.ok_or_else(|| ApiError::code_only(400, "order_body_required"))?;
            return Ok(Some(self.place_order(body).await?));
        }

        if method == "GET" && path == "/api/v1/orders" {
            let status = p("status");
            let sym_filter = params.and_then(|m| m.get("symbol")).map(|s| s.as_str());
            return Ok(Some(self.list_orders(status, sym_filter).await?));
        }

        if method == "GET" && path.starts_with("/api/v1/orders/") {
            let oid = path.trim_start_matches("/api/v1/orders/");
            return Ok(Some(self.get_order(oid).await?));
        }

        if method == "POST" && path.starts_with("/api/v1/orders/") && path.ends_with("/cancel") {
            let oid = path
                .trim_start_matches("/api/v1/orders/")
                .trim_end_matches("/cancel");
            return Ok(Some(self.cancel_order(oid).await?));
        }

        if method == "POST" && path.starts_with("/api/v1/orders/") && path.ends_with("/modify") {
            let oid = path
                .trim_start_matches("/api/v1/orders/")
                .trim_end_matches("/modify");
            let body = json_body.cloned().unwrap_or_else(|| json!({}));
            return Ok(Some(self.modify_order(oid, &body).await?));
        }

        if path.starts_with("/api/v1/conditional-orders") {
            if method == "GET" {
                return Ok(Some(json!({ "conditionalOrders": [], "hasNext": false })));
            }
            return Err(ApiError::not_implemented(
                "kiwoom_oco_unsupported",
                "키움 REST API는 증권사 서버 OCO 조건주문을 직접 지원하지 않습니다. 자동매매 봇의 손절·익절·트레일링 보호막을 이용해 주세요.",
            ));
        }

        Err(ApiError::not_implemented(
            "kiwoom_unsupported_path",
            format!("키움 REST 어댑터 미지원 경로: {method} {path}"),
        ))
    }

    async fn fetch_price(&self, sym: &str, domestic: bool) -> ApiResult<Value> {
        if domestic {
            let (v, _, _) = self
                .tr_post("/api/dostk/stkinfo", "ka10001", &json!({ "stk_cd": sym }), "N", "")
                .await?;
            verify_stock_code(&v, sym, true)?;
            let px = parse_kiwoom_abs(v.get("cur_prc"))
                .or_else(|| parse_kiwoom_abs(v.get("stck_prpr")))
                .filter(|p| *p > 0.0)
                .ok_or_else(|| ApiError::not_found("stock_not_found", sym))?;
            let prev = parse_kiwoom_abs(v.get("base_pric"))
                .filter(|x| *x > 0.0)
                .or_else(|| {
                    parse_kiwoom_signed(v.get("pred_pre"))
                        .map(|d| (px - d).max(0.0))
                        .filter(|x| *x > 0.0)
                });
            let open = parse_kiwoom_abs(v.get("open_pric"))
                .or_else(|| parse_kiwoom_abs(v.get("open_prc")))
                .or_else(|| parse_kiwoom_abs(v.get("stck_oprc")))
                .filter(|x| *x > 0.0);
            let high = parse_kiwoom_abs(v.get("high_pric"))
                .or_else(|| parse_kiwoom_abs(v.get("high_prc")))
                .or_else(|| parse_kiwoom_abs(v.get("stck_hgpr")))
                .filter(|x| *x > 0.0);
            let low = parse_kiwoom_abs(v.get("low_pric"))
                .or_else(|| parse_kiwoom_abs(v.get("low_prc")))
                .or_else(|| parse_kiwoom_abs(v.get("stck_lwpr")))
                .filter(|x| *x > 0.0);
            let name = first_str(&v, &["stk_nm", "hts_kor_isnm", "kor_nm", "name"])
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(sym));
            Ok(json!({
                "symbol": sym,
                "name": name,
                "lastPrice": px,
                "prevClose": prev,
                "openPrice": open,
                "highPrice": high,
                "lowPrice": low,
                "currency": "KRW",
                "timestamp": Utc::now().to_rfc3339(),
            }))
        } else {
            let primary = self.resolve_us_exch(sym).await;
            let mut tried = Vec::with_capacity(3);
            let mut candidates = vec![primary];
            for fallback in ["ND", "NY", "NA"] {
                if !candidates.iter().any(|c| c == fallback) {
                    candidates.push(fallback.to_string());
                }
            }
            let mut last_err = None;
            for exch in candidates {
                if tried.contains(&exch) {
                    continue;
                }
                tried.push(exch.clone());
                let res = self
                    .tr_post(
                        "/api/us/mrkcond",
                        "usa20100",
                        &json!({ "stex_tp": exch, "stk_cd": sym }),
                        "N",
                        "",
                    )
                    .await;
                match res {
                    Ok((v, _, _)) => {
                        verify_stock_code(&v, sym, false)?;
                        // The previous close or premarket opening price cannot authorize an order.
                        let px = parse_kiwoom_abs(v.get("cur_prc")).filter(|p| *p > 0.0);
                        if let Some(p) = px {
                            let prev = parse_kiwoom_abs(v.get("base_close_pric"))
                                .filter(|x| *x > 0.0)
                                .or_else(|| {
                                    parse_kiwoom_signed(v.get("pred_pre"))
                                        .map(|d| (p - d).max(0.0))
                                        .filter(|x| *x > 0.0)
                                });
                            let open = parse_kiwoom_abs(v.get("open_pric"))
                                .or_else(|| parse_kiwoom_abs(v.get("open_prc")))
                                .or_else(|| parse_kiwoom_abs(v.get("oprc")))
                                .or_else(|| parse_kiwoom_abs(v.get("pre_open_pric")))
                                .filter(|x| *x > 0.0);
                            let high = parse_kiwoom_abs(v.get("high_pric"))
                                .or_else(|| parse_kiwoom_abs(v.get("high_prc")))
                                .or_else(|| parse_kiwoom_abs(v.get("hprc")))
                                .or_else(|| parse_kiwoom_abs(v.get("pre_high_pric")))
                                .filter(|x| *x > 0.0);
                            let low = parse_kiwoom_abs(v.get("low_pric"))
                                .or_else(|| parse_kiwoom_abs(v.get("low_prc")))
                                .or_else(|| parse_kiwoom_abs(v.get("lprc")))
                                .or_else(|| parse_kiwoom_abs(v.get("pre_low_pric")))
                                .filter(|x| *x > 0.0);
                            let name = first_str(
                                &v,
                                &["kor_nm", "frgn_stk_nm", "stk_nm", "stk_enm", "eng_nm", "name"],
                            )
                            .map(str::trim)
                            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(sym));
                            self.us_exch_cache.insert(sym.to_uppercase(), exch);
                            return Ok(json!({
                                "symbol": sym,
                                "name": name,
                                "lastPrice": p,
                                "prevClose": prev,
                                "openPrice": open,
                                "highPrice": high,
                                "lowPrice": low,
                                "currency": "USD",
                                "timestamp": Utc::now().to_rfc3339(),
                            }));
                        }
                    }
                    Err(e) => {
                        let fatal = is_fatal_kiwoom_err(&e);
                        last_err = Some(e);
                        if fatal {
                            break;
                        }
                    }
                }
            }
            Err(last_err.unwrap_or_else(|| ApiError::not_found("stock_not_found", sym)))
        }
    }

    async fn fetch_candles(
        &self,
        sym: &str,
        interval: &str,
        count: usize,
        before: Option<&str>,
        kr_sym: bool,
    ) -> ApiResult<Value> {
        let kst = FixedOffset::east_opt(9 * 3600).unwrap();
        let now_kst = Utc::now().with_timezone(&kst);
        let cont_token = before.and_then(|b| b.strip_prefix("CONT:"));
        let base_dt = before
            .filter(|b| !b.starts_with("CONT:"))
            .and_then(|s| s.get(..10))
            .map(|s| s.replace('-', ""))
            .filter(|s| s.len() == 8 && s.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or_else(|| now_kst.format("%Y%m%d").to_string());

        let (v, cont_yn, next_key) = if kr_sym {
            if interval == "1m" {
                let (c_yn, n_key) = match cont_token {
                    Some(k) => ("Y", k),
                    None => (if before.is_some() { "Y" } else { "N" }, before.unwrap_or("")),
                };
                self.tr_post(
                    "/api/dostk/chart",
                    "ka10080",
                    &json!({
                        "stk_cd": sym,
                        "tic_scope": "1",
                        "upd_stkpc_tp": "1",
                        "base_dt": now_kst.format("%Y%m%d").to_string(),
                    }),
                    c_yn,
                    n_key,
                )
                .await?
            } else {
                self.tr_post(
                    "/api/dostk/chart",
                    "ka10081",
                    &json!({
                        "stk_cd": sym,
                        "base_dt": base_dt,
                        "upd_stkpc_tp": "1",
                    }),
                    "N",
                    "",
                )
                .await?
            }
        } else {
            let primary = self.resolve_us_exch(sym).await;
            let (c_yn, n_key) = match cont_token {
                Some(k) => ("Y", k),
                None => ("N", ""),
            };
            let mut candidates = vec![primary];
            if cont_token.is_none() {
                for fallback in ["ND", "NY", "NA"] {
                    if !candidates.iter().any(|c| c == fallback) {
                        candidates.push(fallback.to_string());
                    }
                }
            }
            let (api_id, start_dt) = if interval == "1m" {
                (
                    "usa06011",
                    (now_kst.date_naive() - ChronoDuration::days(14))
                        .format("%Y%m%d")
                        .to_string(),
                )
            } else {
                // `usa06012` uses `strt_dt` as earliest cutoff; `exrt_appl_tp: "0"` returns native USD prices
                (
                    "usa06012",
                    (now_kst.date_naive() - ChronoDuration::days(365 * 5))
                        .format("%Y%m%d")
                        .to_string(),
                )
            };
            let mut last_err: Option<ApiError> = None;
            let mut last_ok: Option<(Value, String, String)> = None;
            let mut resolved: Option<(Value, String, String)> = None;
            for exch in candidates {
                let body = if interval == "1m" {
                    json!({
                        "stex_tp": exch,
                        "stk_cd": sym,
                        "strt_dt": start_dt,
                        "tic_scope": "1",
                        "upd_stkpc_tp": "1",
                        "exrt_appl_tp": "0",
                    })
                } else {
                    json!({
                        "stex_tp": exch,
                        "stk_cd": sym,
                        "strt_dt": start_dt,
                        "upd_stkpc_tp": "1",
                        "exrt_appl_tp": "0",
                    })
                };
                match self.tr_post("/api/us/chart", api_id, &body, c_yn, n_key).await {
                    Ok(triple) => {
                        let has_rows = !first_arr(&triple.0, &["result_list", "output", "candles"]).is_empty();
                        if has_rows {
                            self.us_exch_cache.insert(sym.to_uppercase(), exch);
                            resolved = Some(triple);
                            break;
                        }
                        last_ok = Some(triple);
                    }
                    Err(e) => {
                        let fatal = is_fatal_kiwoom_err(&e);
                        last_err = Some(e);
                        if fatal {
                            break;
                        }
                    }
                }
            }
            if let Some(triple) = resolved.or(last_ok) {
                triple
            } else {
                return Err(last_err.unwrap_or_else(|| ApiError::not_found("stock_not_found", sym)));
            }
        };

        let raw_rows = first_arr(
            &v,
            &[
                "stk_dt_pole_chart_qry",
                "stk_min_pole_chart_qry",
                "result_list",
                "output",
                "candles",
            ],
        );

        verify_stock_code(&v, sym, kr_sym)?;
        let mut candles = Vec::with_capacity(raw_rows.len().min(count));
        let mut oldest_dt: Option<String> = None;
        for r in raw_rows.iter().take(count) {
            verify_stock_code(r, sym, kr_sym)?;
            let ts = if interval == "1m" {
                let combined = first_str(r, &["cntr_tm", "dt_tm", "timestamp"]).map(|s| s.to_string()).or_else(|| {
                    let d = first_str(r, &["stck_bsop_date", "bus_dt", "dt"])?;
                    let h = first_str(r, &["stck_cntg_hour", "tm"])?;
                    Some(format!("{d}{h}"))
                });
                combined.and_then(|s| {
                    if kr_sym {
                        parse_kst_minute_rfc3339(&s)
                    } else {
                        parse_us_et_minute_rfc3339(&s)
                    }
                })
            } else {
                let d_str = first_str(r, &["dt", "stck_bsop_date", "xymd", "date"]);
                if let Some(d) = d_str {
                    oldest_dt = Some(d.to_string());
                }
                d_str.and_then(parse_yyyymmdd_utc)
            };
            let Some(timestamp) = ts else {
                continue;
            };
            let open = parse_kiwoom_abs(r.get("open_pric").or_else(|| r.get("open")));
            let high = parse_kiwoom_abs(r.get("high_pric").or_else(|| r.get("high")));
            let low = parse_kiwoom_abs(r.get("low_pric").or_else(|| r.get("low")));
            let close = parse_kiwoom_abs(
                r.get("cur_prc")
                    .or_else(|| r.get("clos_pric"))
                    .or_else(|| r.get("close")),
            );
            let vol = parse_kiwoom_abs(
                r.get("trde_qty")
                    .or_else(|| r.get("acc_trde_qty"))
                    .or_else(|| r.get("vol")),
            )
            .unwrap_or(0.0);
            if let (Some(o), Some(h), Some(l), Some(c)) = (open, high, low, close) {
                candles.push(json!({
                    "timestamp": timestamp,
                    "openPrice": o,
                    "highPrice": h,
                    "lowPrice": l,
                    "closePrice": c,
                    "volume": vol,
                }));
            }
        }

        let next_before = if !kr_sym || interval == "1m" {
            if cont_yn == "Y" && !next_key.is_empty() {
                Value::String(format!("CONT:{next_key}"))
            } else {
                Value::Null
            }
        } else if cont_yn == "Y" {
            oldest_dt
                .and_then(|d| {
                    let digits: String = d.chars().filter(|c| c.is_ascii_digit()).collect();
                    if digits.len() >= 8 {
                        let nd = NaiveDate::parse_from_str(&digits[..8], "%Y%m%d").ok()?;
                        Some((nd - ChronoDuration::days(1)).to_string())
                    } else {
                        None
                    }
                })
                .map(Value::String)
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };

        Ok(json!({
            "market": if kr_sym { "KR" } else { "US" }, "symbol":sym,
            "candles": candles,
            "nextBefore": next_before,
        }))
    }

    async fn fetch_stocks_all(&self, market_code: &str) -> ApiResult<Vec<Value>> {
        if matches!(market_code, "KOSPI" | "KOSDAQ" | "KR_ETC") {
            let mrkt_tp = match market_code {
                "KOSPI" => "0",
                "KOSDAQ" => "10",
                _ => "8",
            };
            let (v, _, _) = self
                .tr_post("/api/dostk/stkinfo", "ka10099", &json!({ "mrkt_tp": mrkt_tp }), "N", "")
                .await?;
            let rows = first_arr(&v, &["list", "output"]);
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let code = first_str(r, &["code", "stk_cd"]).map(strip_kr_prefix).unwrap_or_default();
                let name = first_str(r, &["name", "stk_nm"]).unwrap_or("").to_string();
                if code.len() == 6 && !name.is_empty() {
                    out.push(json!({
                        "symbol": code,
                        "name": name,
                        "market": market_code,
                        "englishName": "",
                    }));
                }
            }
            return Ok(out);
        }

        // Official Kiwoom US stock list TR (`usa10099`) + seed fallback if empty
        let exch = match market_code {
            "NASDAQ" => "ND",
            "NYSE" => "NY",
            "AMEX" => "NA",
            _ => return Ok(vec![]),
        };
        if let Ok((v, _, _)) = self
            .tr_post("/api/us/stkinfo", "usa10099", &json!({ "stex_tp": exch }), "N", "")
            .await
        {
            let rows = first_arr(&v, &["list", "result_list", "output"]);
            if !rows.is_empty() {
                let out = rows
                    .iter()
                    .filter_map(|r| {
                        let sym = first_str(r, &["stk_cd", "symb", "code"])?.to_uppercase();
                        let stex = first_str(r, &["stex_tp"]).unwrap_or(exch);
                        if matches!(stex, "ND" | "NY" | "NA") {
                            self.us_exch_cache.insert(sym.clone(), stex.to_string());
                        }
                        let name = first_str(r, &["stk_nm", "kor_nm", "name"]).unwrap_or(&sym);
                        let eng = first_str(r, &["stk_enm", "eng_nm", "englishName"]).unwrap_or(name);
                        Some(json!({
                            "symbol": sym,
                            "name": name,
                            "market": market_code,
                            "englishName": eng,
                        }))
                    })
                    .collect::<Vec<_>>();
                if !out.is_empty() {
                    return Ok(out);
                }
            }
        }
        Ok(default_us_seed(market_code))
    }

    async fn fetch_price_limits(&self, sym: &str) -> ApiResult<Value> {
        if !is_kr_symbol(sym) {
            return Ok(json!({
                "upperLimitPrice": Value::Null,
                "lowerLimitPrice": Value::Null,
            }));
        }
        let (v, _, _) = self
            .tr_post("/api/dostk/stkinfo", "ka10001", &json!({ "stk_cd": sym }), "N", "")
            .await?;
        verify_stock_code(&v, sym, true)?;
        Ok(json!({
            "upperLimitPrice": parse_kiwoom_abs(v.get("upl_pric")),
            "lowerLimitPrice": parse_kiwoom_abs(v.get("lst_pric")),
        }))
    }

    async fn fetch_orderbook(&self, sym: &str, domestic: bool) -> ApiResult<Value> {
        if !domestic {
            let exch = self.resolve_us_exch(sym).await;
            let (v, _, _) = self
                .tr_post(
                    "/api/us/mrkcond",
                    "usa20101",
                    &json!({ "stex_tp": exch, "stk_cd": sym }),
                    "N",
                    "",
                )
                .await?;
            verify_stock_code(&v, sym, false)?;
            let mut asks = Vec::new();
            let mut bids = Vec::new();
            for i in 1..=10 {
                let apk = format!("sel_{i}bid");
                let aqk = format!("sel_{i}bid_req");
                let px_opt = parse_kiwoom_abs(v.get(&apk)).or_else(|| {
                    if i == 1 { parse_kiwoom_abs(v.get("fpr_sel_bid")) } else { None }
                });
                if let Some(px) = px_opt {
                    if px > 0.0 {
                        asks.push(json!({
                            "price": px,
                            "volume": parse_kiwoom_abs(v.get(&aqk)).unwrap_or(0.0),
                        }));
                    }
                }
                let bpk = format!("buy_{i}bid");
                let bqk = format!("buy_{i}bid_req");
                let bpx_opt = parse_kiwoom_abs(v.get(&bpk)).or_else(|| {
                    if i == 1 { parse_kiwoom_abs(v.get("fpr_buy_bid")) } else { None }
                });
                if let Some(px) = bpx_opt {
                    if px > 0.0 {
                        bids.push(json!({
                            "price": px,
                            "volume": parse_kiwoom_abs(v.get(&bqk)).unwrap_or(0.0),
                        }));
                    }
                }
            }
            let tot_ask = parse_kiwoom_abs(v.get("tot_sel_req")).unwrap_or_else(|| {
                asks.iter().filter_map(|x| x["volume"].as_f64()).sum()
            });
            let tot_bid = parse_kiwoom_abs(v.get("tot_buy_req")).unwrap_or_else(|| {
                bids.iter().filter_map(|x| x["volume"].as_f64()).sum()
            });
            return Ok(json!({
                "asks": asks,
                "bids": bids,
                "totalAskVolume": tot_ask,
                "totalBidVolume": tot_bid,
            }));
        }
        let (v, _, _) = self
            .tr_post("/api/dostk/mrkcond", "ka10004", &json!({ "stk_cd": sym }), "N", "")
            .await?;

        verify_stock_code(&v, sym, true)?;
        let ask_keys = [
            ("sel_fpr_bid", "sel_fpr_req"),
            ("sel_2th_pre_bid", "sel_2th_pre_req"),
            ("sel_3th_pre_bid", "sel_3th_pre_req"),
            ("sel_4th_pre_bid", "sel_4th_pre_req"),
            ("sel_5th_pre_bid", "sel_5th_pre_req"),
            ("sel_6th_pre_bid", "sel_6th_pre_req"),
            ("sel_7th_pre_bid", "sel_7th_pre_req"),
            ("sel_8th_pre_bid", "sel_8th_pre_req"),
            ("sel_9th_pre_bid", "sel_9th_pre_req"),
            ("sel_10th_pre_bid", "sel_10th_pre_req"),
        ];
        let bid_keys = [
            ("buy_fpr_bid", "buy_fpr_req"),
            ("buy_2th_pre_bid", "buy_2th_pre_req"),
            ("buy_3th_pre_bid", "buy_3th_pre_req"),
            ("buy_4th_pre_bid", "buy_4th_pre_req"),
            ("buy_5th_pre_bid", "buy_5th_pre_req"),
            ("buy_6th_pre_bid", "buy_6th_pre_req"),
            ("buy_7th_pre_bid", "buy_7th_pre_req"),
            ("buy_8th_pre_bid", "buy_8th_pre_req"),
            ("buy_9th_pre_bid", "buy_9th_pre_req"),
            ("buy_10th_pre_bid", "buy_10th_pre_req"),
        ];

        let mut asks = Vec::new();
        for (pk, qk) in ask_keys {
            if let Some(px) = parse_kiwoom_abs(v.get(pk)) {
                if px > 0.0 {
                    let qty = parse_kiwoom_abs(v.get(qk)).unwrap_or(0.0);
                    asks.push(json!({ "price": px, "volume": qty }));
                }
            }
        }
        let mut bids = Vec::new();
        for (pk, qk) in bid_keys {
            if let Some(px) = parse_kiwoom_abs(v.get(pk)) {
                if px > 0.0 {
                    let qty = parse_kiwoom_abs(v.get(qk)).unwrap_or(0.0);
                    bids.push(json!({ "price": px, "volume": qty }));
                }
            }
        }
        let tot_ask = parse_kiwoom_abs(v.get("tot_sel_req")).unwrap_or_else(|| {
            asks.iter().filter_map(|x| x["volume"].as_f64()).sum()
        });
        let tot_bid = parse_kiwoom_abs(v.get("tot_buy_req")).unwrap_or_else(|| {
            bids.iter().filter_map(|x| x["volume"].as_f64()).sum()
        });
        Ok(json!({
            "asks": asks,
            "bids": bids,
            "totalAskVolume": tot_ask,
            "totalBidVolume": tot_bid,
        }))
    }

    async fn fetch_trades(&self, sym: &str, count: usize, domestic: bool) -> ApiResult<Vec<Value>> {
        if !domestic {
            let exch = self.resolve_us_exch(sym).await;
            let Ok((v, _, _)) = self
                .tr_post(
                    "/api/us/mrkcond",
                    "usa20151",
                    &json!({ "stex_tp": exch, "stk_cd": sym, "base_dt": "" }),
                    "N",
                    "",
                )
                .await
            else {
                return Ok(vec![]);
            };
            verify_stock_code(&v, sym, false)?;
            let rows = first_arr(&v, &["result_list", "output"]);
            let mut out = Vec::with_capacity(rows.len().min(count));
            for r in rows.iter().take(count) {
                verify_stock_code(r, sym, false)?;
                // Daily accumulated quantity and price change are not individual prints.
                let Some(tm) = first_str(r, &["cntr_tm", "tm"]) else { continue };
                if tm.len() != 6 || chrono::NaiveTime::parse_from_str(tm, "%H%M%S").is_err() {
                    continue;
                }
                let Some(px) = parse_kiwoom_abs(r.get("cur_prc")).filter(|p| p.is_finite() && *p > 0.0) else { continue };
                let Some(vol) = parse_kiwoom_abs(r.get("cntr_trde_qty")).filter(|v| v.is_finite() && *v > 0.0) else { continue };
                let side = r.get("side").and_then(Value::as_str).filter(|&s| matches!(s, "BUY" | "SELL"));
                out.push(json!({ "price":px, "volume":vol, "side":side, "timestamp":tm }));
            }
            return Ok(out);
        }
        let (v, _, _) = self
            .tr_post("/api/dostk/stkinfo", "ka10003", &json!({ "stk_cd": sym }), "N", "")
            .await?;
        verify_stock_code(&v, sym, true)?;
        let rows = first_arr(&v, &["cntr_infr", "output"]);
        let mut out = Vec::with_capacity(rows.len().min(count));
        for r in rows.iter().take(count) {
            verify_stock_code(r, sym, true)?;
            let raw_px = parse_kiwoom_signed(r.get("cur_prc")).unwrap_or(0.0);
            let px = raw_px.abs();
            let raw_vol = parse_kiwoom_signed(r.get("cntr_trde_qty").or_else(|| r.get("trde_qty"))).unwrap_or(0.0);
            let side = if raw_vol < 0.0 { "SELL" } else { "BUY" };
            let tm = first_str(r, &["tm", "cntr_tm"]).unwrap_or("");
            if px.is_finite() && px > 0.0 && raw_vol.is_finite() && raw_vol != 0.0
                && tm.len() == 6 && chrono::NaiveTime::parse_from_str(tm, "%H%M%S").is_ok()
            {
                out.push(json!({ "price": px, "volume": raw_vol.abs(), "side": side, "timestamp": tm }));
            }
        }
        Ok(out)
    }

    async fn fetch_indices_prices(&self, syms: &[&str]) -> Vec<Value> {
        let mut out = Vec::new();
        for sym in syms {
            let (mrkt_tp, inds_cd) = match *sym {
                "KOSPI" => ("0", "001"),
                "KOSDAQ" => ("1", "101"),
                _ => continue,
            };
            if let Ok((v, _, _)) = self
                .tr_post(
                    "/api/dostk/sect",
                    "ka20001",
                    &json!({ "mrkt_tp": mrkt_tp, "inds_cd": inds_cd }),
                    "N",
                    "",
                )
                .await
            {
                if let Some(px) = parse_kiwoom_abs(v.get("cur_prc")) {
                    let prev = parse_kiwoom_signed(v.get("pred_pre"))
                        .map(|diff| (px - diff).max(0.0))
                        .filter(|p| *p > 0.0);
                    let mut obj = json!({ "symbol": sym, "lastPrice": px });
                    if let Some(p) = prev {
                        obj["prevClose"] = json!(p);
                    }
                    out.push(obj);
                }
            }
        }
        out
    }

    async fn fetch_index_candles(&self, sym: &str) -> Value {
        let (mrkt_tp, inds_cd) = match sym {
            "KOSPI" => ("0", "001"),
            "KOSDAQ" => ("1", "101"),
            _ => return json!({ "candles": [] }),
        };
        if let Ok((v, _, _)) = self
            .tr_post(
                "/api/dostk/sect",
                "ka20001",
                &json!({ "mrkt_tp": mrkt_tp, "inds_cd": inds_cd }),
                "N",
                "",
            )
            .await
        {
            let cur = parse_kiwoom_abs(v.get("cur_prc")).unwrap_or(0.0);
            let diff = parse_kiwoom_signed(v.get("pred_pre")).unwrap_or(0.0);
            let prev = (cur - diff).max(0.0);
            return json!({
                "candles": [
                    { "closePrice": cur },
                    { "closePrice": prev },
                ]
            });
        }
        json!({ "candles": [] })
    }

    async fn fetch_investor_trading(&self, sym: &str, count: usize) -> ApiResult<Value> {
        let kst = FixedOffset::east_opt(9 * 3600).unwrap();
        let today = Utc::now().with_timezone(&kst).format("%Y%m%d").to_string();
        let (v, _, _) = self
            .tr_post(
                "/api/dostk/stkinfo",
                "ka10059",
                &json!({
                    "dt": today,
                    "stk_cd": sym,
                    "amt_qty_tp": "2",
                    "trde_tp": "0",
                    "unit_tp": "1",
                }),
                "N",
                "",
            )
            .await?;
        let rows = first_arr(&v, &["stk_invsr_orgn", "output"]);
        let mut records = Vec::with_capacity(rows.len().min(count));
        for r in rows.iter().take(count) {
            let d = first_str(r, &["dt"]).unwrap_or("");
            let date_iso = if d.len() == 8 {
                format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..8])
            } else {
                d.to_string()
            };
            let ind = parse_kiwoom_signed(r.get("ind_invsr")).unwrap_or(0.0);
            let frg = parse_kiwoom_signed(r.get("frgnr_invsr")).unwrap_or(0.0);
            let inst = parse_kiwoom_signed(r.get("orgn")).unwrap_or(0.0);
            records.push(json!({
                "date": date_iso,
                "individual": { "netBuyVolume": ind },
                "foreigner": { "netBuyVolume": frg },
                "institution": { "netBuyVolume": inst },
                "foreignerHolding": { "holdingRate": Value::Null },
            }));
        }
        Ok(json!({ "records": records }))
    }

    // Account totals belong to the first page. Only concatenate position rows.
    async fn holding_pages(
        &self,
        path: &str,
        api_id: &str,
        body: Value,
        keys: &[&str],
        page_limit: usize,
    ) -> ApiResult<(Value, Vec<Value>, bool)> {
        let (first, mut more, mut key) = self.tr_post(path, api_id, &body, "N", "").await?;
        let has_rows = |v: &Value| keys.iter().any(|k| v[*k].is_array());
        if !has_rows(&first) {
            return Ok((first, vec![], false));
        }
        let mut rows = first_arr(&first, keys).to_vec();
        let mut seen = HashSet::new();
        while more == "Y" {
            if seen.len() + 1 >= page_limit || key.trim().is_empty() || !seen.insert(key.clone()) {
                return Ok((first, rows, false));
            }
            let Ok((page, next, cursor)) = self.tr_post(path, api_id, &body, "Y", &key).await else {
                return Ok((first, rows, false));
            };
            if !has_rows(&page) || (next == "Y" && seen.contains(&cursor)) {
                return Ok((first, rows, false));
            }
            rows.extend_from_slice(first_arr(&page, keys));
            more = next;
            key = cursor;
        }
        Ok((first, rows, true))
    }

    async fn fetch_holdings(&self, purpose: HoldingsPurpose) -> ApiResult<Value> {
        let mut domestic = vec![
            "acnt_evlu_remn_indv_tot", "acnt_evlu_remn_indict", "stk_acnt_evlt_prst", "output",
        ];
        // An extra source of *owned* shares must not expand the fallback for sellable shares.
        let page_limit = match purpose {
            HoldingsPurpose::Display => {
                domestic.insert(0, "acnt_evlt_remn_indv_tot");
                10
            }
            HoldingsPurpose::SellCheck => 1,
        };
        let (v, raw_items, kr_complete) = self.holding_pages(
            "/api/dostk/acnt", "kt00018",
            json!({ "qry_tp": "1", "dmst_stex_tp": "KRX" }),
            &domestic,
            page_limit,
        ).await?;
        let mut incomplete = std::collections::BTreeSet::new();
        if !kr_complete {
            incomplete.insert("KR");
        }

        let mut items = Vec::new();
        let mut krw_mv = 0.0;
        let mut krw_pl = 0.0;
        let mut krw_cost = 0.0;

        for r in &raw_items {
            let Some(qty) = purpose.quantity(r.get("rmnd_qty").or_else(|| r.get("hldg_qty"))) else {
                incomplete.insert("KR");
                continue;
            };
            if qty <= 0.0 {
                continue;
            }
            let sym = first_str(r, &["stk_cd"]).map(strip_kr_prefix).unwrap_or_default();
            let name = first_str(r, &["stk_nm"]).unwrap_or(&sym).to_string();
            let avg_px = parse_kiwoom_abs(r.get("pur_pric").or_else(|| r.get("pchs_avg_uv"))).unwrap_or(0.0);
            let cur_px = parse_kiwoom_abs(r.get("cur_prc")).filter(|v| *v > 0.0);
            let mv = parse_kiwoom_abs(r.get("evlt_amt").or_else(|| r.get("evlu_amt")))
                .unwrap_or(qty * cur_px.unwrap_or(avg_px));
            let pl = parse_kiwoom_signed(r.get("evltv_prft").or_else(|| r.get("evlu_pfls_amt")))
                .unwrap_or(mv - qty * avg_px);
            let rate = parse_kiwoom_signed(r.get("prft_rt").or_else(|| r.get("earn_rt")))
                .map(|pct| pct / 100.0)
                .unwrap_or_else(|| if qty * avg_px > 0.0 { pl / (qty * avg_px) } else { 0.0 });
            krw_mv += mv;
            krw_pl += pl;
            krw_cost += qty * avg_px;
            items.push(json!({
                "symbol": sym,
                "name": name,
                "market": "KR",
                "currency": "KRW",
                "quantity": qty,
                "averagePurchasePrice": avg_px,
                "lastPrice": cur_px,
                "marketValue": { "amount": mv, "amountAfterCost": mv },
                "profitLoss": {
                    "amount": pl,
                    "amountAfterCost": pl,
                    "rate": rate,
                    "rateAfterCost": rate,
                },
                "dailyProfitLoss": {
                    "amount": 0.0,
                    "rate": 0.0,
                },
            }));
        }

        // Official Kiwoom US holdings (`ust21070`, graceful skip if US account not activated)
        let mut usd_mv: Option<f64> = None;
        let mut usd_pl: Option<f64> = None;
        if let Ok((usv, us_rows, us_complete)) = self.holding_pages(
            "/api/us/acnt", "ust21070",
            json!({ "stex_tp": "", "stk_cd": "" }),
            &["result_list", "result_lsit", "output", "list"], page_limit,
        ).await {
            if !us_complete {
                incomplete.insert("US");
            }
            for r in &us_rows {
                let Some(qty) = purpose.quantity(
                    r.get("poss_qty")
                        .or_else(|| r.get("qty"))
                        .or_else(|| r.get("rmnd_qty"))
                        .or_else(|| r.get("hldg_qty")),
                ) else {
                    incomplete.insert("US");
                    continue;
                };
                if qty <= 0.0 {
                    continue;
                }
                let sym = first_str(r, &["stk_cd", "symb"]).unwrap_or("").to_uppercase();
                let name = first_str(r, &["frgn_stk_nm", "stk_nm", "name"]).unwrap_or(&sym).to_string();
                let avg_px = parse_kiwoom_abs(
                    r.get("frgn_stk_book_uv")
                        .or_else(|| r.get("pur_pric"))
                        .or_else(|| r.get("pchs_avg_uv")),
                )
                .unwrap_or(0.0);
                let cur_px = parse_kiwoom_abs(r.get("now_pric").or_else(|| r.get("cur_prc"))).filter(|v| *v > 0.0);
                let mv = parse_kiwoom_abs(r.get("evlt_amt").or_else(|| r.get("evlu_amt")))
                    .unwrap_or(qty * cur_px.unwrap_or(avg_px));
                let pl = parse_kiwoom_signed(
                    r.get("pl_amt")
                        .or_else(|| r.get("evltv_prft"))
                        .or_else(|| r.get("evlu_pfls_amt")),
                )
                .unwrap_or(mv - qty * avg_px);
                let rate = parse_kiwoom_signed(r.get("pl_rt").or_else(|| r.get("prft_rt")))
                    .map(|pct| pct / 100.0)
                    .unwrap_or_else(|| if qty * avg_px > 0.0 { pl / (qty * avg_px) } else { 0.0 });
                usd_mv = Some(usd_mv.unwrap_or(0.0) + mv);
                usd_pl = Some(usd_pl.unwrap_or(0.0) + pl);
                items.push(json!({
                    "symbol": sym,
                    "name": name,
                    "market": "US",
                    "currency": "USD",
                    "quantity": qty,
                    "averagePurchasePrice": avg_px,
                    "lastPrice": cur_px,
                    "marketValue": { "amount": mv, "amountAfterCost": mv },
                    "profitLoss": {
                        "amount": pl,
                        "amountAfterCost": pl,
                        "rate": rate,
                        "rateAfterCost": rate,
                    },
                    "dailyProfitLoss": { "amount": 0.0, "rate": 0.0 },
                }));
            }
            if usd_mv.is_none() {
                usd_mv = parse_kiwoom_abs(usv.get("tot_evlt_amt"));
            }
            if usd_pl.is_none() {
                usd_pl = parse_kiwoom_signed(usv.get("tot_pl_amt"));
            }
        } else {
            incomplete.insert("US");
        }

        let tot_mv = parse_kiwoom_abs(v.get("tot_evlt_amt").or_else(|| v.get("evlu_amt"))).unwrap_or(krw_mv);
        let tot_pl = parse_kiwoom_signed(v.get("tot_evlt_pl").or_else(|| v.get("evlu_pfls_amt"))).unwrap_or(krw_pl);
        let tot_rate = parse_kiwoom_signed(v.get("tot_prft_rt").or_else(|| v.get("tot_earn_rt")))
            .map(|pct| pct / 100.0)
            .unwrap_or_else(|| if krw_cost > 0.0 { tot_pl / krw_cost } else { 0.0 });

        Ok(json!({
            "marketValue": {
                "amount": { "krw": tot_mv, "usd": usd_mv },
                "amountAfterCost": { "krw": tot_mv, "usd": usd_mv },
            },
            "profitLoss": {
                "amount": { "krw": tot_pl, "usd": usd_pl },
                "amountAfterCost": { "krw": tot_pl, "usd": usd_pl },
                "rate": tot_rate,
                "rateAfterCost": tot_rate,
            },
            "dailyProfitLoss": {
                "amount": { "krw": 0.0, "usd": Value::Null },
                "rate": 0.0,
            },
            "items": items,
            "incomplete_markets": incomplete,
        }))
    }

    async fn fetch_buying_power(&self, currency: &str) -> ApiResult<Value> {
        if currency.eq_ignore_ascii_case("USD") {
            let cash = match self.tr_post("/api/us/acnt", "ust21110", &json!({}), "N", "").await {
                Ok((v, _, _)) => {
                    let rows = first_arr(&v, &["result_list", "result_lsit", "output"]);
                    let usd_row = rows.iter().find(|r| {
                        first_str(r, &["crnc_code"]).is_some_and(|c| c.eq_ignore_ascii_case("USD"))
                    });
                    usd_row
                        .and_then(|r| {
                            parse_kiwoom_abs(r.get("fc_ord_alowa"))
                                .or_else(|| parse_kiwoom_abs(r.get("fc_pymn_alowa")))
                                .or_else(|| parse_kiwoom_abs(r.get("fc_entra")))
                        })
                        .or_else(|| parse_kiwoom_abs(v.get("fc_ord_alowa")))
                        .unwrap_or(0.0)
                }
                Err(_) => 0.0,
            };
            return Ok(json!({ "cashBuyingPower": cash }));
        }
        let (v, _, _) = self
            .tr_post("/api/dostk/acnt", "kt00001", &json!({ "qry_tp": "3" }), "N", "")
            .await?;
        let cash = parse_kiwoom_abs(v.get("ord_alow_amt"))
            .or_else(|| parse_kiwoom_abs(v.get("ord_psbl_cash")))
            .or_else(|| parse_kiwoom_abs(v.get("d2_entra")))
            .or_else(|| parse_kiwoom_abs(v.get("d2_excc_amt")))
            .or_else(|| parse_kiwoom_abs(v.get("entr")))
            .unwrap_or(0.0);
        Ok(json!({ "cashBuyingPower": cash }))
    }

    async fn fetch_sellable_quantity(&self, sym: &str) -> ApiResult<Value> {
        if !is_kr_symbol(sym) {
            match self
                .tr_post(
                    "/api/us/acnt",
                    "ust21070",
                    &json!({ "stex_tp": "", "stk_cd": sym }),
                    "N",
                    "",
                )
                .await
            {
                Ok((usv, _, _)) => {
                    let rows = first_arr(&usv, &["result_list", "result_lsit", "output"]);
                    let q = rows
                        .iter()
                        .find(|r| {
                            first_str(r, &["stk_cd", "symb"])
                                .is_some_and(|s| s.eq_ignore_ascii_case(sym))
                        })
                        .and_then(|r| {
                            parse_kiwoom_abs(
                                r.get("sell_alowq")
                                    .or_else(|| r.get("poss_qty"))
                                    .or_else(|| r.get("qty")),
                            )
                        })
                        .unwrap_or(0.0);
                    return Ok(json!({ "sellableQuantity": q }));
                }
                Err(e) if is_fatal_kiwoom_err(&e) => return Err(e),
                Err(_) => {}
            }
        }
        // Keep the order preflight fallback at its original single page per market.
        let holdings = self.fetch_holdings(HoldingsPurpose::SellCheck).await?;
        let qty = holdings
            .get("items")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|it| it.get("symbol").and_then(|s| s.as_str()) == Some(sym))
            })
            .and_then(|it| it.get("quantity").and_then(|q| q.as_f64()))
            .unwrap_or(0.0);
        Ok(json!({ "sellableQuantity": qty }))
    }

    async fn place_order(&self, payload: &Value) -> ApiResult<Value> {
        let sym = payload.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
        let side = payload.get("side").and_then(|v| v.as_str()).unwrap_or("BUY");
        let otype = payload.get("orderType").and_then(|v| v.as_str()).unwrap_or("LIMIT");
        let tif = payload.get("timeInForce").and_then(|v| v.as_str()).unwrap_or("DAY");
        let qty = payload.get("quantity").and_then(|v| v.as_str()).unwrap_or("0");
        let price = payload.get("price").and_then(|v| v.as_str()).unwrap_or("");
        let cid = payload.get("clientOrderId").and_then(|v| v.as_str()).unwrap_or("");

        let (v, currency) = if is_kr_symbol(sym) {
            let api_id = if side == "SELL" { "kt10001" } else { "kt10000" };
            let trde_tp = if otype == "MARKET" { "3" } else { "0" };
            let ord_uv = if otype == "MARKET" { "" } else { price };
            let body = json!({
                "dmst_stex_tp": "KRX",
                "stk_cd": sym,
                "ord_qty": qty,
                "ord_uv": ord_uv,
                "trde_tp": trde_tp,
                "cond_uv": "",
            });
            let (resp, _, _) = self.tr_post("/api/dostk/ordr", api_id, &body, "N", "").await?;
            (resp, "KRW")
        } else {
            let exch = self.resolve_us_exch(sym).await;
            let api_id = if side == "SELL" { "ust20001" } else { "ust20000" };
            let trde_tp = match (otype, tif) {
                ("MARKET", _) => "03",
                (_, "CLS") => "30",
                _ => "00",
            };
            let ord_uv = if otype == "MARKET" { "" } else { price };
            let body = if side == "SELL" {
                json!({
                    "stex_tp": exch,
                    "stk_cd": sym,
                    "ord_qty": qty,
                    "ord_uv": ord_uv,
                    "stop_pric": "",
                    "trde_tp": trde_tp,
                })
            } else {
                json!({
                    "stex_tp": exch,
                    "stk_cd": sym,
                    "ord_qty": qty,
                    "ord_uv": ord_uv,
                    "trde_tp": trde_tp,
                })
            };
            let (resp, _, _) = self.tr_post("/api/us/ordr", api_id, &body, "N", "").await?;
            (resp, "USD")
        };

        let ord_no = order_number(&v)?;
        Ok(json!({
            "orderId": ord_no,
            "clientOrderId": cid,
            "symbol": sym,
            "side": side,
            "orderType": otype,
            "quantity": qty.parse::<f64>().unwrap_or(0.0),
            "price": price.parse::<f64>().ok(),
            "filledQuantity": 0.0,
            "status": "PENDING",
            "currency": currency,
            "createdAt": Utc::now().to_rfc3339(),
        }))
    }

    async fn list_orders(&self, status: &str, sym_filter: Option<&str>) -> ApiResult<Value> {
        let mut orders = Vec::new();
        let mut warnings = Vec::new();
        let want_kr = sym_filter.map(is_kr_symbol).unwrap_or(true);
        let want_us = sym_filter.map(|s| !is_kr_symbol(s)).unwrap_or(true);

        if want_kr {
            if status == "OPEN" {
                if let Some(v) = order_page(self
                    .tr_post(
                        "/api/dostk/acnt",
                        "ka10075",
                        &json!({ "all_stk_tp": "0", "trde_tp": "0", "stk_cd": "", "stex_tp": "0" }),
                        "N",
                        "",
                    )
                    .await, &["oso", "output", "list"], "국내", &mut warnings)
                {
                    for r in first_arr(&v, &["oso", "output", "list"]) {
                        let sym = first_str(r, &["stk_cd"]).map(strip_kr_prefix).unwrap_or_default();
                        if let Some(f) = sym_filter {
                            if sym != f {
                                continue;
                            }
                        }
                        let ord_no = first_str(r, &["ord_no"]).unwrap_or("").to_string();
                        let qty = parse_kiwoom_abs(r.get("ord_qty")).unwrap_or(0.0);
                        let Some(rem) = parse_kiwoom_abs(r.get("oso_qty").or_else(|| r.get("un_cntr_qty")))
                            .filter(|n| *n > 0.0 && *n <= qty && n.fract() == 0.0 && qty.fract() == 0.0) else {
                            warnings.push("남은 수량을 확인할 수 없는 국내 주문은 제외했습니다.".into());
                            continue;
                        };
                        let filled = qty - rem;
                        let px = parse_kiwoom_abs(r.get("ord_pric").or_else(|| r.get("ord_uv")));
                        let io_tp = first_str(r, &["io_tp_nm", "sll_buy_tp_nm", "trde_tp"]).unwrap_or("");
                        let side = order_side(io_tp);
                        let fill_px = parse_kiwoom_abs(r.get("cntr_pric")).filter(|n| *n > 0.0);
                        let ord_tm = first_str(r, &["tm", "ord_tm"]).unwrap_or("");
                        orders.push(json!({
                            "orderId": ord_no,
                            "symbol": sym,
                            "name": first_str(r, &["stk_nm"]).unwrap_or(&sym),
                            "side": side,
                            "orderType": "LIMIT",
                            "quantity": qty,
                            "filledQuantity": filled,
                            "price": px,
                            "averageFilledPrice": fill_px,
                            "execution": {
                                "filledQuantity": filled,
                                "averageFilledPrice": fill_px,
                            },
                            "status": if filled > 0.0 { "PARTIAL" } else { "PENDING" },
                            "currency": "KRW",
                            "orderedAt": ord_tm,
                            "createdAt": ord_tm,
                        }));
                    }
                }
            } else if let Some(v) = order_page(self
                .tr_post(
                    "/api/dostk/acnt",
                    "ka10076",
                    &json!({ "stk_cd": "", "qry_tp": "0", "sell_tp": "0", "ord_no": "", "stex_tp": "0" }),
                    "N",
                    "",
                )
                .await, &["cntr", "output", "list"], "국내", &mut warnings)
            {
                for r in first_arr(&v, &["cntr", "output", "list"]) {
                    let sym = first_str(r, &["stk_cd"]).map(strip_kr_prefix).unwrap_or_default();
                    if let Some(f) = sym_filter {
                        if sym != f {
                            continue;
                        }
                    }
                    let ord_no = first_str(r, &["ord_no"]).unwrap_or("").to_string();
                    let qty = parse_kiwoom_abs(r.get("ord_qty")).unwrap_or(0.0);
                    let Some(filled) = parse_kiwoom_abs(r.get("cntr_qty")).filter(|q| *q > 0.0 && *q <= qty) else {
                        warnings.push("체결 수량을 확인할 수 없는 국내 주문은 제외했습니다.".into());
                        continue;
                    };
                    let fill_px = parse_kiwoom_abs(r.get("cntr_pric")).filter(|x| *x > 0.0);
                    let price = parse_kiwoom_abs(r.get("ord_pric")).filter(|x| *x > 0.0);
                    let io_tp = first_str(r, &["io_tp_nm", "sll_buy_tp_nm"]).unwrap_or("");
                    let side = order_side(io_tp);
                    let ord_tm = first_str(r, &["ord_tm", "tm"]).unwrap_or("");
                    orders.push(json!({
                        "orderId": ord_no,
                        "symbol": sym,
                        "name": first_str(r, &["stk_nm"]).unwrap_or(&sym),
                        "side": side,
                        "orderType": "LIMIT",
                        "quantity": qty,
                        "filledQuantity": filled,
                        "price": price,
                        "averageFilledPrice": fill_px,
                        "execution": {
                            "filledQuantity": filled,
                            "averageFilledPrice": fill_px,
                        },
                        "status": "FILLED",
                        "currency": "KRW",
                        "orderedAt": ord_tm,
                        "createdAt": ord_tm,
                    }));
                }
            }
        }

        // Official Kiwoom US today's orders (`ust21510` — note Kiwoom's response key typo `result_lsit`)
        if want_us {
            if let Some(usv) = order_page(self
                .tr_post(
                    "/api/us/acnt",
                    "ust21510",
                    &json!({ "slby_tp": "0", "stex_tp": "", "stk_cd": sym_filter.unwrap_or("") }),
                    "N",
                    "",
                )
                .await, &["result_lsit", "result_list", "output"], "미국", &mut warnings)
            {
                for r in first_arr(&usv, &["result_lsit", "result_list", "output"]) {
                    let sym = first_str(r, &["stk_cd"]).unwrap_or("").to_uppercase();
                    if sym.is_empty() {
                        continue;
                    }
                    if let Some(f) = sym_filter {
                        if !sym.eq_ignore_ascii_case(f) {
                            continue;
                        }
                    }
                    let ord_no = first_str(r, &["ord_no"]).unwrap_or("").to_string();
                    let qty = parse_kiwoom_abs(r.get("ord_qty")).unwrap_or(0.0);
                    let reported_fill = parse_kiwoom_abs(r.get("cntr_qty"));
                    let reported_left = parse_kiwoom_abs(r.get("ord_remnq"));
                    let Some(filled) = reported_fill.or_else(|| reported_left.map(|left| qty - left)) else {
                        warnings.push("체결 수량을 확인할 수 없는 미국 주문은 제외했습니다.".into());
                        continue;
                    };
                    let rem = reported_left.unwrap_or(qty - filled);
                    let stat = first_str(r, &["ord_stat", "ord_stat_nm"]).unwrap_or("");
                    let is_open = rem > 0.0 && !stat.contains("취소") && !stat.contains("체결완료") && !stat.contains("거부") && !stat.contains("거절");
                    if !qty.is_finite() || qty <= 0.0 || rem < 0.0 || filled < 0.0 || filled > qty
                        || (is_open && rem + filled != qty) {
                        warnings.push("남은 수량을 확인할 수 없는 미국 주문은 제외했습니다.".into());
                        continue;
                    }
                    if (status == "OPEN" && !is_open) || (status != "OPEN" && is_open) {
                        continue;
                    }
                    let px = parse_kiwoom_abs(r.get("ord_uv"));
                    let fill_px = parse_kiwoom_abs(r.get("cntr_uv")).filter(|x| *x > 0.0);
                    let slby = first_str(r, &["slby_tp_nm", "slby_tp"]).unwrap_or("");
                    let side = match slby {
                        "1" => "SELL",
                        "2" => "BUY",
                        _ => order_side(slby),
                    };
                    let o_stat = if stat.contains("거절") || stat.contains("거부") {
                        "REJECTED"
                    } else if stat.contains("취소") {
                        "CANCELED"
                    } else if !is_open && filled > 0.0 {
                        "FILLED"
                    } else if filled > 0.0 {
                        "PARTIAL"
                    } else {
                        "PENDING"
                    };
                    let ord_tm = first_str(r, &["ord_time", "cntr_time"]).unwrap_or("");
                    orders.push(json!({
                        "orderId": ord_no,
                        "symbol": sym,
                        "name": first_str(r, &["frgn_stk_nm", "stk_nm"]).unwrap_or(&sym),
                        "side": side,
                        "orderType": if first_str(r, &["frgn_trde_tp"]) == Some("03") { "MARKET" } else { "LIMIT" },
                        "quantity": qty,
                        "filledQuantity": filled,
                        "price": px,
                        "averageFilledPrice": fill_px,
                        "execution": {
                            "filledQuantity": filled,
                            "averageFilledPrice": fill_px,
                        },
                        "status": o_stat,
                        "currency": "USD",
                        "orderedAt": ord_tm,
                        "createdAt": ord_tm,
                    }));
                }
            }
        }

        warnings.sort();
        warnings.dedup();
        Ok(json!({ "orders": orders, "hasNext": false, "warnings": warnings }))
    }

    async fn get_order(&self, order_id: &str) -> ApiResult<Value> {
        // Partial fills can also appear in the executions feed. The open balance takes precedence.
        if let Some(row) = find_order(&self.list_orders("OPEN", None).await?, order_id)? {
            return Ok(row);
        }
        find_order(&self.list_orders("CLOSED", None).await?, order_id)?
            .ok_or_else(|| ApiError::not_found("order_not_found", "주문 번호를 확인할 수 없습니다."))
    }

    async fn open_order(&self, order_id: &str) -> ApiResult<Value> {
        let order = find_order(&self.list_orders("OPEN", None).await?, order_id)?
            .ok_or_else(|| ApiError::conflict("order_not_open", "해당 미체결 주문을 찾지 못했습니다. 증권사에서 주문 상태를 확인하세요."))?;
        let symbol = order["symbol"].as_str().unwrap_or("");
        let market = match order["currency"].as_str() {
            Some("KRW") => crate::market::models::Market::KR,
            Some("USD") => crate::market::models::Market::US,
            _ => return Err(ApiError::code_only(409, "invalid_order_currency")),
        };
        if !market.validate_symbol(symbol) {
            return Err(ApiError::conflict("invalid_order_symbol", "미체결 주문의 종목을 확인할 수 없습니다."));
        }
        Ok(order)
    }

    async fn cancel_order(&self, order_id: &str) -> ApiResult<Value> {
        let cur = self.open_order(order_id).await?;
        let sym = cur["symbol"].as_str().unwrap_or("");
        if cur["currency"] == "KRW" {
            let (v, _, _) = self
                .tr_post(
                    "/api/dostk/ordr",
                    "kt10003",
                    &json!({
                        "dmst_stex_tp": "KRX",
                        "orig_ord_no": order_id,
                        "stk_cd": sym,
                        "cncl_qty": "0",
                    }),
                    "N",
                    "",
                )
                .await?;
            Ok(json!({
                "orderId": order_number(&v)?,
                "status": "CANCELED",
            }))
        } else {
            let exch = self.resolve_us_exch(sym).await;
            let (v, _, _) = self
                .tr_post(
                    "/api/us/ordr",
                    "ust20003",
                    &json!({
                        "orig_ord_no": order_id,
                        "stex_tp": exch,
                        "stk_cd": sym,
                    }),
                    "N",
                    "",
                )
                .await?;
            Ok(json!({
                "orderId": order_number(&v)?,
                "status": "CANCELED",
            }))
        }
    }

    async fn modify_order(&self, order_id: &str, payload: &Value) -> ApiResult<Value> {
        let cur = self.open_order(order_id).await?;
        let sym = cur["symbol"].as_str().unwrap_or("");
        let uv = payload["price"].as_str().filter(|s| s.parse::<f64>().is_ok_and(|x| x.is_finite() && x > 0.0))
            .ok_or_else(|| ApiError::bad_request("invalid_order_price", "정정 가격을 확인하세요."))?;
        if cur["currency"] == "KRW" {
            // A fill may have arrived while checking the daily price limits.
            let left = crate::trading::amend::remaining(&cur)?;
            let qty = payload["quantity"].as_str().filter(|s| s.parse::<i64>().is_ok_and(|n| n > 0 && n <= left))
                .ok_or_else(|| ApiError::conflict("order_balance_changed", "미체결 수량이 달라졌습니다. 다시 확인하세요."))?;
            let (v, _, _) = self
                .tr_post(
                    "/api/dostk/ordr",
                    "kt10002",
                    &json!({
                        "dmst_stex_tp": "KRX",
                        "orig_ord_no": order_id,
                        "stk_cd": sym,
                        "mdfy_qty": qty,
                        "mdfy_uv": uv,
                        "mdfy_cond_uv": "",
                    }),
                    "N",
                    "",
                )
                .await?;
            Ok(json!({
                "orderId": order_number(&v)?,
                "status": "PENDING",
            }))
        } else {
            let exch = self.resolve_us_exch(sym).await;
            let (v, _, _) = self
                .tr_post(
                    "/api/us/ordr",
                    "ust20002",
                    &json!({
                        "orig_ord_no": order_id,
                        "stex_tp": exch,
                        "stk_cd": sym,
                        "mdfy_uv": uv,
                        "stop_pric": "",
                    }),
                    "N",
                    "",
                )
                .await?;
            Ok(json!({
                "orderId": order_number(&v)?,
                "status": "PENDING",
            }))
        }
    }
}

fn map_kiwoom_error(status: u16, api_id: &str, message: &str) -> ApiError {
    if status == 401 || status == 403 {
        return ApiError::bad_gateway(format!("kiwoom_{api_id}_auth"), message);
    }
    if status == 429 {
        return ApiError::too_many_requests("kiwoom_rate_limited", message);
    }
    if status >= 500 {
        return ApiError::bad_gateway(format!("kiwoom_{api_id}_server"), message);
    }
    ApiError::new(status, format!("kiwoom_{api_id}"), message)
}

pub async fn verify_credentials(
    state: &AppState,
    appkey: &str,
    secretkey: &str,
    account_no: &str,
    is_mock: bool,
) -> ApiResult<()> {
    let client = KiwoomClient::new(
        appkey.to_string(),
        secretkey.to_string(),
        account_no.to_string(),
        is_mock,
        state.store.clone(),
        state.crypto.clone(),
        state.http.clone(),
        state.kiwoom_override.clone(),
    )?;
    if let Err(e) = client.issue_token().await {
        let lower = e.message.to_lowercase();
        let friendly = if lower.contains("ip") || e.message.contains("아이피") {
            "키움 REST API 포털(허용 IP)에 이 서버의 IP가 등록되어 있지 않습니다."
        } else if lower.contains("appkey") || lower.contains("secret") || lower.contains("invalid") {
            "App Key 또는 Secret Key가 올바르지 않습니다. (실전/모의 투자 구분도 함께 확인해 주세요)"
        } else {
            e.message.as_str()
        };
        return Err(ApiError::bad_request("kiwoom_verify_failed", friendly));
    }
    Ok(())
}

fn default_us_seed(market_code: &str) -> Vec<Value> {
    let list: &[(&str, &str, &str)] = match market_code {
        "NASDAQ" => &[
            ("AAPL", "애플", "Apple Inc."),
            ("NVDA", "엔비디아", "NVIDIA Corporation"),
            ("MSFT", "마이크로소프트", "Microsoft Corporation"),
            ("GOOGL", "알파벳 A", "Alphabet Inc."),
            ("AMZN", "아마존", "Amazon.com Inc."),
            ("META", "메타", "Meta Platforms Inc."),
            ("TSLA", "테슬라", "Tesla Inc."),
            ("AVGO", "브로드컴", "Broadcom Inc."),
            ("AMD", "AMD", "Advanced Micro Devices"),
            ("QQQ", "Invesco QQQ", "Invesco QQQ Trust"),
            ("TQQQ", "ProShares 3x 나스닥", "ProShares UltraPro QQQ"),
            ("TLT", "미국 20년 국채 ETF", "iShares 20+ Year Treasury Bond ETF"),
            ("SHY", "미국 단기 국채 ETF", "iShares 1-3 Year Treasury Bond ETF"),
            ("IEF", "미국 중기 국채 ETF", "iShares 7-10 Year Treasury Bond ETF"),
        ],
        "NYSE" => &[
            ("TSM", "TSMC", "Taiwan Semiconductor Manufacturing"),
            ("LLY", "일라이 릴리", "Eli Lilly and Company"),
            ("BRK.B", "버크셔 해서웨이 B", "Berkshire Hathaway Inc."),
            ("JPM", "JP모건", "JPMorgan Chase & Co."),
            ("V", "비자", "Visa Inc."),
            ("KO", "코카콜라", "The Coca-Cola Company"),
            ("ORCL", "오라클", "Oracle Corporation"),
        ],
        "AMEX" => &[
            ("SPY", "S&P500 ETF", "SPDR S&P 500 ETF Trust"),
            ("VOO", "뱅가드 S&P500", "Vanguard S&P 500 ETF"),
            ("VTI", "미국 전체주식 ETF", "Vanguard Total Stock Market ETF"),
            ("SCHD", "슈왑 미국 배당주", "Schwab U.S. Dividend Equity ETF"),
            ("GLD", "금 현물 ETF", "SPDR Gold Shares"),
            ("SOXL", "반도체 3배 ETF", "Direxion Daily Semiconductor Bull 3X"),
            ("SGOV", "초단기 국채 ETF", "iShares 0-3 Month Treasury Bond ETF"),
            ("BIL", "미국 1-3개월 국채", "SPDR Bloomberg 1-3 Month T-Bill ETF"),
        ],
        _ => &[],
    };
    list.iter()
        .map(|(sym, kr, eng)| {
            json!({
                "symbol": sym,
                "name": kr,
                "market": market_code,
                "englishName": eng,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::storage::sqlite_store::SqliteStore;
    use axum::{routing::post, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    fn test_store_and_crypto() -> (TempDir, Arc<dyn Store>, Arc<Crypto>) {
        let dir = TempDir::new().unwrap();
        let cfg = Config::test_default(dir.path().to_path_buf());
        let store: Arc<dyn Store> = Arc::new(SqliteStore::new(dir.path(), "test.db").unwrap());
        let crypto = Arc::new(Crypto::from_config(&cfg).unwrap());
        (dir, store, crypto)
    }

    fn test_client_with_base(
        base_url: String,
        is_mock: bool,
        limiter: Arc<KiwoomRateLimiter>,
    ) -> (TempDir, KiwoomClient) {
        let (dir, store, crypto) = test_store_and_crypto();
        let http = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let mut client = KiwoomClient::new(
            "test_app_key".to_string(),
            "test_secret_key".to_string(),
            "5012345610".to_string(),
            is_mock,
            store,
            crypto,
            http,
            None,
        )
        .unwrap();
        client.base_url = base_url;
        client.limiter = limiter;
        (dir, client)
    }

    #[test]
    fn parses_signed_kiwoom_numbers_and_strips_kr_prefix() {
        assert_eq!(parse_kiwoom_abs(Some(&json!("+71,500"))), Some(71500.0));
        assert_eq!(parse_kiwoom_abs(Some(&json!("-69800"))), Some(69800.0));
        assert_eq!(parse_kiwoom_signed(Some(&json!("-1,250"))), Some(-1250.0));
        assert_eq!(strip_kr_prefix("A005930"), "005930");
        assert_eq!(strip_kr_prefix("000660"), "000660");
        assert_eq!(strip_kr_prefix("AAPL"), "AAPL");
    }

    #[test]
    fn parses_kiwoom_expires_dt_kst_and_synthesizes_calendar() {
        let ts = parse_expires_dt("20261123180000").unwrap();
        assert!(ts > 1_700_000_000.0);
        let cal_kr = synthesize_market_calendar("KR");
        assert!(cal_kr.get("today").is_some());
        let cal_us = synthesize_market_calendar("US");
        assert!(cal_us.get("today").is_some());
    }

    #[test]
    fn us_calendar_matches_23_5_schedule_winter_summer_dst_holidays_and_early_close() {
        use crate::market::extras::session_status;
        let kst = FixedOffset::east_opt(9 * 3600).unwrap();
        let at_kst = |y: i32, m: u32, d: u32, h: u32, min: u32| -> DateTime<Utc> {
            kst.with_ymd_and_hms(y, m, d, h, min, 0)
                .single()
                .unwrap()
                .with_timezone(&Utc)
        };

        // 1) Winter EST (2026-12-09 Wed KST):
        //    - 10:30 KST = daily clearing break (10:00-11:00 KST) -> closed, next dayMarket 11:00 KST
        let t_break = at_kst(2026, 12, 9, 10, 30);
        let st_break = session_status("US", &synthesize_market_calendar_at("US", t_break), t_break);
        assert_eq!(st_break["open"], json!(false));
        assert_eq!(st_break["next"]["session"], json!("dayMarket"));
        assert_eq!(
            DateTime::parse_from_rfc3339(st_break["next"]["at"].as_str().unwrap())
                .unwrap()
                .with_timezone(&kst)
                .format("%Y-%m-%d %H:%M")
                .to_string(),
            "2026-12-09 11:00"
        );

        //    - 11:30 KST = 23/5 Overnight / dayMarket (11:00-18:00 KST)
        let t_day = at_kst(2026, 12, 9, 11, 30);
        let st_day = session_status("US", &synthesize_market_calendar_at("US", t_day), t_day);
        assert_eq!(st_day["open"], json!(true));
        assert_eq!(st_day["session"], json!("dayMarket"));
        assert_eq!(st_day["label"], json!("데이마켓"));

        //    - 18:30 KST = Pre-Market (18:00-23:30 KST)
        let t_pre = at_kst(2026, 12, 9, 18, 30);
        let st_pre = session_status("US", &synthesize_market_calendar_at("US", t_pre), t_pre);
        assert_eq!(st_pre["open"], json!(true));
        assert_eq!(st_pre["session"], json!("preMarket"));

        //    - 23:45 KST = Regular Market (23:30-06:00 KST)
        let t_reg = at_kst(2026, 12, 9, 23, 45);
        let st_reg = session_status("US", &synthesize_market_calendar_at("US", t_reg), t_reg);
        assert_eq!(st_reg["open"], json!(true));
        assert_eq!(st_reg["session"], json!("regularMarket"));
        assert_eq!(
            DateTime::parse_from_rfc3339(st_reg["until"].as_str().unwrap())
                .unwrap()
                .with_timezone(&kst)
                .format("%Y-%m-%d %H:%M")
                .to_string(),
            "2026-12-10 06:00"
        );

        //    - 07:00 KST (Dec 10) = After-Market (06:00-10:00 KST)
        let t_aft = at_kst(2026, 12, 10, 7, 0);
        let st_aft = session_status("US", &synthesize_market_calendar_at("US", t_aft), t_aft);
        assert_eq!(st_aft["open"], json!(true));
        assert_eq!(st_aft["session"], json!("afterMarket"));

        // 2) Monday 11:15 KST (Sunday 21:15 EST) opens weekly 23/5 dayMarket immediately
        let t_mon_open = at_kst(2026, 12, 7, 11, 15);
        let st_mon = session_status("US", &synthesize_market_calendar_at("US", t_mon_open), t_mon_open);
        assert_eq!(st_mon["open"], json!(true));
        assert_eq!(st_mon["session"], json!("dayMarket"));

        // 3) Summer EDT (2026-07-15 Wed KST): shifted 1 hour earlier
        //    - 10:15 KST = dayMarket (10:00-17:00 KST)
        let t_sum_day = at_kst(2026, 7, 15, 10, 15);
        let st_sum_day = session_status("US", &synthesize_market_calendar_at("US", t_sum_day), t_sum_day);
        assert_eq!(st_sum_day["open"], json!(true));
        assert_eq!(st_sum_day["session"], json!("dayMarket"));
        //    - 22:45 KST = regularMarket (22:30-05:00 KST)
        let t_sum_reg = at_kst(2026, 7, 15, 22, 45);
        let st_sum_reg = session_status("US", &synthesize_market_calendar_at("US", t_sum_reg), t_sum_reg);
        assert_eq!(st_sum_reg["open"], json!(true));
        assert_eq!(st_sum_reg["session"], json!("regularMarket"));
        assert_eq!(
            DateTime::parse_from_rfc3339(st_sum_reg["until"].as_str().unwrap())
                .unwrap()
                .with_timezone(&kst)
                .format("%Y-%m-%d %H:%M")
                .to_string(),
            "2026-07-16 05:00"
        );

        // 4) Exact UTC DST transition boundaries (2026-03-08 07:00Z spring forward, 2026-11-01 06:00Z fall back)
        assert_eq!(
            us_eastern_offset_utc(Utc.with_ymd_and_hms(2026, 3, 8, 6, 59, 0).unwrap()).local_minus_utc(),
            -5 * 3600
        );
        assert_eq!(
            us_eastern_offset_utc(Utc.with_ymd_and_hms(2026, 3, 8, 7, 0, 0).unwrap()).local_minus_utc(),
            -4 * 3600
        );
        assert_eq!(
            us_eastern_offset_utc(Utc.with_ymd_and_hms(2026, 11, 1, 5, 59, 0).unwrap()).local_minus_utc(),
            -4 * 3600
        );
        assert_eq!(
            us_eastern_offset_utc(Utc.with_ymd_and_hms(2026, 11, 1, 6, 0, 0).unwrap()).local_minus_utc(),
            -5 * 3600
        );

        // 5) Official NYSE/NASDAQ holidays & early close days (2026)
        assert!(is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap())); // New Year's
        assert!(is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 4, 3).unwrap())); // Good Friday
        assert!(is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 7, 3).unwrap())); // Independence Day observed
        assert!(is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 11, 26).unwrap())); // Thanksgiving
        assert!(is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 12, 25).unwrap())); // Christmas
        assert!(!is_us_market_holiday(NaiveDate::from_ymd_opt(2026, 12, 24).unwrap()));
        assert!(is_us_early_close(NaiveDate::from_ymd_opt(2026, 11, 27).unwrap())); // Black Friday
        assert!(is_us_early_close(NaiveDate::from_ymd_opt(2026, 12, 24).unwrap())); // Christmas Eve

        // Christmas Eve 2026 regularMarket ends at 13:00 EST = 2026-12-25 03:00 KST
        let xmas_eve = build_day_sessions("US", NaiveDate::from_ymd_opt(2026, 12, 24).unwrap());
        let reg_end = DateTime::parse_from_rfc3339(xmas_eve["regularMarket"]["endTime"].as_str().unwrap())
            .unwrap()
            .with_timezone(&kst);
        assert_eq!(reg_end.format("%Y-%m-%d %H:%M").to_string(), "2026-12-25 03:00");

        // Christmas Day 2026 is closed (no regularMarket)
        let xmas = build_day_sessions("US", NaiveDate::from_ymd_opt(2026, 12, 25).unwrap());
        assert!(xmas.get("regularMarket").is_none());
    }

    #[test]
    fn live_and_mock_rate_limiter_defaults_enforce_3_and_2_rps() {
        let live = KiwoomRateLimiter::new(KIWOOM_LIVE_MAX_RPS, Duration::from_millis(KIWOOM_RATE_WINDOW_MS));
        assert_eq!(live.max_per_window(), 3);
        assert_eq!(live.min_gap(), Duration::from_millis(367));
        // 3 consecutive gaps strictly exceed 1000ms to prevent 4 calls in any 1s server window
        assert!(live.min_gap().as_millis() * 3 > 1000);

        let mock = KiwoomRateLimiter::new(KIWOOM_MOCK_MAX_RPS, Duration::from_millis(KIWOOM_RATE_WINDOW_MS));
        assert_eq!(mock.max_per_window(), 2);
        assert_eq!(mock.min_gap(), Duration::from_millis(550));
    }

    #[test]
    fn detects_kiwoom_rate_limit_signals_and_computes_backoff() {
        assert!(is_kiwoom_rate_limit(429, 0, ""));
        assert!(is_kiwoom_rate_limit(200, 5, "허용된 요청 개수를 초과하였습니다."));
        assert!(is_kiwoom_rate_limit(200, 99, "초당 호출 횟수를 초과했습니다"));
        assert!(is_kiwoom_rate_limit(400, 0, "Too Many Requests"));
        assert!(!is_kiwoom_rate_limit(200, 8005, "유효하지 않은 토큰입니다"));
        assert!(!is_kiwoom_rate_limit(200, 2, "종목코드 오류"));

        assert_eq!(rate_limit_backoff(0, None), Duration::from_millis(1_000));
        assert_eq!(rate_limit_backoff(1, None), Duration::from_millis(2_000));
        assert_eq!(rate_limit_backoff(2, None), Duration::from_millis(3_500));
        assert_eq!(rate_limit_backoff(0, Some(2.5)), Duration::from_millis(2_500));
        assert_eq!(rate_limit_backoff(0, Some(30.0)), Duration::from_millis(5_000));
    }

    #[test]
    fn shared_limiter_is_reused_per_appkey_and_isolated_by_env() {
        let (_dir, store, crypto) = test_store_and_crypto();
        let http = Client::new();

        let c1 = KiwoomClient::new(
            "shared_appkey_alpha".into(),
            "sec".into(),
            "1111".into(),
            false,
            store.clone(),
            crypto.clone(),
            http.clone(),
            None,
        )
        .unwrap();
        let c2 = KiwoomClient::new(
            "shared_appkey_alpha".into(),
            "sec".into(),
            "2222".into(),
            false,
            store.clone(),
            crypto.clone(),
            http.clone(),
            None,
        )
        .unwrap();
        let c_mock = KiwoomClient::new(
            "shared_appkey_alpha".into(),
            "sec".into(),
            "1111".into(),
            true,
            store.clone(),
            crypto.clone(),
            http.clone(),
            None,
        )
        .unwrap();
        let c_other = KiwoomClient::new(
            "shared_appkey_beta".into(),
            "sec".into(),
            "1111".into(),
            false,
            store,
            crypto,
            http,
            None,
        )
        .unwrap();

        assert!(Arc::ptr_eq(c1.limiter(), c2.limiter()));
        assert!(!Arc::ptr_eq(c1.limiter(), c_mock.limiter()));
        assert!(!Arc::ptr_eq(c1.limiter(), c_other.limiter()));
    }

    #[tokio::test]
    async fn sliding_window_limiter_enforces_3_per_window_and_shared_penalize() {
        let window = Duration::from_millis(120);
        let limiter = Arc::new(KiwoomRateLimiter::new(3, window));
        let mut handles = Vec::new();
        for _ in 0..5 {
            let l = limiter.clone();
            handles.push(tokio::spawn(async move {
                l.acquire().await;
                Instant::now()
            }));
        }
        let mut times = Vec::new();
        for h in handles {
            times.push(h.await.unwrap());
        }
        times.sort();

        // Consecutive slots must respect min_gap (40ms, small OS timer tolerance)
        for pair in times.windows(2) {
            let gap = pair[1].saturating_duration_since(pair[0]);
            assert!(
                gap >= Duration::from_millis(32),
                "expected consecutive gap >= 32ms, got {gap:?}"
            );
        }
        // 4th request must fall outside the 120ms rolling window of the 1st request
        assert!(
            times[3].saturating_duration_since(times[0]) >= Duration::from_millis(110),
            "4th request entered 3-req rolling window: {:?}",
            times[3].saturating_duration_since(times[0])
        );
        assert!(
            times[4].saturating_duration_since(times[1]) >= Duration::from_millis(110),
            "5th request entered 3-req rolling window: {:?}",
            times[4].saturating_duration_since(times[1])
        );

        // Shared 429 cooldown pushes back the next acquire immediately
        limiter.penalize(Duration::from_millis(90));
        let t0 = Instant::now();
        limiter.acquire().await;
        let waited = t0.elapsed();
        assert!(
            waited >= Duration::from_millis(75),
            "expected penalize wait >= 75ms, got {waited:?}"
        );
    }

    #[tokio::test]
    async fn tr_post_retries_kiwoom_return_code_5_only_for_reads() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = hits.clone();
        let orders = Arc::new(AtomicUsize::new(0));
        let attempts = orders.clone();
        let app = Router::new()
            .route(
                "/oauth2/token",
                post(|| async {
                    Json(json!({
                        "return_code": 0,
                        "token": "tok_live_test",
                        "expires_dt": "20991231235959",
                    }))
                }),
            )
            .route(
                "/api/dostk/ordr",
                post(move || {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    async { Json(json!({"return_code":5, "return_msg":"호출 횟수 초과"})) }
                }),
            )
            .route(
                "/api/dostk/stkinfo",
                post(move || {
                    let hits = hits_clone.clone();
                    async move {
                        let n = hits.fetch_add(1, Ordering::SeqCst);
                        if n == 0 {
                            Json(json!({
                                "return_code": 5,
                                "return_msg": "허용된 요청 개수를 초과하였습니다."
                            }))
                        } else {
                            Json(json!({
                                "return_code": 0,
                                "cur_prc": "+72000",
                                "stk_nm": "삼성전자",
                            }))
                        }
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let limiter = Arc::new(KiwoomRateLimiter::new(3, Duration::from_millis(30)));
        let (_dir, client) = test_client_with_base(format!("http://{addr}"), false, limiter);
        let (val, _, _) = client
            .tr_post("/api/dostk/stkinfo", "ka10001", &json!({ "stk_cd": "005930" }), "N", "")
            .await
            .expect("should succeed after return_code=5 retry");
        assert_eq!(val["cur_prc"], json!("+72000"));
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        let err = client.tr_post("/api/dostk/ordr", "kt10002", &json!({}), "N", "").await.unwrap_err();
        assert_eq!(err.status, 429);
        assert_eq!(orders.load(Ordering::SeqCst), 1);
        server.abort();
    }

    #[test]
    fn partial_order_pages_never_report_an_empty_account_or_choose_a_duplicate_id() {
        let mut warnings = Vec::new();
        let malformed = (json!({"return_code":0}), "N".into(), String::new());
        assert!(order_page(Ok(malformed), &["oso"], "국내", &mut warnings).is_none());
        assert_eq!(warnings.len(), 1);
        let empty = (json!({"oso":[]}), "N".into(), String::new());
        assert!(order_page(Ok(empty), &["oso"], "국내", &mut warnings).is_some());
        assert_eq!(warnings.len(), 1);
        let partial = json!({"orders":[], "warnings":warnings});
        assert_eq!(find_order(&partial, "one").unwrap_err().code, "order_lookup_incomplete");
        let both = json!({"orders":[{"orderId":"one","currency":"KRW"},{"orderId":"one","currency":"USD"}]});
        assert_eq!(find_order(&both, "one").unwrap_err().code, "ambiguous_order");
    }

    struct PagedHoldings;

    #[async_trait]
    impl KiwoomHttpOverride for PagedHoldings {
        async fn tr_post(&self, _: bool, _: &str, api_id: &str, _: &Value, cont: &str, key: &str) -> ApiResult<Value> {
            match (api_id, cont, key) {
                ("kt00018", "N", "") => Ok(json!({
                    "cont_yn":"Y", "next_key":"more",
                    "acnt_evlt_remn_indv_tot":[{"stk_cd":"A005930","rmnd_qty":"5","pur_pric":"72000"}],
                })),
                ("kt00018", "Y", "more") => Ok(json!({
                    "acnt_evlu_remn_indv_tot":[
                        {"stk_cd":"A000660","rmnd_qty":"2","cur_prc":"-145000"},
                        {"stk_cd":"A012345","rmnd_qty":"-5","cur_prc":"11000"},
                    ],
                })),
                ("ust21070", "N", "") => Err(ApiError::bad_gateway("unavailable", "outside test market")),
                _ => panic!("unexpected holdings request"),
            }
        }
    }

    #[tokio::test]
    async fn holdings_missing_prices_are_not_entry_prices_and_partial_markets_are_visible() {
        let (_dir, store, crypto) = test_store_and_crypto();
        let client = KiwoomClient::new(
            "fake".into(), "fake".into(), "1234".into(), false, store, crypto,
            Client::new(), Some(Arc::new(PagedHoldings)),
        ).unwrap();
        let report = client.fetch_holdings(HoldingsPurpose::Display).await.unwrap();
        assert_eq!(report["items"].as_array().unwrap().len(), 2);
        assert!(report["items"][0]["lastPrice"].is_null());
        assert_eq!(report["items"][1]["lastPrice"], 145000.0);
        assert_eq!(report["incomplete_markets"], json!(["KR", "US"]));
        let sellable = client.fetch_sellable_quantity("005930").await.unwrap();
        assert_eq!(sellable["sellableQuantity"], 0.0);
    }

    struct RateLimitedOverride {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl KiwoomHttpOverride for RateLimitedOverride {
        async fn tr_post(
            &self,
            _is_mock: bool,
            _path: &str,
            api_id: &str,
            _body: &Value,
            _cont_yn: &str,
            _next_key: &str,
        ) -> ApiResult<Value> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if api_id == "usa10098" {
                return Ok(json!({ "list": [{ "stex_tp": "ND" }] }));
            }
            if api_id == "ust21070" {
                return Ok(json!({ "result_list": [] }));
            }
            Err(ApiError::too_many_requests(
                "kiwoom_rate_limited",
                "허용된 요청 개수를 초과하였습니다.",
            ))
        }
    }

    #[tokio::test]
    async fn us_fallback_and_sellable_qty_do_not_waste_extra_calls_on_rate_limit() {
        let (_dir, store, crypto) = test_store_and_crypto();
        let ov = Arc::new(RateLimitedOverride {
            calls: AtomicUsize::new(0),
        });
        let client = KiwoomClient::new(
            "ov_app".into(),
            "ov_sec".into(),
            "1234".into(),
            false,
            store,
            crypto,
            Client::new(),
            Some(ov.clone()),
        )
        .unwrap();

        // 1) US sellable quantity with empty ust21070 result returns 0 in a single call (no fallback to fetch_holdings)
        let sq = client
            .canonical_request(
                "GET",
                "/api/v1/sellable-quantity",
                Some(&HashMap::from([("symbol".into(), "AAPL".into())])),
                None,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sq["sellableQuantity"], json!(0.0));
        assert_eq!(ov.calls.load(Ordering::SeqCst), 1);

        // 2) US price 429 aborts exchange fallback & multi-symbol loop immediately
        ov.calls.store(0, Ordering::SeqCst);
        let err = client
            .canonical_request(
                "GET",
                "/api/v1/prices",
                Some(&HashMap::from([("symbols".into(), "AAPL,NVDA,AAPL".into())])),
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err.status, 429);
        assert_eq!(err.code, "kiwoom_rate_limited");
        // 1 call for usa10098 (exch lookup) + 1 call for usa20100 (429 -> immediately aborts without NY/NA or NVDA!)
        assert_eq!(ov.calls.load(Ordering::SeqCst), 2);
    }
}
