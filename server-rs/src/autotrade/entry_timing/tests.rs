use super::ledger::Summary;
use super::*;
use serde_json::json;

fn sample(a: f64, b: f64) -> Comparison {
    let leg = |net_pct: f64| Leg {
        net_pct,
        trades: 1,
        wins: u32::from(net_pct > 0.),
        ..Leg::default()
    };
    Comparison {
        baseline: leg(a),
        delayed: leg(b),
    }
}

#[test]
fn daily_and_symbol_weighting_uses_the_same_denominator_and_keeps_quiet_days() {
    let mut s = Summary::default();
    let empty = s.report();
    assert!(empty["delta_pp"].is_null());
    assert_eq!(empty["included_days"], 0);
    s.include(&[sample(-5., 2.), sample(1., 2.)]); // -2% vs +2%
    s.include(&[sample(5., -2.)]);
    s.include(&[Comparison::default()]); // 0 for both
    s.include(&[]); // no matching symbols
    let r = s.report();
    assert_eq!(r["included_days"], 3);
    assert_eq!(r["symbol_days"], 4);
    assert_eq!(r["no_trade_days"], 1);
    assert_eq!(r["early_days"], 0);
    assert_eq!(r["better_days"], 1);
    assert_eq!(r["worse_days"], 1);
    assert_eq!(r["equal_days"], 1);
    assert_eq!(r["baseline"]["trades"], 3);
    assert_eq!(r["baseline"]["wins"], 2);
    assert_eq!(r["baseline"]["mean_pct"], 1.);
    assert_eq!(r["delayed"]["mean_pct"], 0.);
    assert_eq!(r["delayed"]["worst_pct"], -2.);
    assert_eq!(r["delta_pp"], -1.);
    assert_eq!(r["baseline"]["worst_pct"], -2.);
}

use crate::quant::engine::{Costs, RiskRules};
use ledger::{Journal, Sample, Slot, LIMIT, RETRIES};

fn mock_sample(index: i64, symbols: &[&str]) -> Sample {
    let open = 1_796_860_800 + index * 86400;
    Sample {
        date: chrono::DateTime::from_timestamp(open, 0)
            .unwrap()
            .date_naive()
            .to_string(),
        open,
        close: open + 23400,
        observed_at: open + 60,
        signature: "a".into(),
        config: ReplayConfig {
            strategy: "red_to_green".into(),
            params: json!({}),
            costs: Costs::default(),
            risk: RiskRules::default(),
        },
        symbols: symbols
            .iter()
            .map(|s| (s.to_string(), Slot::default()))
            .collect(),
    }
}
#[test]
fn original_sample_is_frozen_and_only_complete_matched_days_are_included() {
    let mut log = Journal::default();
    assert!(log.insert(mock_sample(0, &[])));
    let end = log.days[0].close;
    assert_eq!(log.report("a", end)["days"][0]["status"], "no_candidates");
    assert!(log.insert(mock_sample(0, &["111111", "222222"])));
    assert!(!log.insert(mock_sample(0, &["333333"])));
    assert_eq!(log.report("a", end - 1)["days"][0]["status"], "collecting");
    log.days[0].symbols.get_mut("111111").unwrap().pair = Some(sample(-5., 3.));
    let r = log.report("a", end + 60);
    assert_eq!(r["days"][0]["status"], "processing");
    assert!(r["days"][0]["result"].is_null());
    assert_eq!(r["summary"]["included_days"], 0);
    let failed = log.days[0].symbols.get_mut("222222").unwrap();
    failed.attempts = RETRIES;
    failed.gap = Some(DataGap::Missing);
    assert_eq!(log.days[0].next_symbol(), None);
    let r = log.report("a", end + 180);
    assert_eq!(r["days"][0]["status"], "incomplete");
    assert_eq!(r["days"][0]["missing"][0]["reason"], "missing");
    assert_eq!(r["summary"]["included_days"], 0);
    assert!(log.insert(mock_sample(1, &["333333"])));
    log.days[1].symbols.get_mut("333333").unwrap().pair = Some(Comparison::default());
    let r = log.report("a", end + 86400 + 300);
    assert_eq!(r["days"][0]["status"], "complete");
    assert_eq!(r["summary"]["included_days"], 1);
    assert_eq!(r["summary"]["no_trade_days"], 1);
    let r = log.report("b", end + 86400 + 300);
    assert_eq!(r["summary"]["included_days"], 0);
    assert_eq!(r["other_settings_days"], 2);
}

#[test]
fn late_start_and_missing_closing_run_are_visible_and_bounded() {
    let mut log = Journal::default();
    for i in 0..LIMIT as i64 + 2 {
        let mut row = mock_sample(i, &["111111"]);
        if i == LIMIT as i64 + 1 {
            row.observed_at = row.open + 900;
        }
        log.insert(row);
    }
    assert_eq!(log.days.len(), LIMIT);
    assert_eq!(log.days.last().unwrap().next_symbol(), None);
    let r = log.report("a", log.days.last().unwrap().close + 3600);
    assert_eq!(r["days"][0]["status"], "late");
    assert_eq!(r["days"][1]["status"], "incomplete");
    assert_eq!(r["summary"]["included_days"], 0);
}

use crate::autotrade::intraday::Session;
use crate::config::Config;
use crate::state::AppState;
use serde_json::Value;

fn paper_state() -> (tempfile::TempDir, AppState, Value, TradingDay) {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Config::test_default(dir.path().to_path_buf());
    c.market_providers.insert("KR".into(), "broker".into());
    let state = AppState::new(c).unwrap();
    let start = 1_796_860_800;
    let day = TradingDay {
        previous_open: start - 86400,
        previous_close: start - 86400 + 23400,
        open: start,
        close: start + 23400,
    };
    let bot = json!({"id":"timing01","user_id":"test1","enabled":true,"mode":"paper","market":"KR",
        "kind":"multi_daytrade","strategy":"red_to_green","params":{},"state":{"paper":{"cash":1000,"positions":{},"trades":[]}}});
    (dir, state, bot, day)
}

#[test]
fn only_eligible_paper_runs_can_register_a_session() {
    let (_tmp, state, bot, d) = paper_state();
    let s = Session {
        start: d.open,
        end: d.close,
        now: d.open + 60,
    };
    for (field, val) in [
        ("mode", json!("live")),
        ("mode", json!("semi")),
        ("kind", json!("scalp")),
        ("enabled", json!(false)),
        ("market", json!("US")),
        ("strategy", json!("orb_breakout")),
    ] {
        let mut other = bot.clone();
        other[field] = val;
        capture(
            &state,
            &mut other,
            "2026-12-10",
            s,
            Costs::default(),
            &["005930"],
        );
        assert_eq!(other["state"], bot["state"]);
        assert!(state.store.get(STORE, "timing01").is_none());
    }
}
#[test]
fn one_result_per_frozen_symbol_survives_reads_but_cannot_reappear_after_reset() {
    let (_tmp, state, mut bot, d) = paper_state();
    let s = Session {
        start: d.open,
        end: d.close,
        now: d.open + 60,
    };
    capture(
        &state,
        &mut bot,
        "2026-12-10",
        s,
        Costs::default(),
        &["005930", "000660", "005930"],
    );
    capture(
        &state,
        &mut bot,
        "2026-12-10",
        s,
        Costs::default(),
        &["123456"],
    );
    assert!(next_read(&state, &bot, d, d.close - 1).is_none());
    let t = d.close + 120;
    let first = next_read(&state, &bot, d, t).unwrap();
    assert_eq!(first.symbol, "000660");
    first.record(&state, Ok(sample(1., 2.)));
    first.record(&state, Ok(sample(9., 10.)));
    let next = next_read(&state, &bot, d, t).unwrap();
    assert_eq!(next.symbol, "005930");
    next.record(&state, Ok(sample(-2., 0.)));
    assert!(next_read(&state, &bot, d, t).is_none());
    let r = report(&state, &bot, t).unwrap();
    assert_eq!(r["summary"]["baseline"]["mean_pct"], -0.5);
    assert_eq!(r["summary"]["delta_pp"], 1.5);
    assert_eq!(bot["state"]["paper"]["cash"], 1000);
    assert_eq!(bot["state"]["paper"]["trades"], json!([]));
    assert_eq!(r["days"][0]["symbols"], json!(["000660", "005930"]));
    bot["params"] = json!({"target_pct":3.});
    assert_eq!(report(&state, &bot, t).unwrap()["other_settings_days"], 1);
    clear(&state, "timing01");
    next.record(&state, Ok(sample(1., 2.)));
    assert!(state.store.get(STORE, "timing01").is_none());
}

struct ClosingFeed {
    day: TradingDay,
    lookups: std::sync::atomic::AtomicUsize,
}
#[async_trait::async_trait]
impl crate::integrations::toss::TossHttpOverride for ClosingFeed {
    async fn request(
        &self,
        method: &str,
        path: &str,
        params: Option<&std::collections::HashMap<String, String>>,
        _payload: Option<&Value>,
        _account: Option<i64>,
    ) -> crate::errors::ApiResult<Option<Value>> {
        let date = |t| chrono::DateTime::from_timestamp(t, 0).unwrap();
        let session = |open, close| {
            json!({"date":date(open).date_naive().to_string(),"integrated":{
                "regularMarket":{"startTime":date(open).to_rfc3339(),"endTime":date(close).to_rfc3339()}
            }})
        };
        let d = self.day;
        match (method, path) {
            ("GET", "/api/v1/market-calendar/KR") => Ok(Some(json!({
                "previousBusinessDay":session(d.previous_open,d.previous_close),
                "today":session(d.open,d.close),
            }))),
            ("GET", "/api/v1/candles") => {
                self.lookups
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let p = params.unwrap();
                assert_eq!(p["interval"], "1m");
                let rows:Vec<_>=[d.previous_open,d.open].into_iter().flat_map(|start| {
                    (0..380).chain([390]).map(move |minute| {
                        let now=start+minute*60;
                        let (o,c,v)=match (start==d.open,minute) {
                            (true,0..10)=>(99.5,99.,1000.),
                            (true,10..15)=>(99.,101.,5000.),
                            (true,15..20)=>(101.,101.,1000.),
                            _=>(100.,100.,1000.),
                        };
                        json!({"timestamp":date(now).to_rfc3339(),"openPrice":o,"highPrice":f64::max(o,c),
                            "lowPrice":f64::min(o,c),"closePrice":c,"volume":v})
                    })
                }).collect();
                Ok(Some(json!({"symbol":p["symbol"],"candles":rows})))
            }
            _ => panic!("Unexpected call during paper comparison: {method} {path}"),
        }
    }
}

#[tokio::test]
async fn scheduler_closes_a_paper_sample_once_with_only_calendar_and_candle_requests() {
    use crate::autotrade::{bots, scheduler};
    use crate::users::{credentials, repository};
    use std::sync::{atomic::Ordering, Arc};
    let (_tmp, mut state, mut bot, d) = paper_state();
    let feed = Arc::new(ClosingFeed {
        day: d,
        lookups: 0.into(),
    });
    state.toss_override = Some(feed.clone());
    state
        .store
        .put(repository::USERS, "test1", json!({"status":"approved"}));
    credentials::save_toss(&state, "test1", "sample-client", "test-value", Some(1));
    let session = Session {
        start: d.open,
        end: d.close,
        now: d.open + 60,
    };
    capture(
        &state,
        &mut bot,
        "2026-12-10",
        session,
        Costs::default(),
        &["005930", "000660"],
    );
    bots::save(&state, &mut bot);
    let tick = |secs| scheduler::tick(&state, chrono::DateTime::from_timestamp(d.close + secs, 0));
    tick(100).await;
    assert_eq!(feed.lookups.load(Ordering::Relaxed), 0);
    tick(120).await;
    let row = report(&state, &bot, d.close + 120).unwrap();
    assert_eq!(row["days"][0]["matched"], 1, "{row}");
    tick(150).await;
    tick(180).await;
    let r = report(&state, &bot, d.close + 180).unwrap();
    assert_eq!(r["summary"]["included_days"], 1, "{r}");
    assert_eq!(r["summary"]["baseline"]["before_30"], 2);
    assert_eq!(r["summary"]["early_days"], 1);
    assert_eq!(r["summary"]["delayed"]["trades"], 0);
    assert_eq!(feed.lookups.load(Ordering::Relaxed), 2);
    let after = bots::get(&state, "test1", "timing01").unwrap();
    assert_eq!(after["state"], bot["state"]);
    bots::delete(&state, "timing01");
    assert!(state.store.get(STORE, "timing01").is_none());
}
