use super::{fetch, Market};
use chrono::{DateTime, Utc};
use once_cell::sync::Lazy;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRESH: Duration = Duration::from_secs(180);
const RETRY: Duration = Duration::from_secs(15);
const KEEP: Duration = Duration::from_secs(3600);
const MAX_KEYS: usize = 512;

#[derive(Clone, Serialize)]
pub(in crate::market::research) struct Feed {
    pub source: &'static str,
    pub news: Vec<Value>,
    pub updated_at: DateTime<Utc>,
    pub stale: bool,
}

struct Entry {
    feed: Feed,
    received: Instant,
    retry: Instant,
}

impl Entry {
    fn renewed(
        previous: Option<Self>,
        source: &'static str,
        news: Vec<Value>,
        now: Instant,
    ) -> Self {
        if news.is_empty() {
            if let Some(mut old) = previous
                .filter(|e| !e.feed.news.is_empty() && now.duration_since(e.received) < KEEP)
            {
                old.feed.stale = true;
                old.retry = (now + RETRY).min(old.received + KEEP);
                return old;
            }
        }
        let retry = now + if news.is_empty() { RETRY } else { FRESH };
        Self {
            feed: Feed {
                source,
                news,
                updated_at: Utc::now(),
                stale: false,
            },
            received: now,
            retry,
        }
    }
}

type Key = (Market, Option<String>);
type Slot = Arc<tokio::sync::Mutex<Option<Entry>>>;
static CACHE: Lazy<parking_lot::Mutex<HashMap<Key, Slot>>> = Lazy::new(Default::default);

// Serialize only identical requests, including callers of the original research endpoint.
fn slot(key: Key) -> Slot {
    let mut cache = CACHE.lock();
    if let Some(existing) = cache.get(&key) {
        return Arc::clone(existing);
    }
    if cache.len() >= MAX_KEYS {
        let oldest = cache
            .iter()
            .filter(|(_, v)| Arc::strong_count(v) == 1)
            .filter_map(|(k, v)| Some((k.clone(), v.try_lock().ok()?.as_ref().map(|e| e.received))))
            .min_by_key(|(_, received)| *received);
        if let Some((evict, _)) = oldest {
            cache.remove(&evict);
        } else {
            return Slot::default();
        }
    }
    cache.entry(key).or_default().clone()
}

pub(in crate::market::research) async fn latest(market: Market, symbol: Option<&str>) -> Feed {
    read(
        slot((market, symbol.map(str::to_owned))),
        fetch(market, symbol),
    )
    .await
}

async fn read(shared: Slot, request: impl Future<Output = (&'static str, Vec<Value>)>) -> Feed {
    let mut cached = shared.lock().await;
    if let Some(hit) = cached.as_ref().filter(|e| Instant::now() < e.retry) {
        return hit.feed.clone();
    }
    let (source, items) = request.await;
    // Keep the previous entry until the request succeeds or all sources have been tried.
    let entry = Entry::renewed(cached.take(), source, items, Instant::now());
    cached.insert(entry).feed.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn simultaneous_reads_share_one_request_and_a_cancelled_refresh_keeps_the_old_feed() {
        let slot = Slot::default();
        let first = read(slot.clone(), async {
            tokio::task::yield_now().await;
            ("naver", vec![json!({"title":"공개"})])
        });
        let second = read(slot.clone(), async {
            panic!("duplicate request");
        });
        let (a, b) = tokio::join!(biased; first, second);
        assert_eq!(a.updated_at, b.updated_at);
        assert_eq!(a.news, b.news);
        slot.lock().await.as_mut().unwrap().retry = Instant::now();
        let pending = read(slot.clone(), std::future::pending());
        tokio::select! {
            biased;
            _ = pending => panic!("refresh should be pending"),
            _ = tokio::task::yield_now() => {}
        }
        let cached = read(slot, async { ("unavailable", vec![]) }).await;
        assert!(cached.stale);
        assert_eq!(cached.updated_at, a.updated_at);
        assert_eq!(cached.news, a.news);
    }

    #[test]
    fn outage_keeps_original_date_without_renewing_the_one_hour_limit() {
        let start = Instant::now();
        let first = Entry::renewed(None, "naver", vec![json!({"title":"공개"})], start);
        assert_eq!(first.retry, start + FRESH);
        let timestamp = first.feed.updated_at;
        let saved = Entry::renewed(Some(first), "unavailable", vec![], start + FRESH);
        assert_eq!(saved.feed.source, "naver");
        assert_eq!(saved.feed.updated_at, timestamp);
        assert_eq!(saved.feed.news.len(), 1);
        assert!(saved.feed.stale);
        assert_eq!(saved.retry, start + FRESH + RETRY);
        let last = Entry::renewed(
            Some(saved),
            "naver",
            vec![],
            start + KEEP - Duration::from_secs(1),
        );
        assert_eq!(last.retry, start + KEEP);
        let expired = Entry::renewed(Some(last), "unavailable", vec![], start + KEEP);
        assert!(expired.feed.news.is_empty());
        assert!(!expired.feed.stale);
        assert_eq!(expired.retry, start + KEEP + RETRY);
    }
}
