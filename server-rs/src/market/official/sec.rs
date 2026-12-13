use super::{Annual, Failure, Filing, Statement};
use chrono::NaiveDate;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub(super) fn index(data: &Value) -> Result<HashMap<String, String>, Failure> {
    let rows = data.as_object().ok_or(Failure::Unavailable)?;
    let mut codes = HashMap::new();
    for row in rows.values() {
        let Some(cik) = row["cik_str"]
            .as_u64()
            .filter(|&v| v > 0 && v < 10_000_000_000)
        else {
            continue;
        };
        let Some(ticker) = row["ticker"].as_str() else {
            continue;
        };
        if crate::market::models::Market::US.validate_symbol(ticker) {
            codes.insert(ticker.replace('.', "-"), cik.to_string());
        }
    }
    if codes.is_empty() {
        return Err(Failure::Unavailable);
    }
    Ok(codes)
}

fn link(cik: u64, accession: &str) -> Option<String> {
    if accession.len() != 20
        || !accession.bytes().enumerate().all(|(i, b)| {
            if i == 10 || i == 13 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return None;
    }
    Some(format!(
        "https://www.sec.gov/Archives/edgar/data/{cik}/{accession}-index.html"
    ))
}

fn verify_cik(data: &Value, expected: u64) -> Result<(), Failure> {
    let value = &data["cik"];
    let cik = value
        .as_u64()
        .or_else(|| value.as_str()?.parse::<u64>().ok());
    if cik == Some(expected) {
        Ok(())
    } else {
        Err(Failure::Unavailable)
    }
}

fn date(value: &Value) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value.as_str()?, "%Y-%m-%d").ok()
}

pub(super) fn filings(data: &Value, cik: u64) -> Result<Vec<Filing>, Failure> {
    verify_cik(data, cik)?;
    let recent = &data["filings"]["recent"];
    let accessions = recent["accessionNumber"]
        .as_array()
        .ok_or(Failure::Unavailable)?;
    let mut items = Vec::new();
    for (i, accession) in accessions.iter().enumerate().take(200) {
        let Some(url) = accession.as_str().and_then(|id| link(cik, id)) else {
            continue;
        };
        let Some(filed) = date(&recent["filingDate"][i]) else {
            continue;
        };
        let Some(form) = recent["form"][i].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let kind = match form.trim_end_matches("/A") {
            "10-K" | "20-F" | "40-F" => "연간 보고서",
            "10-Q" => "분기 보고서",
            "8-K" | "6-K" => "주요 사항",
            "3" | "4" | "5" => "내부자 지분",
            "SC 13D" | "SC 13G" | "SCHEDULE 13D" | "SCHEDULE 13G" => "대량 보유",
            "DEF 14A" | "PRE 14A" => "주주총회",
            "S-1" | "S-3" | "424B5" => "증권 발행",
            _ => "기타 공시",
        };
        let details = recent["primaryDocDescription"][i].as_str().unwrap_or("");
        items.push(Filing {
            filed,
            kind: kind.into(),
            title: form.chars().take(40).collect(),
            details: if details == form {
                String::new()
            } else {
                details.chars().take(140).collect()
            },
            amended: form.ends_with("/A"),
            url: Some(url),
        });
    }
    if !accessions.is_empty() && items.is_empty() {
        return Err(Failure::Unavailable);
    }
    Ok(super::ordered(items))
}

const CONCEPTS: &[(&str, &[&str], bool)] = &[
    (
        "revenue",
        &[
            "RevenueFromContractWithCustomerExcludingAssessedTax",
            "Revenues",
            "SalesRevenueNet",
        ],
        true,
    ),
    ("operating_income", &["OperatingIncomeLoss"], true),
    ("net_income", &["NetIncomeLoss", "ProfitLoss"], true),
    ("assets", &["Assets"], false),
    ("liabilities", &["Liabilities"], false),
    (
        "equity",
        &[
            "StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest",
            "StockholdersEquity",
        ],
        false,
    ),
    (
        "operating_cash_flow",
        &["NetCashProvidedByUsedInOperatingActivities"],
        true,
    ),
];

/// Group by the actual end date and accession. A 10-K also contains quarterly and
/// comparative facts. Do not merge their values into a synthetic "fiscal year".
pub(super) fn accounts(data: &Value, cik: u64) -> Result<Option<Statement>, Failure> {
    verify_cik(data, cik)?;
    let Some(gaap) = data.pointer("/facts/us-gaap") else {
        return Ok(None);
    };
    let mut reports: BTreeMap<(NaiveDate, String), Annual> = BTreeMap::new();
    for &(field, tags, is_flow) in CONCEPTS {
        for tag in tags {
            let Some(records) = gaap[*tag]["units"]["USD"].as_array() else {
                continue;
            };
            for row in records {
                if !matches!(
                    row["form"].as_str(),
                    Some("10-K" | "10-K/A" | "20-F" | "20-F/A" | "40-F" | "40-F/A")
                ) || row["fp"] != "FY"
                {
                    continue;
                }
                let (Some(end), Some(filed), Some(value)) =
                    (date(&row["end"]), date(&row["filed"]), row["val"].as_f64())
                else {
                    continue;
                };
                if end > filed || !value.is_finite() {
                    continue;
                }
                if is_flow {
                    let Some(start) = date(&row["start"]) else {
                        continue;
                    };
                    if !(330..=380).contains(&(end - start).num_days()) {
                        continue;
                    }
                } else if !row["start"].is_null() {
                    continue;
                }
                let Some(url) = row["accn"].as_str().and_then(|id| link(cik, id)) else {
                    continue;
                };
                let annual = reports.entry((end, url.clone())).or_insert_with(|| Annual {
                    period_end: Some(end),
                    filed: Some(filed),
                    url: Some(url),
                    ..Annual::default()
                });
                let cell = match field {
                    "revenue" => &mut annual.revenue,
                    "operating_income" => &mut annual.operating_income,
                    "net_income" => &mut annual.net_income,
                    "assets" => &mut annual.assets,
                    "liabilities" => &mut annual.liabilities,
                    "equity" => &mut annual.equity,
                    _ => &mut annual.operating_cash_flow,
                };
                cell.get_or_insert(value);
            }
        }
    }
    let mut dates: BTreeMap<NaiveDate, Annual> = BTreeMap::new();
    for ((end, _), report) in reports {
        let keep = dates
            .get(&end)
            .is_none_or(|prev| (report.coverage(), report.filed) > (prev.coverage(), prev.filed));
        if keep {
            dates.insert(end, report);
        }
    }
    let periods: Vec<_> = dates.into_values().rev().take(3).collect();
    Ok((!periods.is_empty()).then_some(Statement {
        currency: "USD",
        basis: "미국 회계기준",
        periods,
    }))
}
