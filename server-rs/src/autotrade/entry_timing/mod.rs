//! Paired entry timing observation for enabled KR paper bots (MT-70).
//! Uses a separate store. No order submission, funding or broker account calls.
mod ledger;
mod replay;
pub use replay::{replay, Comparison, DataGap, Leg, ReplayConfig, TradingDay};
#[cfg(test)]
mod tests;

use super::intraday::Session;
use super::{bots, sha256_hex32};
use crate::errors::{ApiError, ApiResult};
use crate::market::{
    self,
    models::{Interval, Market},
};
use crate::quant::engine::{Costs, RiskRules};
use crate::state::AppState;
use futures_util::stream::{self, StreamExt};
use ledger::{Journal, Sample, Slot, FINISH_MINUTES};
use serde_json::{json, Value};
use tokio::time::{timeout, Duration};

const STORE: &str = "bot_entry_timing";

fn supported(bot: &Value) -> bool {
    bot["market"] == "KR"
        && bot["mode"] == "paper"
        && matches!(bots::bot_kind(bot), "single" | "multi_daytrade")
        && bot["strategy"]
            .as_str()
            .and_then(replay::first_decision)
            .is_some()
}

fn has_feed(state: &AppState) -> bool {
    market::is_live_provider(&market::provider_name(state, Market::KR))
}

fn eligible(state: &AppState, bot: &Value) -> bool {
    supported(bot) && bot["enabled"] == true && has_feed(state)
}

// Isolate parameter or universe changes. Baskets can change on different days
// under the same extractor rules. Fees are recorded separately for each day.
fn signature(bot: &Value) -> String {
    sha256_hex32(
        &json!([
            bots::bot_kind(bot),
            bot["strategy"],
            bot["symbol"],
            bot["params"],
            bot["risk"],
            bot["extractor"],
            bot["extract_mode"],
            bot["universe"],
            bot["custom_symbols"],
            bot["condition_seq"],
            bot["scan_limit"]
        ])
        .to_string(),
    )
}

fn journal(state: &AppState, id: &str) -> ApiResult<Journal> {
    match state.store.get(STORE, id) {
        None => Ok(Journal::default()),
        Some(v) => serde_json::from_value(v).map_err(|_| {
            ApiError::internal("entry_timing_data", "매수 시각 비교 기록을 읽지 못했습니다")
        }),
    }
}

fn lock_name(id: &str) -> String {
    format!("timing_{}", sha256_hex32(id))
}

pub(super) fn clear(state: &AppState, id: &str) {
    let _lock = state.store.lock(&lock_name(id));
    state.store.delete(STORE, id);
}

pub(super) fn report(state: &AppState, bot: &Value, now: i64) -> ApiResult<Value> {
    if !supported(bot) {
        return Err(ApiError::bad_request(
            "timing_not_supported",
            "국내 양전 돌파와 VWAP 눌림목 모의 봇에서 비교할 수 있습니다",
        ));
    }
    let mut data =
        journal(state, bot["id"].as_str().unwrap_or_default())?.report(&signature(bot), now);
    data["feed_configured"] = json!(has_feed(state));
    data["first_decision_minutes"] = json!(bot["strategy"]
        .as_str()
        .and_then(replay::first_decision)
        .map(|s| s / 60));
    Ok(data)
}

/// Freeze the first non-empty scan and the same cost snapshot used by this paper tick.
/// The marker avoids re-reading up to sixty sessions on every poll.
pub(super) fn capture(
    state: &AppState,
    bot: &mut Value,
    date: &str,
    session: Session,
    costs: Costs,
    symbols: &[&str],
) {
    if !eligible(state, bot)
        || bot["state"]["paper"]["entry_sample_date"] == date
        || !session.contains(session.now)
    {
        return;
    }
    let Some(id) = bot["id"].as_str().filter(|s| !s.is_empty()) else {
        return;
    };
    let Ok(risk) = RiskRules::from_value(bot.get("risk")) else {
        return;
    };
    let sample = Sample {
        date: date.into(),
        open: session.start,
        close: session.end,
        observed_at: session.now,
        signature: signature(bot),
        config: ReplayConfig {
            strategy: bot["strategy"].as_str().unwrap_or_default().into(),
            params: bot.get("params").cloned().unwrap_or_else(|| json!({})),
            costs,
            risk,
        },
        symbols: symbols
            .iter()
            .filter(|sym| Market::KR.validate_symbol(sym))
            .take(15)
            .map(|&s| (s.to_owned(), Slot::default()))
            .collect(),
    };
    let _lock = state.store.lock(&lock_name(id));
    let Ok(mut log) = journal(state, id) else {
        return;
    };
    if log.insert(sample) {
        state.store.put(STORE, id, json!(log));
    }
    if log
        .days
        .last()
        .is_some_and(|last| last.date == date && !last.symbols.is_empty())
    {
        bot["state"]["paper"]["entry_sample_date"] = json!(date);
    }
}

pub(super) struct Reading {
    id: String,
    uid: String,
    day: TradingDay,
    observed_at: i64,
    config: ReplayConfig,
    symbol: String,
    now: i64,
}

pub(super) fn next_read(
    state: &AppState,
    bot: &Value,
    day: TradingDay,
    now: i64,
) -> Option<Reading> {
    if now < day.close || now >= day.close + FINISH_MINUTES * 60 || !eligible(state, bot) {
        return None;
    }
    let id = bot["id"].as_str()?;
    let log = journal(state, id).ok()?;
    let sample = log.days.last()?;
    if sample.open != day.open || sample.close != day.close {
        return None;
    }
    Some(Reading {
        id: id.into(),
        uid: bot["user_id"].as_str()?.into(),
        day,
        config: sample.config.clone(),
        observed_at: sample.observed_at,
        symbol: sample.next_symbol()?.into(),
        now,
    })
}

impl Reading {
    fn record(&self, state: &AppState, result: Result<Comparison, DataGap>) {
        // Never hold a store lock across I/O, or resurrect a record removed by a reset.
        let _lock = state.store.lock(&lock_name(&self.id));
        let Ok(mut log) = journal(state, &self.id) else {
            return;
        };
        let Some(day) = log
            .days
            .last_mut()
            .filter(|d| d.open == self.day.open && d.observed_at == self.observed_at)
        else {
            return;
        };
        let Some(slot) = day.symbols.get_mut(&self.symbol) else {
            return;
        };
        if slot.pair.is_some() || slot.attempts >= ledger::RETRIES {
            return;
        }
        slot.attempts += 1;
        match result {
            Ok(pair) => {
                slot.pair = Some(pair);
                slot.gap = None;
            }
            Err(gap) => slot.gap = Some(gap),
        }
        state.store.put(STORE, &self.id, json!(log));
    }

    async fn read(self, state: &AppState) {
        let result = if self.day.previous_open <= 0 {
            Err(DataGap::Calendar)
        } else {
            let fetch = market::get_candles(
                state,
                &self.uid,
                Market::KR,
                &self.symbol,
                Interval::M5,
                200,
            );
            match timeout(Duration::from_secs(6), fetch).await {
                Ok(Ok((source, candles))) if source != "mock" => {
                    replay(&self.config, self.day, self.now, &candles)
                }
                _ => Err(DataGap::Unavailable),
            }
        };
        self.record(state, result);
    }
}

// Run after all trading decisions, at most one symbol per bot per closing tick.
// Bound both the number of simultaneous price requests and the total wall time.
pub(super) async fn finish_tick(state: &AppState, reads: Vec<Reading>) {
    if reads.is_empty() {
        return;
    }
    let work = stream::iter(reads).for_each_concurrent(2, |reading| reading.read(state));
    let _ = timeout(Duration::from_secs(8), work).await;
}
