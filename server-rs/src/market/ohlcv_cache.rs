//! Persistent SQLite(WAL) OHLCV time-series cache with incremental delta sync (MT-37).

use chrono::Utc;
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::market::models::Candle;
use crate::quant::engine::Bars;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ohlcv_cache (
    market   TEXT NOT NULL,
    symbol   TEXT NOT NULL,
    interval TEXT NOT NULL,
    ts       INTEGER NOT NULL,
    open     REAL NOT NULL,
    high     REAL NOT NULL,
    low      REAL NOT NULL,
    close    REAL NOT NULL,
    volume   REAL NOT NULL,
    PRIMARY KEY (market, symbol, interval, ts)
);
CREATE INDEX IF NOT EXISTS idx_ohlcv_lookup
    ON ohlcv_cache(market, symbol, interval, ts);
CREATE TABLE IF NOT EXISTS ohlcv_meta (
    market       TEXT NOT NULL,
    symbol       TEXT NOT NULL,
    interval     TEXT NOT NULL,
    last_sync_ts INTEGER NOT NULL,
    bar_count    INTEGER NOT NULL,
    PRIMARY KEY (market, symbol, interval)
);
CREATE TABLE IF NOT EXISTS earnings_events (
    market        TEXT NOT NULL,
    symbol        TEXT NOT NULL,
    earnings_date TEXT NOT NULL,
    source        TEXT NOT NULL,
    updated_ts    INTEGER NOT NULL,
    PRIMARY KEY (market, symbol)
);
";

pub struct OhlcvCache {
    conn: Mutex<Connection>,
    full_history_synced: Mutex<HashSet<(String, String, String)>>,
}

impl OhlcvCache {
    pub fn open(data_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(data_dir).map_err(|e| format!("create_dir_all ohlcv failed: {e}"))?;
        let db_path = data_dir.join("ohlcv_cache.db");
        let conn =
            Connection::open(&db_path).map_err(|e| format!("ohlcv sqlite open failed: {e}"))?;
        conn.busy_timeout(Duration::from_secs(10))
            .map_err(|e| format!("ohlcv busy_timeout failed: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA temp_store=MEMORY;
             PRAGMA busy_timeout=10000;",
        )
        .map_err(|e| format!("ohlcv pragma failed: {e}"))?;
        conn.execute_batch(SCHEMA)
            .map_err(|e| format!("ohlcv schema failed: {e}"))?;
        Ok(Self {
            conn: Mutex::new(conn),
            full_history_synced: Mutex::new(HashSet::new()),
        })
    }

    pub(crate) fn mark_full_history(&self, market: &str, symbol: &str, interval: &str) {
        self.full_history_synced.lock().insert((
            market.to_uppercase(),
            symbol.to_uppercase(),
            interval.to_string(),
        ));
    }

    pub(crate) fn has_full_history(&self, market: &str, symbol: &str, interval: &str) -> bool {
        self.full_history_synced.lock().contains(&(
            market.to_uppercase(),
            symbol.to_uppercase(),
            interval.to_string(),
        ))
    }

    pub fn upsert_candles(
        &self,
        market: &str,
        symbol: &str,
        interval: &str,
        candles: &[Candle],
    ) -> usize {
        if candles.is_empty() {
            return 0;
        }
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let mut conn = self.conn.lock();
        let Ok(tx) = conn.transaction() else {
            return 0;
        };
        let mut inserted = 0usize;
        {
            let Ok(mut stmt) = tx.prepare_cached(
                "INSERT OR REPLACE INTO ohlcv_cache
                 (market, symbol, interval, ts, open, high, low, close, volume)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            ) else {
                return 0;
            };
            for c in candles {
                if !c.open.is_finite()
                    || !c.high.is_finite()
                    || !c.low.is_finite()
                    || !c.close.is_finite()
                    || c.open <= 0.0
                    || c.high <= 0.0
                    || c.low <= 0.0
                    || c.close <= 0.0
                {
                    continue;
                }
                let vol = if c.volume.is_finite() && c.volume >= 0.0 {
                    c.volume
                } else {
                    0.0
                };
                if stmt
                    .execute(params![
                        &mkt, &sym, interval, c.time, c.open, c.high, c.low, c.close, vol
                    ])
                    .is_ok()
                {
                    inserted += 1;
                }
            }
        }
        if inserted == 0 {
            return 0;
        }
        let count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM ohlcv_cache WHERE market = ?1 AND symbol = ?2 AND interval = ?3",
                params![&mkt, &sym, interval],
                |r| r.get(0),
            )
            .unwrap_or(inserted as i64);
        let now = Utc::now().timestamp();
        let _ = tx.execute(
            "INSERT OR REPLACE INTO ohlcv_meta (market, symbol, interval, last_sync_ts, bar_count)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![&mkt, &sym, interval, now, count],
        );
        let _ = tx.commit();
        inserted
    }

    pub fn upsert_bars(&self, market: &str, symbol: &str, interval: &str, bars: &Bars) -> usize {
        let candles = bars.to_candles();
        self.upsert_candles(market, symbol, interval, &candles)
    }

    pub fn load_candles(
        &self,
        market: &str,
        symbol: &str,
        interval: &str,
        start_ts: Option<i64>,
    ) -> Vec<Candle> {
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let conn = self.conn.lock();
        let since = start_ts.unwrap_or(i64::MIN);
        let Ok(mut stmt) = conn.prepare_cached(
            "SELECT ts, open, high, low, close, volume
             FROM ohlcv_cache
             WHERE market = ?1 AND symbol = ?2 AND interval = ?3 AND ts >= ?4
             ORDER BY ts ASC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![&mkt, &sym, interval, since], |r| {
            Ok(Candle {
                time: r.get(0)?,
                open: r.get(1)?,
                high: r.get(2)?,
                low: r.get(3)?,
                close: r.get(4)?,
                volume: r.get(5)?,
            })
        }) else {
            return Vec::new();
        };
        rows.filter_map(|r| r.ok()).collect()
    }

    pub fn load_bars(
        &self,
        market: &str,
        symbol: &str,
        interval: &str,
        start_ts: Option<i64>,
    ) -> Option<Bars> {
        let cs = self.load_candles(market, symbol, interval, start_ts);
        if cs.is_empty() {
            None
        } else {
            Some(Bars::from_candles(&cs))
        }
    }

    pub fn latest_ts(&self, market: &str, symbol: &str, interval: &str) -> Option<i64> {
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT MAX(ts) FROM ohlcv_cache WHERE market = ?1 AND symbol = ?2 AND interval = ?3",
            params![&mkt, &sym, interval],
            |r| r.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten()
    }

    pub fn earliest_ts(&self, market: &str, symbol: &str, interval: &str) -> Option<i64> {
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT MIN(ts) FROM ohlcv_cache WHERE market = ?1 AND symbol = ?2 AND interval = ?3",
            params![&mkt, &sym, interval],
            |r| r.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten()
    }

    pub fn last_sync_ts(&self, market: &str, symbol: &str, interval: &str) -> Option<i64> {
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT last_sync_ts FROM ohlcv_meta WHERE market = ?1 AND symbol = ?2 AND interval = ?3",
            params![&mkt, &sym, interval],
            |r| r.get::<_, i64>(0),
        )
        .ok()
    }

    pub fn is_fresh(&self, market: &str, symbol: &str, interval: &str, ttl_secs: i64) -> bool {
        let Some(synced) = self.last_sync_ts(market, symbol, interval) else {
            return false;
        };
        Utc::now().timestamp() - synced <= ttl_secs
    }

    pub fn set_earnings_date(&self, market: &str, symbol: &str, earnings_date: &str, source: &str) {
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let now = Utc::now().timestamp();
        let conn = self.conn.lock();
        let _ = conn.execute(
            "INSERT INTO earnings_events (market, symbol, earnings_date, source, updated_ts)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(market, symbol) DO UPDATE SET
                 earnings_date = excluded.earnings_date, source = excluded.source,
                 updated_ts = excluded.updated_ts
             WHERE earnings_events.source <> 'manual' OR excluded.source = 'manual'",
            params![&mkt, &sym, earnings_date, source, now],
        );
    }

    pub fn get_earnings_date(&self, market: &str, symbol: &str) -> Option<(String, String, i64)> {
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT earnings_date, source, updated_ts FROM earnings_events WHERE market = ?1 AND symbol = ?2",
            params![&mkt, &sym],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok()
    }

    pub fn symbol_summary(&self, market: &str, symbol: &str) -> Value {
        let mkt = market.to_uppercase();
        let sym = symbol.to_uppercase();
        let conn = self.conn.lock();
        let bar_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM ohlcv_cache WHERE market = ?1 AND symbol = ?2 AND interval = '1d'",
                params![&mkt, &sym],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let latest: Option<i64> = conn
            .query_row(
                "SELECT MAX(ts) FROM ohlcv_cache WHERE market = ?1 AND symbol = ?2 AND interval = '1d'",
                params![&mkt, &sym],
                |r| r.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten();
        let latest_date = latest
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|d| d.date_naive().to_string());
        json!({
            "cached_bars_1d": bar_count,
            "latest_date": latest_date,
        })
    }

    pub fn stats(&self) -> Value {
        let conn = self.conn.lock();
        let total_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM ohlcv_cache", [], |r| r.get(0))
            .unwrap_or(0);
        let total_series: i64 = conn
            .query_row("SELECT COUNT(*) FROM ohlcv_meta", [], |r| r.get(0))
            .unwrap_or(0);
        let mut by_interval = serde_json::Map::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT interval, COUNT(*), COALESCE(SUM(bar_count), 0) FROM ohlcv_meta GROUP BY interval",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            }) {
                for row in rows.flatten() {
                    by_interval.insert(
                        row.0,
                        json!({ "symbols": row.1, "bars": row.2 }),
                    );
                }
            }
        }
        json!({
            "total_bars": total_rows,
            "total_series": total_series,
            "by_interval": Value::Object(by_interval),
        })
    }
}

/// Incremental fetch window helper: given the latest cached timestamp and desired lookback start,
/// returns how many days to fetch from the upstream API (small delta when cache already exists).
/// Returns `None` (full fetch required) when `desired_start_ts <= 0` (unbounded `"max"` request)
/// or when cached history does not reach back to `desired_start_ts`.
pub fn incremental_fetch_days(
    earliest_cached: Option<i64>,
    latest_cached: Option<i64>,
    desired_start_ts: i64,
    now_ts: i64,
) -> Option<i64> {
    if desired_start_ts <= 0 {
        return None;
    }
    match (earliest_cached, latest_cached) {
        (Some(early), Some(late)) => {
            // If cached history does not cover desired_start_ts (with 14-day weekend/holiday slack), need full fetch
            if early > desired_start_ts + 14 * 86400 {
                return None;
            }
            let gap_days = ((now_ts - late).max(0) / 86400) + 5;
            Some(gap_days.clamp(7, 3650))
        }
        _ => None,
    }
}
