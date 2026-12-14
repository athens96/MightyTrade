//! Replay local, completed sessions without a running server or an account.
//! One input record per line. All times are Unix seconds at the start of a bar.
use chrono::Utc;
use mighty_trade_server::autotrade::entry_timing::{replay, ReplayConfig, TradingDay};
use mighty_trade_server::market::models::{Candle, Market};
use serde::Deserialize;
use serde_json::json;
use std::io::{self, BufRead, Write};

#[derive(Deserialize)]
struct Request {
    symbol: String,
    day: TradingDay,
    config: ReplayConfig,
    candles: Vec<Candle>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now = Utc::now().timestamp();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let case: Request = serde_json::from_str(&line?)?;
        if !Market::KR.validate_symbol(&case.symbol) {
            return Err("국내 종목 코드를 확인해 주세요".into());
        }
        let result = replay(&case.config, case.day, now, &case.candles);
        let record = json!({
            "symbol": case.symbol, "strategy": case.config.strategy, "open": case.day.open,
            "result": result.as_ref().ok(), "error": result.as_ref().err()
        });
        writeln!(out, "{record}")?;
    }
    out.flush()?;
    Ok(())
}
