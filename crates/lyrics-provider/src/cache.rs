use std::collections::HashMap;
use std::time::{Duration, Instant};

use tokio::sync::RwLock;

#[derive(Clone)]
struct CacheEntry<T> {
    value: T,
    stored_at: Instant,
    expires_at: Instant,
}

pub(crate) struct TimedCache<T> {
    entries: RwLock<HashMap<String, CacheEntry<T>>>,
    capacity: usize,
    hit_ttl: Duration,
    miss_ttl: Duration,
}

impl<T: Clone> TimedCache<T> {
    pub(crate) fn new(capacity: usize, hit_ttl: Duration, miss_ttl: Duration) -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
            capacity: capacity.max(1),
            hit_ttl,
            miss_ttl,
        }
    }

    pub(crate) async fn get(&self, key: &str) -> Option<T> {
        let now = Instant::now();
        let entries = self.entries.read().await;
        entries
            .get(key)
            .and_then(|entry| (entry.expires_at > now).then(|| entry.value.clone()))
    }

    pub(crate) async fn insert(&self, key: String, value: T, negative: bool) {
        let now = Instant::now();
        let ttl = if negative {
            self.miss_ttl
        } else {
            self.hit_ttl
        };
        let mut entries = self.entries.write().await;
        if entries.len() >= self.capacity && !entries.contains_key(&key) {
            entries.retain(|_, entry| entry.expires_at > now);
            if entries.len() >= self.capacity {
                if let Some(oldest) = entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.stored_at)
                    .map(|(key, _)| key.clone())
                {
                    entries.remove(&oldest);
                }
            }
        }
        entries.insert(
            key,
            CacheEntry {
                value,
                stored_at: now,
                expires_at: now + ttl,
            },
        );
    }

    #[cfg(test)]
    pub(crate) async fn len(&self) -> usize {
        self.entries.read().await.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cache_expires_and_evicts_oldest_entries() {
        let cache = TimedCache::new(2, Duration::from_millis(40), Duration::from_millis(10));
        cache.insert("a".into(), 1, false).await;
        cache.insert("b".into(), 2, false).await;
        cache.insert("c".into(), 3, false).await;
        assert_eq!(cache.len().await, 2);
        assert!(cache.get("a").await.is_none());
        assert_eq!(cache.get("c").await, Some(3));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(cache.get("c").await.is_none());
    }
}
