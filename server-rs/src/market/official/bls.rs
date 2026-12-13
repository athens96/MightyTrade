//! Monthly U.S. Bureau of Labor Statistics data. The four series are requested together.
use super::{Failure, Request, Transport};
use chrono::{Datelike, Months, NaiveDate};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

const CPI: &str = "CUUR0000SA0";
const CORE: &str = "CUUR0000SA0L1E";
const UNEMPLOYMENT: &str = "LNS14000000";
const PAYROLL: &str = "CES0000000001";
pub(super) const IDS: [&str; 4] = [CPI, CORE, UNEMPLOYMENT, PAYROLL];

#[derive(Default, Clone, Copy)]
struct Reading {
    amount: Option<f64>,
    preliminary: bool,
    noted: bool,
}

#[derive(Serialize, Debug)]
struct Point {
    month: String,
    raw: Option<f64>,
    value: Option<f64>,
    preliminary: bool,
    noted: bool,
}

#[derive(Serialize, Debug)]
struct Series {
    id: &'static str,
    months: Vec<Point>,
}

#[derive(Serialize, Debug)]
pub(super) struct Economy {
    series: Vec<Series>,
}

type History = BTreeMap<NaiveDate, Reading>;

fn series(id: &'static str, data: &History) -> Option<Series> {
    let last = *data.keys().next_back()?;
    let mut months = Vec::with_capacity(13);
    for index in (0..13).rev() {
        let date = last.checked_sub_months(Months::new(index))?;
        let current = data.get(&date).copied().unwrap_or_default();
        let prior = match id {
            CPI | CORE => data.get(&date.checked_sub_months(Months::new(12))?),
            PAYROLL => data.get(&date.checked_sub_months(Months::new(1))?),
            _ => None,
        }
        .copied()
        .unwrap_or_default();
        let value = match id {
            CPI | CORE => current
                .amount
                .zip(prior.amount)
                .map(|(a, b)| (a / b - 1.0) * 100.0),
            // CES reports thousands. The displayed monthly change is in individual jobs.
            PAYROLL => current
                .amount
                .zip(prior.amount)
                .map(|(a, b)| ((a - b) * 1000.0).round()),
            _ => current.amount,
        };
        months.push(Point {
            month: date.format("%Y-%m").to_string(),
            raw: current.amount,
            value: value.filter(|n| n.is_finite()),
            preliminary: current.preliminary || prior.preliminary,
            noted: current.noted || prior.noted,
        });
    }
    Some(Series { id, months })
}

fn period(row: &Value, today: NaiveDate) -> Option<NaiveDate> {
    let year: i32 = row["year"].as_str()?.parse().ok()?;
    let code = row["period"].as_str()?;
    if code.len() != 3 || year < today.year() - 4 {
        return None;
    }
    let month = code.strip_prefix('M')?.parse().ok()?;
    let date = NaiveDate::from_ymd_opt(year, month, 1)?;
    // Reject annual averages (M13) and periods which have not closed.
    (date < today.with_day(1)?).then_some(date)
}

fn read(id: &str, row: &Value) -> Reading {
    let raw = &row["value"];
    let amount = raw
        .as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|&n| {
            n.is_finite()
                && if id == UNEMPLOYMENT {
                    (0.0..=100.0).contains(&n)
                } else {
                    n > 0.0 && n < 1.0e9
                }
        });
    let mut value = Reading {
        amount,
        ..Reading::default()
    };
    if let Some(notes) = row["footnotes"].as_array() {
        for note in notes {
            let code = note["code"].as_str().unwrap_or("").trim();
            let text = note["text"].as_str().unwrap_or("").trim();
            if code.eq_ignore_ascii_case("P") || text.eq_ignore_ascii_case("preliminary") {
                value.preliminary = true;
            } else if !code.is_empty() || !text.is_empty() {
                value.noted = true;
            }
        }
    }
    value
}

fn parse(bytes: &[u8], today: NaiveDate) -> Result<Economy, Failure> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| Failure::Unavailable)?;
    if doc["status"] != "REQUEST_SUCCEEDED" {
        let text = doc["message"].to_string().to_ascii_lowercase();
        return Err(if text.contains("threshold") || text.contains("limit") {
            Failure::RateLimited
        } else {
            Failure::Unavailable
        });
    }
    let all = doc["Results"]["series"]
        .as_array()
        .ok_or(Failure::Unavailable)?;
    let mut out = Vec::new();
    for id in IDS {
        let mut found = all.iter().filter(|s| s["seriesID"] == id);
        let Some(rows) = found.next().and_then(|s| s["data"].as_array()) else {
            continue;
        };
        if found.next().is_some() || rows.len() > 80 {
            continue;
        }
        let mut data = History::new();
        for row in rows {
            let Some(date) = period(row, today) else {
                continue;
            };
            // Conflicting duplicate observations cannot be safely resolved by input order.
            data.entry(date)
                .and_modify(|v| {
                    *v = Reading {
                        noted: true,
                        ..Reading::default()
                    }
                })
                .or_insert_with(|| read(id, row));
        }
        if data.values().any(|r| r.amount.is_some()) {
            if let Some(item) = series(id, &data) {
                out.push(item);
            }
        }
    }
    if out.is_empty() {
        return Err(Failure::Unavailable);
    }
    Ok(Economy { series: out })
}

pub(super) async fn load(remote: &dyn Transport, today: NaiveDate) -> Result<Economy, Failure> {
    parse(&remote.fetch(Request::Bls).await?, today)
}

pub(super) fn example(today: NaiveDate) -> Economy {
    let mut out = Vec::new();
    let last = today.with_day(1).unwrap() - Months::new(1);
    for id in IDS {
        let mut data = History::new();
        for i in 0..25 {
            let t = f64::from(24 - i);
            let n = match id {
                CPI => 300.0 + t * 0.61 + (t * 0.48).sin() * 1.1,
                CORE => 315.0 + t * 0.76 + (t * 0.28).sin(),
                UNEMPLOYMENT => (40.0 + (t * 0.7).sin() * 3.0).round() / 10.0,
                _ => 150000.0 + t * 90.0 + ((t * 1.5).cos() * 122.0).round(),
            };
            data.insert(
                last - Months::new(i),
                Reading {
                    amount: Some(n),
                    preliminary: id == PAYROLL && i < 2,
                    noted: false,
                },
            );
        }
        out.push(series(id, &data).unwrap());
    }
    Economy { series: out }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::market::models::Market;
    use chrono::Utc;
    use serde_json::json;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, 15).unwrap()
    }

    fn stats(rows: Value) -> Economy {
        parse(
            &serde_json::to_vec(&json!({"status":"REQUEST_SUCCEEDED","Results":{"series":rows}}))
                .unwrap(),
            day(),
        )
        .unwrap()
    }

    #[test]
    fn uses_exact_year_and_month_and_retains_missing_periods() {
        let d = stats(json!([
            {"seriesID":CPI,"data":[
                {"year":"2025","period":"M02","value":"200"},
                {"year":"2026","period":"M03","value":"999"},
                {"year":"2026","period":"M02","value":"207.0"},
                {"year":"2026","period":"M01","value":"204"},
                {"year":"2025","period":"M01","value":"-","footnotes":[{"code":"X"}]},
                {"year":"2025","period":"M13","value":"300"}
            ]},
            {"seriesID":"other","data":[]}
        ]));
        assert_eq!(d.series.len(), 1);
        let points = &d.series[0].months;
        assert_eq!(points.len(), 13);
        assert_eq!(points[12].month, "2026-02");
        assert!((points[12].value.unwrap() - 3.5).abs() < 1e-8);
        assert_eq!(points[11].raw, Some(204.0));
        assert_eq!(points[11].value, None);
        assert!(points[11].noted);
        assert_eq!(points[10].raw, None);
    }

    #[test]
    fn employment_is_not_a_percentage_and_is_not_interpolated() {
        let d = stats(json!([
            {"seriesID":PAYROLL,"data":[
                {"year":"2026","period":"M02","value":"150100"},
                {"year":"2026","period":"M01","value":"150200","footnotes":[{"code":"P"}]},
                {"year":"2025","period":"M11","value":"150001"}
            ]},
            {"seriesID":UNEMPLOYMENT,"data":[
                {"year":"2026","period":"M01","value":0},
                {"year":"2026","period":"M02","value":"4.2"}
            ]}
        ]));
        assert_eq!(d.series[0].id, UNEMPLOYMENT);
        assert_eq!(d.series[0].months[12].value, Some(4.2));
        assert_eq!(d.series[0].months[11].value, Some(0.0));
        let jobs = &d.series[1].months;
        assert_eq!(jobs[12].value, Some(-100000.0));
        assert!(jobs[12].preliminary);
        assert_eq!(jobs[11].value, None);
    }

    #[test]
    fn unknown_or_duplicate_series_and_bad_values_cannot_masquerade_as_data() {
        let d = stats(json!([
            {"seriesID":CORE,"data":[{"year":"2026","period":"M01","value":"333"}]},
            {"seriesID":CORE,"data":[{"year":"2026","period":"M01","value":"355"}]},
            {"seriesID":UNEMPLOYMENT,"data":[
                {"year":"2025","period":"M12","value":"4.4"},
                {"year":"2026","period":"M01","value":"4.5"},
                {"year":"2026","period":"M01","value":"4.2"},
                {"year":"2026","period":"M02","value":"NaN"}
            ]}
        ]));
        assert_eq!(d.series.len(), 1);
        assert_eq!(d.series[0].months[10].value, Some(4.4));
        assert_eq!(d.series[0].months[11].value, None);
        assert_eq!(d.series[0].months[12].value, None);
        assert!(matches!(
            parse(
                br#"{"status":"REQUEST_NOT_PROCESSED","message":["daily threshold"]}"#,
                day()
            ),
            Err(Failure::RateLimited)
        ));
        assert!(matches!(parse(b"{}", day()), Err(Failure::Unavailable)));
    }

    #[tokio::test]
    #[ignore = "optional public BLS check, one anonymous query"]
    async fn public_bls_schema_and_anonymous_request() {
        let remote = super::super::transport::Live::new(true).unwrap();
        let today = Market::US.local_date(Utc::now());
        let data = load(&remote, today).await.unwrap();
        assert_eq!(data.series.len(), 4);
        for item in data.series {
            assert!(item.months.iter().any(|p| p.value.is_some()));
            println!(
                "BLS {} through {}",
                item.id,
                item.months.last().unwrap().month
            );
        }
        assert!(matches!(
            load(&remote, today).await,
            Err(Failure::RateLimited)
        ));
    }
}
