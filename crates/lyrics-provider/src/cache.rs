use std::collections::HashMap;
use std::time::Duration;

use tokio::sync::RwLock;
use tokio::time::Instant;

#[derive(Clone)]
struct CacheEntry<T> {
    value: T,
    stored_at: Instant,
    expires_at: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CacheKind {
    Hit,
    Negative,
    Failure,
}

pub(crate) struct TimedCache<T> {
    entries: RwLock<HashMap<String, CacheEntry<T>>>,
    capacity: usize,
    hit_ttl: Duration,
    miss_ttl: Duration,
    failure_ttl: Duration,
}

impl<T: Clone> TimedCache<T> {
    pub(crate) fn new(
        capacity: usize,
        hit_ttl: Duration,
        miss_ttl: Duration,
        failure_ttl: Duration,
    ) -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
            capacity: capacity.max(1),
            hit_ttl,
            miss_ttl,
            failure_ttl,
        }
    }

    pub(crate) async fn get(&self, key: &str) -> Option<T> {
        let now = Instant::now();
        let entries = self.entries.read().await;
        entries
            .get(key)
            .and_then(|entry| (entry.expires_at > now).then(|| entry.value.clone()))
    }

    pub(crate) async fn insert(&self, key: String, value: T, kind: CacheKind) {
        let now = Instant::now();
        let ttl = match kind {
            CacheKind::Hit => self.hit_ttl,
            CacheKind::Negative => self.miss_ttl,
            CacheKind::Failure => self.failure_ttl,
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
    use tokio::time::advance;

    #[tokio::test(start_paused = true)]
    async fn cache_expires_and_evicts_oldest_entries() {
        let cache = TimedCache::new(
            2,
            Duration::from_millis(40),
            Duration::from_millis(30),
            Duration::from_millis(10),
        );
        cache.insert("a".into(), 1, CacheKind::Hit).await;
        advance(Duration::from_millis(1)).await;
        cache.insert("b".into(), 2, CacheKind::Hit).await;
        cache.insert("c".into(), 3, CacheKind::Hit).await;
        assert_eq!(cache.len().await, 2);
        assert!(cache.get("a").await.is_none());
        advance(Duration::from_millis(39)).await;
        assert_eq!(cache.get("c").await, Some(3));
        advance(Duration::from_millis(1)).await;
        assert!(cache.get("c").await.is_none());

        cache.insert("failure".into(), 4, CacheKind::Failure).await;
        cache.insert("miss".into(), 5, CacheKind::Negative).await;
        advance(Duration::from_millis(9)).await;
        assert_eq!(cache.get("failure").await, Some(4));
        advance(Duration::from_millis(1)).await;
        assert!(cache.get("failure").await.is_none());
        advance(Duration::from_millis(19)).await;
        assert_eq!(cache.get("miss").await, Some(5));
        advance(Duration::from_millis(1)).await;
        assert!(cache.get("miss").await.is_none());
    }
}
