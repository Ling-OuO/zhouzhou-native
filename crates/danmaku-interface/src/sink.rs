use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use tokio::sync::mpsc::{self, error::TrySendError};

use crate::DanmakuEvent;

pub const DEFAULT_QUEUE_CAPACITY: usize = 1024;
pub const DEFAULT_SEND_TIMEOUT: Duration = Duration::from_millis(50);
pub const DEFAULT_DROP_LOG_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventMetrics {
    pub events_received: u64,
    pub events_dropped: u64,
}

#[derive(Debug, Default)]
pub struct CollectorMetrics {
    events_received: AtomicU64,
    events_dropped: AtomicU64,
}

impl CollectorMetrics {
    pub fn snapshot(&self) -> EventMetrics {
        EventMetrics {
            events_received: self.events_received.load(Ordering::Relaxed),
            events_dropped: self.events_dropped.load(Ordering::Relaxed),
        }
    }

    fn reset(&self) {
        self.events_received.store(0, Ordering::Relaxed);
        self.events_dropped.store(0, Ordering::Relaxed);
    }

    fn record_received(&self) {
        self.events_received.fetch_add(1, Ordering::Relaxed);
    }

    fn record_dropped(&self) {
        self.events_dropped.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmitOutcome {
    Queued,
    Dropped,
}

#[derive(Debug)]
struct DropLogThrottle {
    last_logged: Option<Instant>,
    interval: Duration,
}

impl DropLogThrottle {
    fn new(interval: Duration) -> Self {
        Self {
            last_logged: None,
            interval,
        }
    }

    fn should_log(&mut self, now: Instant) -> bool {
        let allowed = self
            .last_logged
            .is_none_or(|last| now.saturating_duration_since(last) >= self.interval);
        if allowed {
            self.last_logged = Some(now);
        }
        allowed
    }
}

#[derive(Clone)]
pub struct EventSink {
    tx: mpsc::Sender<DanmakuEvent>,
    metrics: Arc<CollectorMetrics>,
    wait_timeout: Duration,
    drop_log: Arc<Mutex<DropLogThrottle>>,
}

impl EventSink {
    pub fn new() -> (Self, EventQueue) {
        Self::with_capacity(DEFAULT_QUEUE_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> (Self, EventQueue) {
        Self::with_capacity_and_timeout(capacity, DEFAULT_SEND_TIMEOUT)
    }

    pub fn with_capacity_and_timeout(
        capacity: usize,
        wait_timeout: Duration,
    ) -> (Self, EventQueue) {
        assert!(
            capacity > 0,
            "event queue capacity must be greater than zero"
        );
        let (tx, rx) = mpsc::channel(capacity);
        let sink = Self {
            tx,
            metrics: Arc::new(CollectorMetrics::default()),
            wait_timeout,
            drop_log: Arc::new(Mutex::new(DropLogThrottle::new(DEFAULT_DROP_LOG_INTERVAL))),
        };
        (sink, EventQueue { rx, capacity })
    }

    pub fn metrics(&self) -> EventMetrics {
        self.metrics.snapshot()
    }

    pub fn reset_metrics(&self) {
        self.metrics.reset();
    }

    pub fn wait_timeout(&self) -> Duration {
        self.wait_timeout
    }

    pub async fn emit(&self, event: DanmakuEvent) -> EmitOutcome {
        self.metrics.record_received();
        match self.tx.try_send(event) {
            Ok(()) => EmitOutcome::Queued,
            Err(TrySendError::Closed(_)) => {
                self.record_dropped("event queue is closed");
                EmitOutcome::Dropped
            }
            Err(TrySendError::Full(event)) => {
                match self.tx.send_timeout(event, self.wait_timeout).await {
                    Ok(()) => EmitOutcome::Queued,
                    Err(_) => {
                        self.record_dropped("event queue remained full after timeout");
                        EmitOutcome::Dropped
                    }
                }
            }
        }
    }

    fn record_dropped(&self, reason: &'static str) {
        self.metrics.record_dropped();
        let should_log = self
            .drop_log
            .lock()
            .map(|mut throttle| throttle.should_log(Instant::now()))
            .unwrap_or(true);
        if should_log {
            tracing::warn!(
                reason,
                events_dropped = self.metrics.snapshot().events_dropped,
                "danmaku event dropped under backpressure"
            );
        }
    }
}

impl Default for EventSink {
    fn default() -> Self {
        Self::new().0
    }
}

pub struct EventQueue {
    rx: mpsc::Receiver<DanmakuEvent>,
    capacity: usize,
}

impl EventQueue {
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub async fn recv(&mut self) -> Option<DanmakuEvent> {
        self.rx.recv().await
    }

    pub fn try_recv(&mut self) -> Result<DanmakuEvent, mpsc::error::TryRecvError> {
        self.rx.try_recv()
    }

    pub fn close(&mut self) {
        self.rx.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_log_throttle_allows_first_then_waits_for_interval() {
        let interval = Duration::from_secs(10);
        let start = Instant::now();
        let mut throttle = DropLogThrottle::new(interval);

        assert!(throttle.should_log(start));
        assert!(!throttle.should_log(start + Duration::from_secs(9)));
        assert!(!throttle.should_log(start + Duration::from_millis(9_999)));
        assert!(throttle.should_log(start + interval));
        assert!(!throttle.should_log(start + interval + Duration::from_secs(1)));
        assert!(throttle.should_log(start + Duration::from_secs(20)));
    }
}
