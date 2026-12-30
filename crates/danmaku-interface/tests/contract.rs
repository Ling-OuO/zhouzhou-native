use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use bytes::Bytes;
use http::{HeaderMap, HeaderValue};
use serde_json::{json, Value};
use zhouzhou_danmaku_interface::{
    Collector, CollectorError, CollectorLifecycle, ConnectionState, DanmakuEvent, EmitOutcome,
    EventBody, EventIngress, EventSink, IngressOutcome, IngressRequest, MockCollector, Platform,
    RoomTarget, User,
};

fn fixture_dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("danmaku")
        .join(kind)
}

fn load_fixtures(kind: &str) -> Vec<(String, String)> {
    let mut entries: Vec<_> = fs::read_dir(fixture_dir(kind))
        .expect("fixture directory exists")
        .map(|entry| entry.expect("fixture entry is readable").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            (
                path.file_name()
                    .expect("fixture has a file name")
                    .to_string_lossy()
                    .into_owned(),
                fs::read_to_string(&path).expect("fixture is UTF-8"),
            )
        })
        .collect();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
}

fn parse_event(value: Value) -> DanmakuEvent {
    serde_json::from_value(value).expect("value is a valid DanmakuEvent")
}

fn base_chat() -> Value {
    let raw = load_fixtures("valid")
        .into_iter()
        .find(|(name, _)| name == "chat_fansclub.json")
        .expect("chat fixture exists")
        .1;
    serde_json::from_str(&raw).expect("fixture is valid JSON")
}

fn room() -> RoomTarget {
    RoomTarget {
        platform: "douyin".to_string(),
        room_id: "100000000001".to_string(),
    }
}

fn event_with_id(id: &str) -> DanmakuEvent {
    let mut raw = base_chat();
    raw["messageId"] = Value::String(id.to_string());
    parse_event(raw)
}

async fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "condition was not met before timeout"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

#[test]
fn all_valid_fixtures_parse_and_roundtrip() {
    let fixtures = load_fixtures("valid");
    assert_eq!(fixtures.len(), 14, "fixture inventory must stay in sync");

    for (name, raw) in fixtures {
        let event: DanmakuEvent = serde_json::from_str(&raw)
            .unwrap_or_else(|error| panic!("valid fixture {name} failed: {error}"));
        let encoded = serde_json::to_string(&event).expect("event serializes");
        let decoded: DanmakuEvent = serde_json::from_str(&encoded)
            .unwrap_or_else(|error| panic!("roundtrip of {name} failed: {error}"));
        assert_eq!(event, decoded, "roundtrip changed {name}");

        let original: Value = serde_json::from_str(&raw).expect("fixture is JSON");
        let serialized: Value = serde_json::from_str(&encoded).expect("serialized is JSON");
        assert_eq!(
            serialized["type"], original["type"],
            "type changed for {name}"
        );
        assert_eq!(
            serialized["payload"], original["payload"],
            "payload changed for {name}"
        );
    }
}

#[test]
fn fans_club_tristate_is_preserved() {
    let chat = parse_event(base_chat());
    let Some(user) = chat.user.as_ref() else {
        panic!("chat fixture has a user");
    };
    let Some(fans_club) = user.fans_club.as_ref() else {
        panic!("chat fixture has an object fansClub");
    };
    assert_eq!(fans_club.name, None);
    assert_eq!(fans_club.level, Some(9));
    assert_eq!(fans_club.anchor_id.as_deref(), Some("100000000000001"));
    assert_eq!(fans_club.status, Some(1));

    let unknown = parse_event(
        load_fixtures("valid")
            .into_iter()
            .find(|(name, _)| name == "chat_fansclub_unknown.json")
            .expect("unknown fansClub fixture exists")
            .1
            .parse()
            .expect("fixture is JSON"),
    );
    let unknown_club = unknown
        .user
        .as_ref()
        .and_then(|user| user.fans_club.as_ref())
        .expect("object fansClub remains present");
    assert_eq!(unknown_club.name, None);
    assert_eq!(unknown_club.level, None);
    assert_eq!(unknown_club.anchor_id, None);
    assert_eq!(unknown_club.status, None);

    let no_club = parse_event(
        load_fixtures("valid")
            .into_iter()
            .find(|(name, _)| name == "chat_no_fansclub.json")
            .expect("no fansClub fixture exists")
            .1
            .parse()
            .expect("fixture is JSON"),
    );
    assert!(no_club
        .user
        .as_ref()
        .is_some_and(|user| user.fans_club.is_none()));
}

#[test]
fn all_invalid_fixtures_are_rejected() {
    let fixtures = load_fixtures("invalid");
    assert_eq!(fixtures.len(), 7, "fixture inventory must stay in sync");

    for (name, raw) in fixtures {
        let result = serde_json::from_str::<DanmakuEvent>(&raw);
        assert!(result.is_err(), "invalid fixture {name} was accepted");
    }
}

#[test]
fn unknown_fields_unknown_event_types_and_minor_versions_are_tolerated() {
    let mut raw = base_chat();
    raw["futureEnvelope"] = json!({"anything": true});
    raw["user"]["futureUserField"] = json!(7);
    raw["user"]["fansClub"]["futureClubField"] = json!("ok");
    raw["payload"]["futurePayloadField"] = json!([1, 2, 3]);
    raw["schemaVersion"] = json!("1.7");
    let event = parse_event(raw);
    assert_eq!(event.schema_version, "1.7");
    assert_eq!(event.body.event_type(), "chat");

    let unknown = parse_event(json!({
        "schemaVersion": "1.0",
        "platform": "future-platform",
        "roomId": null,
        "messageId": null,
        "timestamp": 1,
        "receivedAt": 2,
        "type": "viewer_milestone",
        "connectionState": "connected",
        "user": null,
        "payload": {"milestone": 100, "nested": {"a": 1}}
    }));
    match &unknown.body {
        EventBody::Unknown {
            event_type,
            payload,
        } => {
            assert_eq!(event_type, "viewer_milestone");
            assert_eq!(payload["milestone"], 100);
            assert_eq!(payload["nested"]["a"], 1);
        }
        other => panic!("unexpected body: {other:?}"),
    }
    assert_eq!(unknown.event_type(), "viewer_milestone");
    let roundtrip = parse_event(serde_json::to_value(&unknown).expect("event serializes"));
    assert_eq!(roundtrip, unknown);
}

#[test]
fn semantic_contract_violations_are_rejected() {
    let cases: Vec<(&str, Value)> = vec![
        ("schema 2.0", {
            let mut raw = base_chat();
            raw["schemaVersion"] = json!("2.0");
            raw
        }),
        ("schema 1.", {
            let mut raw = base_chat();
            raw["schemaVersion"] = json!("1.");
            raw
        }),
        ("blank platform", {
            let mut raw = base_chat();
            raw["platform"] = json!("   ");
            raw
        }),
        ("zero timestamp", {
            let mut raw = base_chat();
            raw["timestamp"] = json!(0);
            raw
        }),
        ("system event with user", {
            let raw = load_fixtures("valid")
                .into_iter()
                .find(|(name, _)| name == "live_started.json")
                .expect("fixture exists")
                .1;
            let mut value: Value = serde_json::from_str(&raw).expect("fixture is JSON");
            value["user"] = json!({"userId": "1", "nickname": "x", "fansClub": null});
            value
        }),
        ("user event with null user", {
            let raw = load_fixtures("valid")
                .into_iter()
                .find(|(name, _)| name == "follow.json")
                .expect("fixture exists")
                .1;
            let mut value: Value = serde_json::from_str(&raw).expect("fixture is JSON");
            value["user"] = Value::Null;
            value
        }),
        ("empty chat", {
            let mut raw = base_chat();
            raw["payload"]["content"] = json!(" \t\n ");
            raw
        }),
        ("missing user field", {
            let mut raw = base_chat();
            raw["user"]
                .as_object_mut()
                .expect("object")
                .remove("nickname");
            raw
        }),
        ("missing fansClub property", {
            let mut raw = base_chat();
            raw["user"]["fansClub"]
                .as_object_mut()
                .expect("object")
                .remove("status");
            raw
        }),
        ("fansClub below one", {
            let mut raw = base_chat();
            raw["user"]["fansClub"]["level"] = json!(0);
            raw
        }),
        ("negative retry", {
            let raw = load_fixtures("valid")
                .into_iter()
                .find(|(name, _)| name == "connection_status.json")
                .expect("fixture exists")
                .1;
            let mut value: Value = serde_json::from_str(&raw).expect("fixture is JSON");
            value["payload"]["retryInMs"] = json!(-1);
            value
        }),
        ("gift count zero", {
            let raw = load_fixtures("valid")
                .into_iter()
                .find(|(name, _)| name == "gift.json")
                .expect("fixture exists")
                .1;
            let mut value: Value = serde_json::from_str(&raw).expect("fixture is JSON");
            value["payload"]["count"] = json!(0);
            value
        }),
        ("non-object payload", {
            let mut raw = base_chat();
            raw["payload"] = json!("not an object");
            raw
        }),
        ("missing required envelope field", {
            let mut raw = base_chat();
            raw.as_object_mut().expect("object").remove("receivedAt");
            raw
        }),
    ];

    for (label, raw) in cases {
        let result = serde_json::from_value::<DanmakuEvent>(raw);
        assert!(result.is_err(), "case `{label}` should be rejected");
    }
}

#[test]
fn constructor_validates_and_builds_system_event() {
    let event = DanmakuEvent::new(
        Platform::douyin(),
        Some("room".to_string()),
        None,
        100,
        101,
        ConnectionState::Connected,
        None,
        EventBody::RoomStatus(zhouzhou_danmaku_interface::RoomStatusPayload {
            live: false,
            started_at: None,
            title: None,
        }),
    )
    .expect("valid event");
    assert_eq!(event.event_type(), "room_status");
    assert_eq!(event.schema_version, "1.0");

    let invalid = DanmakuEvent::new(
        Platform::douyin(),
        None,
        None,
        100,
        101,
        ConnectionState::Connected,
        None,
        EventBody::Chat(zhouzhou_danmaku_interface::ChatPayload {
            content: "   ".to_string(),
        }),
    );
    assert!(invalid.is_err());
}

#[tokio::test]
async fn sink_try_send_then_times_out_and_counts_drop() {
    let (sink, mut queue) = EventSink::with_capacity_and_timeout(2, Duration::from_millis(45));
    assert_eq!(sink.emit(event_with_id("one")).await, EmitOutcome::Queued);
    assert_eq!(sink.emit(event_with_id("two")).await, EmitOutcome::Queued);

    let started = Instant::now();
    let outcome = sink.emit(event_with_id("three")).await;
    let elapsed = started.elapsed();

    assert_eq!(outcome, EmitOutcome::Dropped);
    assert!(
        elapsed >= Duration::from_millis(35),
        "emit should wait for the configured timeout, got {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "emit blocked too long: {elapsed:?}"
    );
    assert_eq!(sink.metrics().events_received, 3);
    assert_eq!(sink.metrics().events_dropped, 1);

    assert_eq!(
        queue
            .recv()
            .await
            .expect("first event")
            .message_id
            .as_deref(),
        Some("one")
    );
    assert_eq!(
        queue
            .recv()
            .await
            .expect("second event")
            .message_id
            .as_deref(),
        Some("two")
    );
}

#[tokio::test]
async fn sink_waiting_emit_succeeds_when_consumer_drains_before_timeout() {
    let (sink, mut queue) = EventSink::with_capacity_and_timeout(1, Duration::from_millis(300));
    assert_eq!(sink.emit(event_with_id("one")).await, EmitOutcome::Queued);

    let consumer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let event = queue.recv().await.expect("queued event arrives");
        (queue, event)
    });

    let outcome = sink.emit(event_with_id("two")).await;
    let (_queue, first) = consumer.await.expect("consumer task joins");
    assert_eq!(outcome, EmitOutcome::Queued);
    assert_eq!(first.message_id.as_deref(), Some("one"));
    assert_eq!(sink.metrics().events_received, 2);
    assert_eq!(sink.metrics().events_dropped, 0);
}

#[tokio::test]
async fn sink_closed_queue_drops_without_panic_and_reset_clears_counters() {
    let (sink, mut queue) = EventSink::with_capacity_and_timeout(1, Duration::from_millis(5));
    queue.close();
    assert_eq!(sink.emit(event_with_id("one")).await, EmitOutcome::Dropped);
    assert_eq!(sink.metrics().events_received, 1);
    assert_eq!(sink.metrics().events_dropped, 1);

    sink.reset_metrics();
    assert_eq!(sink.metrics().events_received, 0);
    assert_eq!(sink.metrics().events_dropped, 0);
    assert_eq!(queue.capacity(), 1);
    assert!(queue.try_recv().is_err());
}

#[tokio::test]
async fn mock_collector_replays_all_valid_events_and_tracks_status() {
    let events: Vec<DanmakuEvent> = load_fixtures("valid")
        .into_iter()
        .map(|(name, raw)| {
            serde_json::from_str(&raw)
                .unwrap_or_else(|error| panic!("fixture {name} failed: {error}"))
        })
        .collect();
    let (sink, mut queue) = EventSink::with_capacity(64);
    let mut collector = MockCollector::new(sink.clone(), events.clone()).with_id("mock-test");
    assert_eq!(collector.id(), "mock-test");
    assert_eq!(collector.status().lifecycle, CollectorLifecycle::Stopped);

    collector.start(room()).await.expect("mock starts");
    assert_eq!(collector.status().lifecycle, CollectorLifecycle::Running);
    assert_eq!(collector.status().connection, ConnectionState::Connected);
    assert_eq!(collector.status().room_live, Some(true));
    assert_eq!(collector.status().room_id.as_deref(), Some("100000000001"));
    assert!(collector.status().started_at.is_some());

    wait_until(Duration::from_secs(1), || {
        collector.status().events_received == events.len() as u64
    })
    .await;
    let status = collector.status();
    assert_eq!(status.events_dropped, 0);
    assert!(status.last_event_at.is_some());
    assert_eq!(sink.metrics().events_received, events.len() as u64);

    for expected in &events {
        let actual = tokio::time::timeout(Duration::from_secs(1), queue.recv())
            .await
            .expect("replayed event available")
            .expect("queue remains open");
        assert_eq!(&actual, expected);
    }

    collector
        .start(room())
        .await
        .expect("same-target start is idempotent");
    let other_room = RoomTarget {
        platform: "douyin".to_string(),
        room_id: "other".to_string(),
    };
    assert!(matches!(
        collector.start(other_room).await,
        Err(CollectorError::Protocol(_))
    ));

    collector.stop().await.expect("mock stops");
    let stopped = collector.status();
    assert_eq!(stopped.lifecycle, CollectorLifecycle::Stopped);
    assert_eq!(stopped.connection, ConnectionState::Disconnected);
    assert_eq!(stopped.started_at, None);
    assert_eq!(stopped.events_received, events.len() as u64);
    collector.stop().await.expect("stop is idempotent");

    collector.start(room()).await.expect("restart works");
    wait_until(Duration::from_secs(1), || {
        collector.status().events_received == events.len() as u64
    })
    .await;
    assert_eq!(collector.status().events_dropped, 0);
    collector.stop().await.expect("second stop works");
}

#[tokio::test]
async fn mock_collector_handles_validation_and_start_failure() {
    let (sink, _queue) = EventSink::with_capacity(4);
    let mut invalid = MockCollector::new(sink.clone(), vec![]);
    let bad_room = RoomTarget {
        platform: " ".to_string(),
        room_id: "x".to_string(),
    };
    assert!(matches!(
        invalid.start(bad_room).await,
        Err(CollectorError::NotConfigured(_))
    ));
    assert_eq!(invalid.status().lifecycle, CollectorLifecycle::Stopped);

    let mut failing = MockCollector::new(sink, vec![])
        .with_start_error(CollectorError::AuthFailed("bad token".to_string()));
    assert!(matches!(
        failing.start(room()).await,
        Err(CollectorError::AuthFailed(_))
    ));
    let failed = failing.status();
    assert_eq!(failed.lifecycle, CollectorLifecycle::Failed);
    assert_eq!(failed.connection, ConnectionState::Error);
    assert!(failed
        .last_error
        .as_deref()
        .is_some_and(|text| text.contains("bad token")));
    failing.stop().await.expect("failed collector cleans up");
    assert_eq!(failing.status().lifecycle, CollectorLifecycle::Stopped);
}

#[tokio::test]
async fn mock_collector_cancels_long_replay_and_never_emits_after_stop() {
    let events = vec![
        event_with_id("one"),
        event_with_id("two"),
        event_with_id("three"),
    ];
    let (sink, _queue) = EventSink::with_capacity(8);
    let mut collector =
        MockCollector::new(sink, events).with_replay_interval(Duration::from_millis(500));
    collector.start(room()).await.expect("mock starts");
    wait_until(Duration::from_secs(1), || {
        collector.status().events_received == 1
    })
    .await;

    let started = Instant::now();
    collector.stop().await.expect("stop cancels replay");
    assert!(started.elapsed() < Duration::from_millis(300));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(collector.status().events_received, 1);
    assert_eq!(collector.status().events_dropped, 0);
    assert!(collector.status().last_event_at.is_some());
}

#[derive(Debug)]
struct NoopIngress;

#[async_trait::async_trait]
impl EventIngress for NoopIngress {
    fn collector_id(&self) -> &str {
        "noop"
    }

    async fn accept(
        &self,
        _request: IngressRequest,
        _sink: &EventSink,
    ) -> Result<IngressOutcome, CollectorError> {
        let mut headers = HeaderMap::new();
        headers.insert("x-test", HeaderValue::from_static("ok"));
        let _ = IngressRequest {
            headers,
            raw_body: Bytes::from_static(b"{}"),
            received_at: 1,
        };
        Ok(IngressOutcome::Ignored {
            reason: "test".to_string(),
        })
    }
}

#[test]
fn ingress_types_are_object_safe_and_constructible() {
    fn assert_ingress<T: EventIngress + ?Sized>() {}
    assert_ingress::<NoopIngress>();
    let mut user = User::unknown();
    user.nickname = Some("小A".to_string());
    assert_eq!(user.nickname.as_deref(), Some("小A"));
}
