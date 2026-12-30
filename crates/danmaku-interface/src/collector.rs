use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use bytes::Bytes;
use http::HeaderMap;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{CollectorLifecycle, ConnectionState, EventSink};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomTarget {
    pub platform: String,
    pub room_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectorStatus {
    pub collector_id: String,
    pub lifecycle: CollectorLifecycle,
    pub connection: ConnectionState,
    pub room_id: Option<String>,
    pub room_live: Option<bool>,
    pub room_started_at: Option<i64>,
    pub last_event_at: Option<i64>,
    pub last_error: Option<String>,
    pub events_received: u64,
    pub events_dropped: u64,
    pub started_at: Option<i64>,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum CollectorError {
    #[error("collector not configured: {0}")]
    NotConfigured(String),
    #[error("room not found: {0}")]
    RoomNotFound(String),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("operation timed out")]
    Timeout,
    #[error("collector is stopped")]
    Stopped,
}

#[async_trait]
pub trait Collector: Send + Sync {
    fn id(&self) -> &str;

    async fn start(&mut self, room: RoomTarget) -> Result<(), CollectorError>;

    async fn stop(&mut self) -> Result<(), CollectorError>;

    fn status(&self) -> CollectorStatus;
}

#[derive(Clone, Debug)]
pub struct IngressRequest {
    pub headers: HeaderMap,
    pub raw_body: Bytes,
    pub received_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IngressOutcome {
    Accepted { emitted: usize, dropped: usize },
    Ignored { reason: String },
    Rejected { reason: String },
}

#[async_trait]
pub trait EventIngress: Send + Sync {
    fn collector_id(&self) -> &str;

    async fn accept(
        &self,
        request: IngressRequest,
        sink: &EventSink,
    ) -> Result<IngressOutcome, CollectorError>;
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(1)
        .max(1)
}

pub(crate) fn initial_status(collector_id: impl Into<String>) -> CollectorStatus {
    CollectorStatus {
        collector_id: collector_id.into(),
        lifecycle: CollectorLifecycle::Stopped,
        connection: ConnectionState::Disconnected,
        room_id: None,
        room_live: None,
        room_started_at: None,
        last_event_at: None,
        last_error: None,
        events_received: 0,
        events_dropped: 0,
        started_at: None,
    }
}

pub(crate) fn snapshot_status(status: &CollectorStatus, sink: &EventSink) -> CollectorStatus {
    let metrics = sink.metrics();
    let mut snapshot = status.clone();
    snapshot.events_received = metrics.events_received;
    snapshot.events_dropped = metrics.events_dropped;
    snapshot
}

pub fn default_stop_timeout() -> Duration {
    Duration::from_secs(5)
}
