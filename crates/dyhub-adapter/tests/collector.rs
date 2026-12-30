mod common;

use std::{sync::Arc, time::Duration};

use common::{test_config, MockTransport, Reply};
use serde_json::json;
use zhouzhou_danmaku_interface::{
    Collector, CollectorLifecycle, ConnectionState, EventBody, RoomTarget,
};
use zhouzhou_dyhub_adapter::{DyHubClient, DyHubCollector};

fn target(room_id: &str) -> RoomTarget {
    RoomTarget {
        platform: "douyin".to_string(),
        room_id: room_id.to_string(),
    }
}

#[tokio::test]
async fn collector_start_emits_snapshot_and_stop_is_idempotent() {
    let transport = MockTransport::new();
    transport.queue_get(
        "/api/rooms",
        Reply::Json(json!({
            "rooms": [{
                "roomId": "room-live",
                "status": "live",
                "startedAt": 1_700_000_000_000i64,
                "progress": {"step": "listening"},
                "stats": {"msgCount": 5}
            }]
        })),
    );
    transport.queue_get(
        "/api/webhooks",
        Reply::Json(json!({"webhooks": [{
            "roomId": "room-live",
            "url": "http://127.0.0.1:8787/ingest/danmaku"
        }]})),
    );
    let mut config = test_config("room-live", "secret");
    config.poll_interval = Duration::from_millis(25);
    let client = Arc::new(DyHubClient::new(config, transport.clone()));
    let (sink, mut queue) = zhouzhou_danmaku_interface::EventSink::with_capacity(16);
    let mut collector = DyHubCollector::new(Arc::clone(&client), sink);

    collector.start(target("room-live")).await.unwrap();
    let status = collector.status();
    assert_eq!(status.lifecycle, CollectorLifecycle::Running);
    assert_eq!(status.connection, ConnectionState::Connected);
    assert_eq!(status.room_live, Some(true));
    assert_eq!(status.room_started_at, Some(1_700_000_000_000));
    assert_eq!(status.room_id.as_deref(), Some("room-live"));
    assert!(status.started_at.is_some());

    let first = queue.recv().await.unwrap();
    assert!(matches!(
        first.body,
        EventBody::ConnectionStatus(ref payload)
            if payload.previous == Some(ConnectionState::Connecting)
    ));
    let second = queue.recv().await.unwrap();
    assert!(matches!(
        second.body,
        EventBody::RoomStatus(ref payload) if payload.live && payload.started_at == Some(1_700_000_000_000)
    ));
    assert_eq!(collector.status().events_received, 2);

    assert_eq!(collector.start(target("room-live")).await, Ok(()));
    assert!(matches!(
        collector.start(target("another-room")).await,
        Err(zhouzhou_danmaku_interface::CollectorError::Protocol(_))
    ));

    client.drain_background().await;
    collector.stop().await.unwrap();
    let stopped = collector.status();
    assert_eq!(stopped.lifecycle, CollectorLifecycle::Stopped);
    assert_eq!(stopped.connection, ConnectionState::Disconnected);
    assert_eq!(stopped.started_at, None);
    assert_eq!(stopped.room_live, None);
    assert_eq!(collector.stop().await, Ok(()));
}

#[tokio::test]
async fn collector_rejects_misconfigured_room_without_leaving_stopped() {
    let transport = MockTransport::new();
    let client = Arc::new(DyHubClient::new(test_config("expected", ""), transport));
    let (sink, _queue) = zhouzhou_danmaku_interface::EventSink::with_capacity(4);
    let mut collector = DyHubCollector::new(client, sink);
    assert!(matches!(
        collector.start(target("other")).await,
        Err(zhouzhou_danmaku_interface::CollectorError::NotConfigured(_))
    ));
    assert_eq!(collector.status().lifecycle, CollectorLifecycle::Stopped);
}

#[tokio::test]
async fn polling_detects_live_transition_and_unreachable_recovery() {
    let transport = MockTransport::new();
    transport.queue_get(
        "/api/rooms",
        Reply::Json(json!({
            "rooms": [{
                "roomId": "room-poll",
                "status": "not-connected"
            }]
        })),
    );
    transport.queue_get(
        "/api/webhooks",
        Reply::Json(json!({"webhooks": [{
            "roomId": "room-poll",
            "url": "http://127.0.0.1:8787/ingest/danmaku"
        }]})),
    );
    transport.queue_get(
        "/api/rooms",
        Reply::Json(json!({
            "rooms": [{
                "roomId": "room-poll",
                "status": "live",
                "startedAt": 1_800_000_000_000i64,
                "progress": {"step": "listening"}
            }]
        })),
    );
    transport.queue_get(
        "/api/rooms",
        Reply::Error(zhouzhou_dyhub_adapter::TransportError::Network(
            "temporary".to_string(),
        )),
    );

    let mut config = test_config("room-poll", "");
    config.probe_cache_ttl = Duration::from_millis(1);
    config.poll_interval = Duration::from_millis(20);
    config.webhook_check_cooldown = Duration::from_secs(60);
    let client = Arc::new(DyHubClient::new(config, transport.clone()));
    let (sink, mut queue) = zhouzhou_danmaku_interface::EventSink::with_capacity(32);
    let mut collector =
        DyHubCollector::new(client, sink).with_poll_interval(Duration::from_millis(20));
    collector.start(target("room-poll")).await.unwrap();
    assert_eq!(collector.status().connection, ConnectionState::Disconnected);

    let mut saw_live = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline && !saw_live {
        let event = tokio::time::timeout_at(deadline, queue.recv())
            .await
            .expect("timed out waiting for polling event")
            .unwrap();
        if matches!(event.body, EventBody::RoomStatus(ref payload) if payload.live) {
            saw_live = true;
        }
    }
    assert!(saw_live, "polling must surface a live room transition");

    collector.stop().await.unwrap();
    assert_eq!(collector.status().lifecycle, CollectorLifecycle::Stopped);
}

#[tokio::test]
async fn unreachable_initial_probe_still_enters_running_state() {
    let transport = MockTransport::new();
    transport.queue_get(
        "/api/rooms",
        Reply::Error(zhouzhou_dyhub_adapter::TransportError::Network(
            "down".to_string(),
        )),
    );
    let client = Arc::new(DyHubClient::new(test_config("room-down", ""), transport));
    let (sink, _queue) = zhouzhou_danmaku_interface::EventSink::with_capacity(4);
    let mut collector = DyHubCollector::new(client, sink);
    collector.start(target("room-down")).await.unwrap();
    let status = collector.status();
    assert_eq!(status.lifecycle, CollectorLifecycle::Running);
    assert_eq!(status.connection, ConnectionState::Disconnected);
    assert_eq!(status.last_error.as_deref(), Some("dyhub unreachable"));
    collector.stop().await.unwrap();
}
