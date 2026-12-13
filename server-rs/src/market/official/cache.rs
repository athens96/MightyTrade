//! Bounded, per-key request coalescing for public sources only.
use super::Failure;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Clone)]
pub(super) struct Hit<T> {
    pub value: Arc<T>,
    pub received: DateTime<Utc>,
    pub stale: bool,
}

struct Entry<T> {
    good: Option<(Arc<T>, DateTime<Utc>, Instant)>,
    last_error: Option<(Failure, Instant)>,
}

impl<T> Entry<T> {
    fn read(
        &self,
        now: Instant,
        ttl: Duration,
        max_age: Duration,
    ) -> Option<Result<Hit<T>, Failure>> {
        let failure = self.last_error.filter(|(_, until)| *until > now);
        if let Some((value, received, timestamp)) = &self.good {
            let age = now.saturating_duration_since(*timestamp);
            if age < ttl || (failure.is_some() && age < max_age) {
                return Some(Ok(Hit {
                    value: Arc::clone(value),
                    received: *received,
                    stale: age >= ttl,
                }));
            }
        }
        failure.map(|(reason, _)| Err(reason))
    }
}

type Slot<T> = (Arc<AsyncMutex<Entry<T>>>, Instant);

pub(super) struct Cache<T> {
    entries: Mutex<HashMap<String, Slot<T>>>,
    capacity: usize,
    ttl: Duration,
    max_age: Duration,
}

impl<T> Cache<T> {
    pub fn new(capacity: usize, ttl: u64, max_age: u64) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            capacity,
            ttl: Duration::from_secs(ttl),
            max_age: Duration::from_secs(max_age),
        }
    }

    fn slot(&self, key: &str) -> Result<Arc<AsyncMutex<Entry<T>>>, Failure> {
        let mut entries = self.entries.lock();
        if let Some((slot, touched)) = entries.get_mut(key) {
            *touched = Instant::now();
            return Ok(Arc::clone(slot));
        }
        if entries.len() >= self.capacity {
            let unused = entries
                .iter()
                .filter(|(_, (slot, _))| Arc::strong_count(slot) == 1)
                .min_by_key(|(_, (_, at))| *at)
                .map(|(key, _)| key.clone())
                .ok_or(Failure::Busy)?;
            entries.remove(&unused);
        }
        let slot = Arc::new(AsyncMutex::new(Entry {
            good: None,
            last_error: None,
        }));
        entries.insert(key.to_owned(), (Arc::clone(&slot), Instant::now()));
        Ok(slot)
    }

    pub async fn get<F, Fut>(&self, key: &str, load: F) -> Result<Hit<T>, Failure>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, Failure>>,
    {
        let slot = self.slot(key)?;
        let mut entry = slot.lock().await;
        if let Some(cached) = entry.read(Instant::now(), self.ttl, self.max_age) {
            return cached;
        }
        let loaded = tokio::time::timeout(Duration::from_secs(25), load())
            .await
            .unwrap_or(Err(Failure::Unavailable));
        let now = Instant::now();
        match loaded {
            Ok(value) => {
                let value = Arc::new(value);
                let received = Utc::now();
                entry.good = Some((Arc::clone(&value), received, now));
                entry.last_error = None;
                Ok(Hit {
                    value,
                    received,
                    stale: false,
                })
            }
            Err(reason) => {
                let cooldown = match reason {
                    Failure::NotFound => 600,
                    Failure::Busy => 5,
                    _ => 90,
                };
                // Removed issuers and invalid credentials must not reuse a different identity's data.
                if matches!(reason, Failure::NotFound | Failure::Configuration) {
                    entry.good = None;
                }
                entry.last_error = Some((reason, now + Duration::from_secs(cooldown)));
                entry
                    .read(now, self.ttl, self.max_age)
                    .unwrap_or(Err(reason))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn concurrent_readers_share_one_request_and_idle_slots_are_evicted() {
        let cache = Cache::new(1, 60, 600);
        let count = AtomicUsize::new(0);
        let load = || async {
            count.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
            Ok(42)
        };
        let (a, b) = tokio::join!(cache.get("A", load), cache.get("A", load));
        assert_eq!(*a.unwrap().value, 42);
        assert_eq!(*b.unwrap().value, 42);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        cache.get("B", load).await.unwrap();
        assert_eq!(cache.entries.lock().len(), 1);
        assert!(!cache.entries.lock().contains_key("A"));
    }

    #[tokio::test]
    async fn failure_retains_the_original_timestamp_and_stops_after_maximum_age() {
        let cache = Cache::new(4, 0, 100);
        let original = cache.get("A", || async { Ok(1) }).await.unwrap();
        let stale = cache
            .get("A", || async { Err(Failure::RateLimited) })
            .await
            .unwrap();
        assert_eq!(stale.received, original.received);
        assert!(stale.stale);
        let slot = cache.slot("A").unwrap();
        slot.lock().await.good.as_mut().unwrap().2 -= Duration::from_secs(101);
        assert!(matches!(
            cache.get("A", || async { Ok(2) }).await,
            Err(Failure::RateLimited)
        ));
    }
}
