use super::{Annual, Failure, Filing, Statement};
use chrono::{NaiveDate, Utc};
use quick_xml::{events::Event, Reader};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor, Read};

const XML_LIMIT: u64 = 128 * 1024 * 1024;

fn digits(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn index(bytes: Vec<u8>) -> Result<HashMap<String, String>, Failure> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Failure::Unavailable)?;
    if zip.len() != 1 {
        return Err(Failure::Unavailable);
    }
    let file = zip.by_index(0).map_err(|_| Failure::Unavailable)?;
    if file.size() > XML_LIMIT
        || !file
            .name()
            .map_err(|_| Failure::Unavailable)?
            .eq_ignore_ascii_case("CORPCODE.xml")
    {
        return Err(Failure::Unavailable);
    }
    // Parse in memory without unpacking any paths onto disk.
    read_index(BufReader::new(file.take(XML_LIMIT + 1)))
}

fn read_index(reader: impl BufRead) -> Result<HashMap<String, String>, Failure> {
    let mut xml = Reader::from_reader(reader);
    let mut buf = Vec::with_capacity(256);
    let mut codes = HashMap::new();
    let (mut corp, mut stock) = (String::new(), String::new());
    let mut field = None;
    let mut in_list = false;
    let mut depth = 0usize;
    let mut closed = false;
    loop {
        match xml
            .read_event_into(&mut buf)
            .map_err(|_| Failure::Unavailable)?
        {
            Event::DocType(_) => return Err(Failure::Unavailable),
            Event::Start(tag) => {
                depth += 1;
                if depth > 12 || closed {
                    return Err(Failure::Unavailable);
                }
                let name = tag.local_name();
                field = match name.as_ref() {
                    "list" => {
                        in_list = true;
                        corp.clear();
                        stock.clear();
                        None
                    }
                    "corp_code" if in_list => Some(true),
                    "stock_code" if in_list => Some(false),
                    _ => None,
                };
            }
            Event::Text(value) => match field {
                Some(true) if digits(value.trim(), 8) => corp.push_str(value.trim()),
                Some(false) if crate::market::models::Market::KR.validate_symbol(value.trim()) => {
                    stock.push_str(value.trim())
                }
                _ => {}
            },
            Event::End(tag) => {
                depth = depth.checked_sub(1).ok_or(Failure::Unavailable)?;
                closed = depth == 0;
                field = None;
                if tag.local_name().as_ref() == "list" {
                    in_list = false;
                    if stock.len() == 6 && corp.len() == 8 {
                        codes.insert(stock.clone(), corp.clone());
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if xml.buffer_position() > XML_LIMIT || buf.len() > 16_384 || codes.len() > 100_000 {
            return Err(Failure::Unavailable);
        }
        buf.clear();
    }
    if codes.is_empty() || !closed {
        return Err(Failure::Unavailable);
    }
    Ok(codes)
}

fn link(receipt: &str) -> Option<String> {
    if !digits(receipt, 14) {
        return None;
    }
    Some(format!(
        "https://dart.fss.or.kr/dsaf001/main.do?rcpNo={receipt}"
    ))
}

fn rows(payload: &Value) -> Result<&[Value], Failure> {
    match payload["status"].as_str() {
        Some("013") => Ok(&[]),
        Some("000") => payload["list"]
            .as_array()
            .map(Vec::as_slice)
            .ok_or(Failure::Unavailable),
        Some("020") => Err(Failure::RateLimited),
        Some("010" | "011" | "012") => Err(Failure::Configuration),
        _ => Err(Failure::Unavailable),
    }
}

pub(super) fn filings(payload: &Value, corp: &str, symbol: &str) -> Result<Vec<Filing>, Failure> {
    let entries = rows(payload)?;
    let mut items = Vec::new();
    for row in entries {
        if row["corp_code"] != corp
            || row["stock_code"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s != symbol)
        {
            continue;
        }
        let Some(url) = row["rcept_no"].as_str().and_then(link) else {
            continue;
        };
        let Some(date) = row["rcept_dt"]
            .as_str()
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y%m%d").ok())
        else {
            continue;
        };
        let Some(title) = row["report_nm"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let kind = if title.contains("분기보고서")
            || title.contains("반기보고서")
            || title.contains("사업보고서")
        {
            "정기"
        } else if title.contains("주요사항") || title.contains("공정공시") {
            "주요사항"
        } else if title.contains("주식등") || title.contains("소유상황") {
            "지분"
        } else {
            "기타"
        };
        items.push(Filing {
            filed: date,
            kind: kind.into(),
            title: title.chars().take(180).collect(),
            details: row["flr_nm"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(100)
                .collect(),
            amended: title.contains("정정"),
            url: Some(url),
        });
    }
    if items.is_empty() && !entries.is_empty() {
        return Err(Failure::Unavailable);
    }
    Ok(super::ordered(items))
}

fn amount(value: &Value) -> Option<f64> {
    let raw = value.as_str()?.trim().replace(',', "");
    let signed = raw
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .map(|s| format!("-{s}"))
        .unwrap_or(raw);
    signed.parse::<i64>().ok().map(|v| v as f64)
}

fn period(value: &Value) -> Option<NaiveDate> {
    value
        .as_str()?
        .split_whitespace()
        .rev()
        .find_map(|s| NaiveDate::parse_from_str(s.trim_end_matches('.'), "%Y.%m.%d").ok())
}

pub(super) fn accounts(
    payload: &Value,
    corp: &str,
    year: i32,
) -> Result<Option<Statement>, Failure> {
    let entries = rows(payload)?;
    let matching: Vec<_> = entries
        .iter()
        .filter(|row| {
            row["corp_code"] == corp
                && row["reprt_code"] == "11011"
                && row["bsns_year"]
                    .as_str()
                    .and_then(|s| s.parse::<i32>().ok())
                    == Some(year)
                && row["currency"].as_str().is_none_or(|s| s == "KRW")
        })
        .collect();
    if !entries.is_empty() && matching.is_empty() {
        return Err(Failure::Unavailable);
    }
    for scope in ["CFS", "OFS"] {
        let mut periods = Vec::new();
        for prefix in ["thstrm", "frmtrm", "bfefrmtrm"] {
            let mut annual = Annual::default();
            let date_key = format!("{prefix}_dt");
            let amount_key = format!("{prefix}_amount");
            for row in matching.iter().filter(|r| r["fs_div"] == scope) {
                let Some(value) = amount(&row[&amount_key]) else {
                    continue;
                };
                let Some(end) = period(&row[&date_key]) else {
                    continue;
                };
                if annual.period_end.is_some_and(|existing| existing != end) {
                    continue;
                }
                let name = row["account_nm"].as_str().unwrap_or("").replace(' ', "");
                let cell = match name.as_str() {
                    "매출액" | "수익(매출액)" | "영업수익" => &mut annual.revenue,
                    "영업이익" | "영업이익(손실)" => &mut annual.operating_income,
                    "당기순이익" | "당기순이익(손실)" | "당기순손익" => {
                        &mut annual.net_income
                    }
                    "자산총계" => &mut annual.assets,
                    "부채총계" => &mut annual.liabilities,
                    "자본총계" => &mut annual.equity,
                    _ => continue,
                };
                let Some(receipt) = row["rcept_no"].as_str() else {
                    continue;
                };
                let Some(url) = link(receipt) else { continue };
                if annual.url.as_ref().is_some_and(|existing| existing != &url) {
                    continue;
                }
                *cell = Some(value);
                annual.period_end = Some(end);
                annual.url = Some(url);
                annual.filed = NaiveDate::parse_from_str(&receipt[..8], "%Y%m%d")
                    .ok()
                    .filter(|date| {
                        *date >= end && *date <= Utc::now().date_naive().succ_opt().unwrap()
                    });
            }
            if annual.period_end.is_some() {
                periods.push(annual);
            }
        }
        if !periods.is_empty() {
            return Ok(Some(Statement {
                currency: "KRW",
                basis: if scope == "CFS" { "연결" } else { "별도" },
                periods,
            }));
        }
    }
    Ok(None)
}
