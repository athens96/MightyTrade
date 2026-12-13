use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use super::{public_http, round2, HTTP};
use crate::market::{is_live_provider, models::Market, provider_name};
use crate::state::AppState;

static CACHE: Mutex<Option<(Instant, Value)>> = Mutex::const_new(None);

pub fn classify_macro_temperature(vix: Option<f64>) -> (&'static str, &'static str, &'static str) {
    match vix.filter(|v| v.is_finite() && *v > 0.0) {
        Some(v) if v < 16.0 => (
            "calm",
            "낮은 변동성",
            "VIX가 16 미만입니다. 최근 예상 변동폭이 작은 구간입니다.",
        ),
        Some(v) if v < 24.0 => (
            "neutral",
            "보통",
            "VIX가 16 이상 24 미만입니다. 이 구간은 앱에서 정한 참고 기준입니다.",
        ),
        Some(v) if v < 32.0 => (
            "caution",
            "높은 변동성",
            "VIX가 24 이상 32 미만입니다. 예상 변동폭이 커진 구간입니다.",
        ),
        Some(_) => (
            "fear",
            "매우 높은 변동성",
            "VIX가 32 이상입니다. 예상 변동폭이 매우 큰 구간입니다.",
        ),
        None => (
            "unknown",
            "판단 보류",
            "최근 VIX 기준일과 값을 확인할 수 없어 변동성 판단을 보류합니다.",
        ),
    }
}

struct Series {
    id: &'static str,
    name: &'static str,
    symbol: &'static str,
    unit: &'static str,
    help: &'static str,
}

const SERIES: [Series; 4] = [
    Series { id: "vix", name: "VIX 공포지수", symbol: "^VIX", unit: "pt",
        help: "미국 S&P 500 옵션 가격으로 본 향후 30일의 예상 변동성입니다. 주가 방향을 뜻하지 않습니다." },
    Series { id: "usdkrw", name: "달러/원 환율", symbol: "KRW=X", unit: "원",
        help: "미국 달러 1달러를 원화로 환산한 값입니다." },
    Series { id: "us10y", name: "미국 10년물 금리", symbol: "^TNX", unit: "%",
        help: "미국 10년 만기 국채의 연간 수익률입니다. 1bp는 0.01%포인트입니다." },
    Series { id: "dxy", name: "달러 인덱스", symbol: "DX-Y.NYB", unit: "pt",
        help: "여러 통화에 비해 달러가 얼마나 강한지 보여줍니다." },
];

#[derive(Debug, Clone, Copy)]
struct Observation {
    last: f64,
    previous: Option<f64>,
    at: Option<DateTime<Utc>>,
}

fn observation(payload: &Value, series: &Series) -> Option<Observation> {
    let result = payload.pointer("/chart/result/0")?;
    if result.pointer("/meta/symbol")?.as_str()? != series.symbol {
        return None;
    }
    let bars = result.pointer("/indicators/quote/0/close")?.as_array()?;
    let mut valid = bars.iter().enumerate().rev().filter_map(|(index, v)| {
        let price = v.as_f64().filter(|x| x.is_finite() && *x > 0.0)?;
        Some((index, price))
    });
    let (index, last) = valid.next()?;
    let at = result
        .get("timestamp")
        .and_then(|ts| ts.get(index))?
        .as_i64()
        .and_then(|ts| DateTime::from_timestamp(ts, 0));
    Some(Observation {
        last,
        previous: valid.next().map(|v| v.1),
        at,
    })
}

async fn fetch(series: &Series) -> Option<Observation> {
    let url = format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{}",
        urlencoding::encode(series.symbol)
    );
    let payload =
        public_http::json(HTTP.get(url).query(&[("range", "5d"), ("interval", "1d")])).await?;
    observation(&payload, series)
}

fn snapshot(quotes: [Option<Observation>; 4], now: DateTime<Utc>, mock: bool) -> Value {
    let mut vix = None;
    let indicators: Vec<Value> = SERIES
        .iter()
        .zip(quotes)
        .map(|(series, quote)| {
            let last = quote.map(|v| v.last);
            let prev = quote.and_then(|v| v.previous);
            let at = quote.and_then(|v| v.at);
            let stale = at.is_none_or(|ts| !(-300..=4 * 86400).contains(&(now - ts).num_seconds()));
            if series.id == "vix" && !stale {
                vix = last;
            }
            let change = last
                .zip(prev)
                .map(|(last, prev)| round2((last / prev - 1.0) * 100.0));
            let change_bp = if series.id == "us10y" {
                last.zip(prev)
                    .map(|(last, prev)| round2((last - prev) * 100.0))
            } else {
                None
            };
            json!({
                "id": series.id, "name": series.name, "symbol": series.symbol,
                "unit": series.unit, "help": series.help, "value": last.map(round2),
                "change_pct": change, "change_bp": change_bp,
                "as_of": at.map(|dt| dt.to_rfc3339()), "stale": stale
            })
        })
        .collect();
    let (temp, label, summary) = classify_macro_temperature(vix);
    json!({
        "source": if mock { "mock" } else { "yahoo" },
        "updated_at": now.to_rfc3339(),
        "temperature": temp, "temperature_label": label, "summary": summary,
        "indicators": indicators
    })
}

pub(super) fn mock_macro_snapshot() -> Value {
    let now = Utc::now();
    snapshot(
        [
            (17.4, 17.72),
            (1385.5, 1382.05),
            (4.22, 4.24),
            (104.3, 104.17),
        ]
        .map(|(last, prev)| {
            Some(Observation {
                last,
                previous: Some(prev),
                at: Some(now),
            })
        }),
        now,
        true,
    )
}

pub async fn get_macro_snapshot(state: &AppState) -> Value {
    if ![Market::KR, Market::US]
        .iter()
        .any(|&m| is_live_provider(&provider_name(state, m)))
    {
        return mock_macro_snapshot();
    }
    // Only the requester that observes an expired entry calls the four public endpoints.
    let mut cache = CACHE.lock().await;
    if let Some((until, value)) = &*cache {
        if *until > Instant::now() {
            return value.clone();
        }
    }
    let (vix, usdkrw, us10y, dxy) = tokio::join!(
        fetch(&SERIES[0]),
        fetch(&SERIES[1]),
        fetch(&SERIES[2]),
        fetch(&SERIES[3])
    );
    let quotes = [vix, usdkrw, us10y, dxy];
    let ttl = if quotes.iter().any(Option::is_none) {
        90
    } else {
        900
    };
    let value = snapshot(quotes, Utc::now(), false);
    *cache = Some((Instant::now() + Duration::from_secs(ttl), value.clone()));
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_source_time_and_never_invents_a_flat_previous_day() {
        let payload = json!({"chart":{"result":[{
            "meta":{"symbol":"^VIX"}, "timestamp":[100,200,300],
            "indicators":{"quote":[{"close":[null,19.4,null]}]}
        }]}});
        let q = observation(&payload, &SERIES[0]).unwrap();
        assert_eq!(q.at.unwrap().timestamp(), 200);
        assert!(observation(&payload, &SERIES[1]).is_none());
        let result = snapshot(
            [Some(q), None, None, None],
            DateTime::from_timestamp(600_000, 0).unwrap(),
            false,
        );
        assert_eq!(result["temperature"], "unknown");
        assert_eq!(result["indicators"][0]["stale"], true);
        assert!(result["indicators"][0]["change_pct"].is_null());
        assert!(result["indicators"][1]["value"].is_null());
    }

    #[test]
    fn separates_yield_basis_points_from_relative_change() {
        let now = Utc::now();
        let rates = Observation {
            last: 4.10,
            previous: Some(4.0),
            at: Some(now),
        };
        let data = snapshot([None, None, Some(rates), None], now, false);
        assert_eq!(data["indicators"][2]["change_pct"], 2.5);
        assert_eq!(data["indicators"][2]["change_bp"], 10.0);
    }
}
