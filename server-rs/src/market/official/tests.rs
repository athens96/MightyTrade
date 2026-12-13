use super::*;
use async_trait::async_trait;
use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
#[ignore = "optional public Treasury feed check, requires network"]
async fn public_treasury_feed_accepts_the_configured_month_and_schema() {
    let today = Market::US.local_date(Utc::now());
    let remote = transport::Live::new(true).unwrap();
    let result = treasury::load(&remote, today).await.unwrap();
    assert!(result.date <= today && (today - result.date).num_days() < 10);
    assert_eq!(result.points.len(), 14);
    assert!(result.points[11].rate.is_some());
    assert!(result.spread_10y_2y_bp.is_some());
    assert!(result.previous_date.is_some_and(|d| d < result.date));
    println!("Treasury public feed verified for {}", result.date);
}

struct ExampleRemote {
    calls: AtomicUsize,
}

fn archive(name: &str, document: &str) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(name, zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(document.as_bytes()).unwrap();
    writer.finish().unwrap().into_inner()
}

fn dart_row(scope: &str, name: &str, amount: &str, year: i32) -> Value {
    json!({
        "corp_code":"00126380", "bsns_year":year.to_string(), "reprt_code":"11011", "fs_div":scope,
        "rcept_no":"20250312000010", "account_nm":name, "thstrm_amount":amount, "frmtrm_amount":"1,560",
        "thstrm_dt":format!("{year}.01.01 ~ {year}.12.31"), "frmtrm_dt":format!("{}.12.31 현재",year-1),
        "currency":"KRW"
    })
}

#[async_trait]
impl Transport for ExampleRemote {
    fn configured(&self, _: Market) -> bool {
        true
    }

    async fn fetch(&self, req: Request<'_>) -> Result<Vec<u8>, Failure> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let today = Utc::now();
        let value = match req {
            Request::DartIndex => {
                return Ok(archive(
                    "CORPCODE.xml",
                    r#"<?xml version="1.0" encoding="UTF-8"?>
                <result>
                  <list><corp_code>00126380</corp_code><corp_name>테스트</corp_name><stock_code>005930</stock_code></list>
                  <list><corp_code>00100000</corp_code><stock_code> </stock_code></list>
                </result>"#,
                ))
            }
            Request::DartFilings { corp, start, end } => {
                assert_eq!(corp, "00126380");
                assert!(start < end);
                json!({"status":"000","list":[
                    {"corp_code":corp, "stock_code":"005930","rcept_no":"20260101000001","rcept_dt":end,
                     "report_nm":"[기재정정]사업보고서","flr_nm":"공시회사"},
                    {"corp_code":corp, "stock_code":"005930","rcept_no":"20260101000001","rcept_dt":end,"report_nm":"중복"},
                    {"corp_code":corp, "stock_code":"005930","rcept_no":"javascript:url","rcept_dt":end,"report_nm":"잘못된 주소"},
                    {"corp_code":"99999999","rcept_no":"20260101000003","rcept_dt":end,"report_nm":"다른 회사"}
                ]})
            }
            Request::DartAccounts { corp, year } => {
                assert_eq!(corp, "00126380");
                if year == Market::KR.local_date(today).year() - 1 {
                    json!({"status":"013"})
                } else {
                    json!({"status":"000", "list":[
                        dart_row("OFS", "매출액", "100", year),
                        dart_row("OFS", "자산총계", "10,000", year),
                        dart_row("CFS", "매출액", "2,200", year),
                        dart_row("CFS", "당기순이익(손실)", "(203)", year)
                    ]})
                }
            }
            Request::Bls => json!({"status":"REQUEST_SUCCEEDED","Results":{"series":[
                {"seriesID":"LNS14000000","data":[{"year":"2025","period":"M12","value":"4.1"}]}
            ]}}),
            Request::SecIndex => json!({"0":{"cik_str":123,"ticker":"BRK-B"}}),
            Request::SecSubmissions(cik) => {
                assert_eq!(cik, 123);
                let day = Market::US.local_date(today);
                json!({"cik":"0000000123","filings":{"recent":{
                    "accessionNumber":["0000000123-26-000012","0000000123-26-000004","not-a-number"],
                    "filingDate":[day,day,day],"form":["8-K/A","4","bad"],
                    "primaryDocDescription":["current report"]
                }}})
            }
            Request::SecFacts(cik) => json!({"cik":cik,"facts":{"us-gaap":{}}}),
            Request::Treasury { month } => {
                let day = if month == "202512" {
                    "2025-12-31"
                } else {
                    "2026-01-02"
                };
                let rate = if month == "202512" { 3.9 } else { 4.0 };
                return Ok(format!("<feed><properties><NEW_DATE>{day}</NEW_DATE><BC_10YEAR>{rate}</BC_10YEAR></properties></feed>").into_bytes());
            }
        };
        Ok(serde_json::to_vec(&value).unwrap())
    }
}

fn provider() -> OfficialFeeds {
    OfficialFeeds::with_transport(Box::new(ExampleRemote {
        calls: AtomicUsize::new(0),
    }))
}

#[tokio::test]
async fn dart_excludes_mismatched_issuers_and_invalid_links_and_retains_amendments() {
    let provider = provider();
    let data = provider.company(Market::KR, "005930", false).await;
    assert_eq!(data["status"], "ready");
    assert_eq!(data["source"], "dart");
    assert_eq!(data["data"].as_array().unwrap().len(), 1);
    assert_eq!(data["data"][0]["amended"], true);
    assert_eq!(
        data["data"][0]["url"],
        "https://dart.fss.or.kr/dsaf001/main.do?rcpNo=20260101000001"
    );
    assert_eq!(
        provider.company(Market::KR, "999999", false).await["status"],
        "not_found"
    );
}

#[test]
fn malformed_or_incomplete_corporate_directories_do_not_create_mappings() {
    assert!(dart::index(archive("OTHER.xml", "<result/>")).is_err());
    assert!(dart::index(archive(
        "CORPCODE.xml",
        "<result><list><stock_code>005930</stock_code>"
    ))
    .is_err());
    assert!(dart::index(archive("CORPCODE.xml", "<!DOCTYPE result><result/>")).is_err());
    assert!(dart::index(vec![1, 2, 3]).is_err());
    assert!(matches!(
        dart::filings(&json!({"status":"020"}), "", ""),
        Err(Failure::RateLimited)
    ));
    assert!(matches!(
        dart::filings(&json!({"status":"010"}), "", ""),
        Err(Failure::Configuration)
    ));
    assert!(dart::filings(&json!({"status":"013"}), "", "")
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn dart_uses_the_available_report_and_never_combines_consolidated_and_separate_values() {
    let data = provider().company(Market::KR, "005930", true).await;
    assert_eq!(data["status"], "ready");
    let report = &data["data"];
    assert_eq!(report["basis"], "연결");
    assert_eq!(report["periods"][0]["revenue"], 2200.0);
    assert_eq!(report["periods"][0]["net_income"], -203.0);
    assert!(report["periods"][0]["assets"].is_null());
    assert_eq!(report["periods"][1]["revenue"], 1560.0);
}

#[tokio::test]
async fn sec_normalizes_us_share_classes_and_checks_cik_and_accession() {
    let provider = provider();
    let data = provider.company(Market::US, "BRK.B", false).await;
    assert_eq!(data["status"], "ready");
    assert_eq!(data["data"].as_array().unwrap().len(), 2);
    assert_eq!(
        data["data"][0]["url"],
        "https://www.sec.gov/Archives/edgar/data/123/0000000123-26-000012-index.html"
    );
    assert_eq!(data["data"][0]["amended"], true);
    assert_eq!(data["data"][1]["kind"], "내부자 지분");
    assert!(sec::filings(
        &json!({"cik":456,"filings":{"recent":{"accessionNumber":[]}}}),
        123
    )
    .is_err());
    let empty = provider.company(Market::US, "BRK.B", true).await;
    assert_eq!(empty["status"], "ready");
    assert!(empty["data"].is_null());
}

#[test]
fn sec_annual_results_exclude_quarters_other_units_and_later_incomplete_comparatives() {
    let fact = |value: f64, start: Option<&str>, end: &str, filed: &str, accession: &str| json!({"form":"10-K","fp":"FY","start":start,"end":end,"filed":filed,"val":value,"accn":accession});
    let id = "0000000123-25-123456";
    let full = |v| fact(v, Some("2024-01-01"), "2024-12-31", "2025-02-04", id);
    let data = json!({"cik":123,"facts":{"us-gaap":{
        "Revenues":{"units":{"USD":[
            fact(15.0,Some("2024-10-01"),"2024-12-31","2025-02-04",id), full(170.0),
            fact(999.0,Some("2024-01-01"),"2024-12-31","2026-01-23","0000000123-26-123456")
        ],"CAD":[full(888.0)]}},
        "NetIncomeLoss":{"units":{"USD":[full(-5.0)]}},
        "Assets":{"units":{"USD":[fact(521.0,None,"2024-12-31","2025-02-04",id)]}}
    }}});
    let report = sec::accounts(&data, 123).unwrap().unwrap();
    assert_eq!(report.periods.len(), 1);
    assert_eq!(report.periods[0].revenue, Some(170.0));
    assert_eq!(report.periods[0].net_income, Some(-5.0));
    assert_eq!(report.periods[0].assets, Some(521.0));
    assert!(report.periods[0].liabilities.is_none());
    assert!(sec::accounts(&data, 555).is_err());
}

#[tokio::test]
async fn treasury_handles_the_new_year_boundary_and_preserves_the_actual_prior_date() {
    let date = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
    let remote = ExampleRemote {
        calls: AtomicUsize::new(0),
    };
    let curve = treasury::load(&remote, date).await.unwrap();
    assert_eq!(curve.previous_date, NaiveDate::from_ymd_opt(2025, 12, 31));
    assert_eq!(curve.points[11].change_bp, Some(10.0));
    assert_eq!(remote.calls.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn unconfigured_live_providers_never_return_simulated_content() {
    let feeds = OfficialFeeds::new(true).unwrap();
    for (market, symbol) in [(Market::US, "NVDA"), (Market::KR, "005930")] {
        for financial in [false, true] {
            let result = feeds.company(market, symbol, financial).await;
            assert_eq!(result["status"], "not_configured");
            assert!(result["data"].is_null());
            assert!(result["received_at"].is_null());
        }
    }
}
