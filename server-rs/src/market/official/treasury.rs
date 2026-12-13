use super::transport::{Request, Transport};
use super::Failure;
use chrono::{Datelike, Months, NaiveDate};
use quick_xml::{events::Event, Reader};
use serde::Serialize;
use std::collections::BTreeMap;

const TENORS: [(&str, &str); 14] = [
    ("BC_1MONTH", "1개월"),
    ("BC_1_5MONTH", "1.5개월"),
    ("BC_2MONTH", "2개월"),
    ("BC_3MONTH", "3개월"),
    ("BC_4MONTH", "4개월"),
    ("BC_6MONTH", "6개월"),
    ("BC_1YEAR", "1년"),
    ("BC_2YEAR", "2년"),
    ("BC_3YEAR", "3년"),
    ("BC_5YEAR", "5년"),
    ("BC_7YEAR", "7년"),
    ("BC_10YEAR", "10년"),
    ("BC_20YEAR", "20년"),
    ("BC_30YEAR", "30년"),
];
type Rates = [Option<f64>; TENORS.len()];
type History = BTreeMap<NaiveDate, Rates>;

#[derive(Debug, Serialize)]
pub(super) struct Curve {
    pub date: NaiveDate,
    pub previous_date: Option<NaiveDate>,
    pub comparison_date: Option<NaiveDate>,
    pub points: Vec<Point>,
    pub spread_10y_2y_bp: Option<f64>,
    pub spread_10y_3m_bp: Option<f64>,
    pub partial: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct Point {
    pub term: &'static str,
    pub rate: Option<f64>,
    pub previous: Option<f64>,
    pub comparison: Option<f64>,
    pub change_bp: Option<f64>,
}

fn parse(bytes: &[u8], month: NaiveDate) -> Result<History, Failure> {
    let xml = std::str::from_utf8(bytes).map_err(|_| Failure::Unavailable)?;
    let mut reader = Reader::from_str(xml);
    let mut rows = BTreeMap::new();
    let mut values = [None; TENORS.len()];
    let mut field = None;
    let mut date = None;
    let mut in_row = false;
    let mut seen_feed = false;
    let mut closed = false;
    let mut count = 0;
    loop {
        match reader.read_event().map_err(|_| Failure::Unavailable)? {
            Event::DocType(_) => return Err(Failure::Unavailable),
            Event::Start(tag) => {
                let name = tag.local_name();
                match name.as_ref() {
                    "feed" => seen_feed = true,
                    "properties" => {
                        values.fill(None);
                        date = None;
                        in_row = true;
                        count += 1;
                    }
                    "NEW_DATE" if in_row => field = Some(TENORS.len()),
                    name if in_row => field = TENORS.iter().position(|(field, _)| *field == name),
                    _ => {}
                }
            }
            Event::Text(value) if in_row => {
                if let Some(index) = field {
                    if index == TENORS.len() {
                        date = value
                            .trim()
                            .get(..10)
                            .and_then(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok());
                    } else {
                        values[index] = value
                            .trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|x| x.is_finite() && x.abs() <= 100.0);
                    }
                }
            }
            Event::End(tag) => {
                field = None;
                if tag.local_name().as_ref() == "properties" {
                    in_row = false;
                    if let Some(day) = date {
                        if day.year() == month.year()
                            && day.month() == month.month()
                            && values.iter().any(Option::is_some)
                        {
                            rows.insert(day, values);
                        }
                    }
                }
                if tag.local_name().as_ref() == "feed" {
                    closed = true;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !seen_feed || !closed || in_row || (count > 0 && rows.is_empty()) {
        return Err(Failure::Unavailable);
    }
    Ok(rows)
}

fn bp(long: Option<f64>, short: Option<f64>) -> Option<f64> {
    Some(((long? - short?) * 10_000.0).round() / 100.0)
}

fn curve(history: &History, today: NaiveDate, partial: bool) -> Result<Curve, Failure> {
    let mut dates = history.range(..=today).rev();
    let (&date, latest) = dates.next().ok_or(Failure::Unavailable)?;
    let previous = dates.next();
    let comparison = dates.nth(18); // 20 observations before the latest.
    let points = TENORS
        .iter()
        .enumerate()
        .map(|(i, &(_, term))| {
            let prev = previous.and_then(|(_, values)| values[i]);
            Point {
                term,
                rate: latest[i],
                previous: prev,
                comparison: comparison.and_then(|(_, values)| values[i]),
                change_bp: bp(latest[i], prev),
            }
        })
        .collect();
    Ok(Curve {
        date,
        previous_date: previous.map(|(d, _)| *d),
        comparison_date: comparison.map(|(d, _)| *d),
        points,
        spread_10y_2y_bp: bp(latest[11], latest[7]),
        spread_10y_3m_bp: bp(latest[11], latest[3]),
        partial,
    })
}

async fn month(transport: &dyn Transport, date: NaiveDate) -> Result<History, Failure> {
    let bytes = transport
        .fetch(Request::Treasury {
            month: date.format("%Y%m").to_string(),
        })
        .await?;
    parse(&bytes, date)
}

pub(super) async fn load(transport: &dyn Transport, today: NaiveDate) -> Result<Curve, Failure> {
    let previous_month = today
        .checked_sub_months(Months::new(1))
        .ok_or(Failure::Unavailable)?;
    let mut rows = month(transport, today).await?;
    let mut partial = false;
    if rows.len() < 21 {
        match month(transport, previous_month).await {
            Ok(prev) => rows.extend(prev),
            Err(_) if !rows.is_empty() => partial = true,
            Err(error) => return Err(error),
        }
    }
    curve(&rows, today, partial)
}

pub(super) fn example(today: NaiveDate) -> Curve {
    let mut rows = History::new();
    for offset in 0..=20 {
        let day = today - chrono::Duration::days(offset);
        let data = [
            4.4, 4.4, 4.38, 4.35, 4.32, 4.23, 4.12, 4.01, 4.02, 4.09, 4.14, 4.22, 4.48, 4.49,
        ];
        rows.insert(
            day,
            data.map(|v| Some((v * 100.0_f64 + (offset as f64).sqrt() * 2.0).round() / 100.0)),
        );
    }
    curve(&rows, today, false).expect("non-empty example curve")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_namespaced_yields_and_negative_spreads_without_imputing_missing_values() {
        let xml = br#"<feed xmlns:m="urn:m" xmlns:d="urn:d">
            <entry><m:properties><d:NEW_DATE>2026-01-06T00:00:00</d:NEW_DATE><d:BC_2YEAR>4.12</d:BC_2YEAR>
            <d:BC_10YEAR>4.00</d:BC_10YEAR><d:BC_3MONTH m:null="true"/></m:properties></entry>
            <entry><m:properties><d:NEW_DATE>2026-01-05T00:00:00</d:NEW_DATE><d:BC_10YEAR>4.03</d:BC_10YEAR></m:properties></entry>
            <entry><m:properties><d:NEW_DATE>2026-01-09T00:00:00</d:NEW_DATE><d:BC_10YEAR>9.03</d:BC_10YEAR></m:properties></entry>
        </feed>"#;
        let day = NaiveDate::from_ymd_opt(2026, 1, 6).unwrap();
        let values = curve(&parse(xml, day).unwrap(), day, false).unwrap();
        assert_eq!(values.date, day);
        assert_eq!(values.previous_date, day.pred_opt());
        assert_eq!(values.spread_10y_2y_bp, Some(-12.0));
        assert_eq!(values.spread_10y_3m_bp, None);
        assert_eq!(values.points[11].change_bp, Some(-3.0));
        assert_eq!(values.points[7].change_bp, None);
        assert!(values.comparison_date.is_none());
        assert!(parse(b"<html>try later</html>", day).is_err());
        assert!(parse(b"<!DOCTYPE feed><feed></feed>", day).is_err());
    }
}
