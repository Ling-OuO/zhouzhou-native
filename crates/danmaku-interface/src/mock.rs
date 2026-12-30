use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use tokio::{sync::watch, task::JoinHandle, time::sleep};

use crate::{
    collector::{initial_status, now_ms, snapshot_status},
    Collector, CollectorError, CollectorLifecycle, CollectorStatus, ConnectionState, DanmakuEvent,
    EmitOutcome, EventSink, RoomTarget,
};

pub struct MockCollector {
    id: String,
    sink: EventSink,
    events: Arc<Vec<DanmakuEvent>>,
    replay_interval: Option<Duration>,
    start_delay: Option<Duration>,
    stop_delay: Option<Duration>,
    start_error: Option<CollectorError>,
    status: Arc<Mutex<CollectorStatus>>,
    target: Option<RoomTarget>,
    cancel: Option<watch::Sender<bool>>,
    task: Option<JoinHandle<()>>,
}

impl MockCollector {
    pub fn new(sink: EventSink, events: Vec<DanmakuEvent>) -> Self {
        Self {
            id: "mock".to_string(),
            sink,
            events: Arc::new(events),
            replay_interval: None,
            start_delay: None,
            stop_delay: None,
            start_error: None,
            status: Arc::new(Mutex::new(initial_status("mock"))),
            target: None,
            cancel: None,
            task: None,
        }
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        self.id = id.clone();
        self.lock_status().collector_id = id;
        self
    }

    pub fn with_replay_interval(mut self, interval: Duration) -> Self {
        self.replay_interval = Some(interval);
        self
    }

    pub fn with_start_delay(mut self, delay: Duration) -> Self {
        self.start_delay = Some(delay);
        self
    }

    pub fn with_stop_delay(mut self, delay: Duration) -> Self {
        self.stop_delay = Some(delay);
        self
    }

    pub fn with_start_error(mut self, error: CollectorError) -> Self {
        self.start_error = Some(error);
        self
    }

    fn lock_status(&self) -> std::sync::MutexGuard<'_, CollectorStatus> {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn spawn_replay(
        &mut self,
        cancel_rx: watch::Receiver<bool>,
        status: Arc<Mutex<CollectorStatus>>,
    ) -> JoinHandle<()> {
        let events = Arc::clone(&self.events);
        let sink = self.sink.clone();
        let interval = self.replay_interval;
        tokio::spawn(async move {
            let mut cancel_rx = cancel_rx;
            for (index, event) in events.iter().enumerate() {
                if index > 0 {
                    if let Some(interval) = interval {
                        tokio::select! {
                            _ = sleep(interval) => {}
                            changed = cancel_rx.changed() => {
                                if changed.is_err() || *cancel_rx.borrow() {
                                    return;
                                }
                            }
                        }
                    }
                }
                if *cancel_rx.borrow() {
                    return;
                }
                let outcome = sink.emit(event.clone()).await;
                if outcome == EmitOutcome::Queued {
                    let mut guard = status
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.last_event_at = Some(now_ms());
                }
            }
        })
    }
}

#[async_trait]
impl Collector for MockCollector {
    fn id(&self) -> &str {
        &self.id
    }

    async fn start(&mut self, room: RoomTarget) -> Result<(), CollectorError> {
        if room.platform.trim().is_empty() || room.room_id.trim().is_empty() {
            return Err(CollectorError::NotConfigured(
                "platform and room_id are required".to_string(),
            ));
        }

        {
            let guard = self.lock_status();
            match guard.lifecycle {
                CollectorLifecycle::Running => {
                    let same_target = self.target.as_ref() == Some(&room);
                    return if same_target {
                        Ok(())
                    } else {
                        Err(CollectorError::Protocol(
                            "collector is already running for another room".to_string(),
                        ))
                    };
                }
                CollectorLifecycle::Stopped | CollectorLifecycle::Failed => {}
                CollectorLifecycle::Starting | CollectorLifecycle::Stopping => {
                    return Err(CollectorError::Protocol(format!(
                        "invalid lifecycle transition from {:?} to Starting",
                        guard.lifecycle
                    )));
                }
            }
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

        if let Some(delay) = self.start_delay {
            sleep(delay).await;
        }

        if let Some(error) = self.start_error.clone() {
            let mut guard = self.lock_status();
            guard.lifecycle = CollectorLifecycle::Failed;
            guard.connection = ConnectionState::Error;
            guard.last_error = Some(error.to_string());
            drop(guard);
            return Err(error);
        }

        {
            let mut guard = self.lock_status();
            guard.lifecycle = CollectorLifecycle::Running;
            guard.connection = ConnectionState::Connected;
            guard.room_live = Some(true);
        }

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel = Some(cancel_tx);
        self.task = Some(self.spawn_replay(cancel_rx, Arc::clone(&self.status)));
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
                    guard.last_error = None;
                    guard.room_live = None;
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
        if let Some(delay) = self.stop_delay {
            sleep(delay).await;
        }

        {
            let mut guard = self.lock_status();
            guard.lifecycle = CollectorLifecycle::Stopped;
            guard.connection = ConnectionState::Disconnected;
            guard.started_at = None;
            guard.room_live = None;
            guard.last_error = None;
        }
        self.target = None;
        Ok(())
    }

    fn status(&self) -> CollectorStatus {
        let snapshot = self.lock_status().clone();
        snapshot_status(&snapshot, &self.sink)
    }
}
