use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use tokio::{sync::watch, task::JoinHandle, time::sleep};
use zhouzhou_danmaku_interface::{
    Collector, CollectorError, CollectorLifecycle, CollectorStatus, ConnectionState,
    ConnectionStatusPayload, DanmakuEvent, EmitOutcome, EventBody, EventSink, Platform,
    RoomStatusPayload, RoomTarget,
};

use crate::{
    now_ms,
    probe::{DyHubClient, DyHubProbeData},
    transport::DyHubTransport,
    DYHUB_COLLECTOR_ID,
};

#[derive(Clone, Copy, Debug)]
struct Tracked {
    connection: ConnectionState,
    room_live: Option<bool>,
    room_started_at: Option<i64>,
}

pub struct DyHubCollector<T: DyHubTransport> {
    client: Arc<DyHubClient<T>>,
    sink: EventSink,
    poll_interval: Duration,
    status: Arc<Mutex<CollectorStatus>>,
    target: Option<RoomTarget>,
    cancel: Option<watch::Sender<bool>>,
    task: Option<JoinHandle<()>>,
}

impl<T: DyHubTransport> DyHubCollector<T> {
    pub fn new(client: Arc<DyHubClient<T>>, sink: EventSink) -> Self {
        let poll_interval = client.config().poll_interval;
        Self {
            client,
            sink,
            poll_interval,
            status: Arc::new(Mutex::new(initial_status())),
            target: None,
            cancel: None,
            task: None,
        }
    }

    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval.max(Duration::from_millis(1));
        self
    }

    pub fn poll_interval(&self) -> Duration {
        self.poll_interval
    }

    pub fn client(&self) -> &Arc<DyHubClient<T>> {
        &self.client
    }

    fn lock_status(&self) -> std::sync::MutexGuard<'_, CollectorStatus> {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn initial_status() -> CollectorStatus {
    CollectorStatus {
        collector_id: DYHUB_COLLECTOR_ID.to_string(),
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

fn mapped_probe(
    probe: &DyHubProbeData,
) -> (ConnectionState, Option<bool>, Option<i64>, Option<String>) {
    if !probe.reachable {
        return (
            ConnectionState::Disconnected,
            None,
            None,
            Some("dyhub unreachable".to_string()),
        );
    }
    match probe.status.as_str() {
        "live" => (
            ConnectionState::Connected,
            Some(true),
            probe.started_at,
            None,
        ),
        "connecting" => (ConnectionState::Connecting, None, None, None),
        "not-connected" => (ConnectionState::Disconnected, None, None, None),
        "closed" => (ConnectionState::RoomOffline, Some(false), None, None),
        "error" => (
            ConnectionState::Error,
            None,
            None,
            Some("dyhub room status is error".to_string()),
        ),
        _ => (
            ConnectionState::Error,
            None,
            None,
            Some("unknown dyhub room status".to_string()),
        ),
    }
}

async fn cancelled(cancel: &mut watch::Receiver<bool>) -> bool {
    loop {
        if *cancel.borrow() {
            return true;
        }
        if cancel.changed().await.is_err() {
            return true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn apply_probe(
    sink: &EventSink,
    status: &Arc<Mutex<CollectorStatus>>,
    room_id: Option<&str>,
    tracked: &mut Tracked,
    probe: &DyHubProbeData,
    poll_interval: Duration,
) {
    let (new_connection, new_live, new_started_at, new_error) = mapped_probe(probe);
    let now = now_ms();
    let mut events = Vec::new();

    if new_connection != tracked.connection {
        let retry_in_ms = if new_error.is_some() {
            Some(u64::try_from(poll_interval.as_millis()).unwrap_or(u64::MAX))
        } else {
            None
        };
        let event = DanmakuEvent::new(
            Platform::douyin(),
            room_id.map(str::to_string),
            None,
            now,
            now,
            new_connection,
            None,
            EventBody::ConnectionStatus(ConnectionStatusPayload {
                previous: Some(tracked.connection),
                reason: new_error.clone(),
                retry_in_ms,
            }),
        )
        .expect("connection status derived from probe satisfies the event contract");
        events.push(event);
    }

    let room_changed = new_live.is_some()
        && (tracked.room_live != new_live || tracked.room_started_at != new_started_at);
    if room_changed {
        let live = new_live.expect("room_changed requires a known live flag");
        let event = DanmakuEvent::new(
            Platform::douyin(),
            room_id.map(str::to_string),
            None,
            now,
            now,
            new_connection,
            None,
            EventBody::RoomStatus(RoomStatusPayload {
                live,
                started_at: new_started_at,
                title: None,
            }),
        )
        .expect("room status derived from probe satisfies the event contract");
        events.push(event);
    }

    tracked.connection = new_connection;
    tracked.room_live = new_live;
    tracked.room_started_at = new_started_at;

    {
        let mut guard = status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.connection = new_connection;
        guard.room_live = new_live;
        guard.room_started_at = new_started_at;
        guard.last_error = new_error;
    }

    for event in events {
        if sink.emit(event).await == EmitOutcome::Queued {
            let mut guard = status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.last_event_at = Some(now);
        }
    }
}

#[async_trait]
impl<T: DyHubTransport> Collector for DyHubCollector<T> {
    fn id(&self) -> &str {
        DYHUB_COLLECTOR_ID
    }

    async fn start(&mut self, room: RoomTarget) -> Result<(), CollectorError> {
        {
            let guard = self.lock_status();
            match guard.lifecycle {
                CollectorLifecycle::Running => {
                    return if self.target.as_ref() == Some(&room) {
                        Ok(())
                    } else {
                        Err(CollectorError::Protocol(
                            "collector is already running for another room".to_string(),
                        ))
                    };
                }
                CollectorLifecycle::Starting | CollectorLifecycle::Stopping => {
                    return Err(CollectorError::Protocol(format!(
                        "invalid lifecycle transition from {:?} to Starting",
                        guard.lifecycle
                    )));
                }
                CollectorLifecycle::Stopped | CollectorLifecycle::Failed => {}
            }
        }

        if room.platform.trim().is_empty()
            || room.room_id.trim().is_empty()
            || room.room_id != self.client.config().room_id
        {
            return Err(CollectorError::NotConfigured(
                "target room must match the configured DyHub room_id".to_string(),
            ));
        }

        self.sink.reset_metrics();
        let started_at = now_ms();
        {
            let mut guard = self.lock_status();
            guard.lifecycle = CollectorLifecycle::Starting;
            guard.connection = ConnectionState::Connecting;
            guard.room_id = Some(room.room_id.clone());
            guard.room_live = None;
            guard.room_started_at = None;
            guard.last_event_at = None;
            guard.last_error = None;
            guard.started_at = Some(started_at);
        }
        self.target = Some(room);

        let initial_probe = self.client.probe().await;
        let room_id = self.client.config().room_id.clone();
        let mut tracked = Tracked {
            connection: ConnectionState::Connecting,
            room_live: None,
            room_started_at: None,
        };
        apply_probe(
            &self.sink,
            &self.status,
            Some(&room_id),
            &mut tracked,
            &initial_probe,
            self.poll_interval,
        )
        .await;
        self.lock_status().lifecycle = CollectorLifecycle::Running;

        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.cancel = Some(cancel_tx);
        let sink = self.sink.clone();
        let status = Arc::clone(&self.status);
        let client = Arc::clone(&self.client);
        let poll_interval = self.poll_interval;
        let observed_room_id = room_id;
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancelled(&mut cancel_rx) => break,
                    _ = sleep(poll_interval) => {}
                }
                let probe = tokio::select! {
                    _ = cancelled(&mut cancel_rx) => break,
                    probe = client.probe() => probe,
                };
                apply_probe(
                    &sink,
                    &status,
                    Some(&observed_room_id),
                    &mut tracked,
                    &probe,
                    poll_interval,
                )
                .await;
            }
        });
        self.task = Some(task);
        Ok(())
    }

    async fn stop(&mut self) -> Result<(), CollectorError> {
        let lifecycle = self.lock_status().lifecycle;
        match lifecycle {
            CollectorLifecycle::Stopped => return Ok(()),
            CollectorLifecycle::Failed => {
                {
                    let mut guard = self.lock_status();
                    guard.lifecycle = CollectorLifecycle::Stopped;
                    guard.connection = ConnectionState::Disconnected;
                    guard.started_at = None;
                    guard.room_live = None;
                    guard.room_started_at = None;
                    guard.last_error = None;
                }
                self.target = None;
                return Ok(());
            }
            CollectorLifecycle::Stopping => {
                return Err(CollectorError::Protocol(
                    "collector is already stopping".to_string(),
                ));
            }
            CollectorLifecycle::Starting | CollectorLifecycle::Running => {}
        }

        self.lock_status().lifecycle = CollectorLifecycle::Stopping;
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(true);
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        {
            let mut guard = self.lock_status();
            guard.lifecycle = CollectorLifecycle::Stopped;
            guard.connection = ConnectionState::Disconnected;
            guard.started_at = None;
            guard.room_live = None;
            guard.room_started_at = None;
            guard.last_error = None;
        }
        self.target = None;
        Ok(())
    }

    fn status(&self) -> CollectorStatus {
        let mut snapshot = self.lock_status().clone();
        let metrics = self.sink.metrics();
        snapshot.events_received = metrics.events_received;
        snapshot.events_dropped = metrics.events_dropped;
        snapshot
    }
}
