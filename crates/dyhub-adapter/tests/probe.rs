mod common;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use common::{test_config, MockTransport, Reply};
use serde_json::json;
use zhouzhou_dyhub_adapter::DyHubClient;

#[tokio::test]
async fn probe_maps_room_and_not_connected_shapes_and_uses_cache() {
    let transport = MockTransport::new();
    transport.queue_get(
        "/api/rooms",
        Reply::Json(json!({
            "rooms": [{
                "roomId": "room-1",
                "status": "live",
                "startedAt": "1700000000000",
                "progress": {"step": "listening"},
                "stats": {"msgCount": 42}
            }]
        })),
    );
    let mut config = test_config("room-1", "secret");
    config.probe_cache_ttl = Duration::from_millis(50);
    config.webhook_check_cooldown = Duration::from_secs(60);
    let client = Arc::new(DyHubClient::new(config, transport.clone()));

    let first = client.probe().await;
    assert!(first.reachable);
    assert_eq!(first.status, "live");
    assert_eq!(first.step, "listening");
    assert_eq!(first.msgs, 42);
    assert_eq!(first.started_at, Some(1_700_000_000_000));
    assert_eq!(transport.requests_for("GET", "/api/rooms").len(), 1);
    assert_eq!(client.cached_probe(), first);

    // Webhook self-healing is non-blocking. Supply its responses and let it
    // settle, then prove cached reads did not issue another rooms request.
    transport.queue_get(
        "/api/webhooks",
        Reply::Json(json!({
            "webhooks": [{
                "roomId": "room-1",
                "url": "http://127.0.0.1:8787/ingest/danmaku"
            }]
        })),
    );
    client.drain_background().await;
    let cached = client.probe().await;
    assert_eq!(cached.status, "live");
    assert_eq!(transport.requests_for("GET", "/api/rooms").len(), 1);
    assert_eq!(
        transport.requests_for("GET", "/api/webhooks").len(),
        1,
        "first live probe triggers one throttled webhook check"
    );
}

#[tokio::test]
async fn closed_room_reconnects_with_legacy_account_choice_and_registers_webhook() {
    let transport = MockTransport::new();
    transport.queue_get(
        "/api/rooms",
        Reply::Json(json!({
            "rooms": [{
                "roomId": "room-2",
                "status": "closed",
                "progress": {"step": "resolving"}
            }]
        })),
    );
    transport.queue_get(
        "/api/accounts",
        Reply::Json(json!({
            "accounts": [
                {"id": "other", "name": "其他账号", "hasLogin": true},
                {"id": "anchor", "name": "主播账号", "hasLogin": false}
            ]
        })),
    );
    transport.queue_post("/api/rooms/connect", Reply::Status(202));
    transport.queue_get("/api/webhooks", Reply::Json(json!({"webhooks": []})));
    transport.queue_post("/api/webhooks", Reply::Status(201));

    let mut config = test_config("room-2", "secret value");
    config.reconnect_cooldown = Duration::from_secs(300);
    config.webhook_check_cooldown = Duration::from_secs(15);
    let client = Arc::new(DyHubClient::new(config, transport.clone()));
    let probe = client.probe().await;
    assert_eq!(probe.status, "closed");
    client.drain_background().await;

    let connects = transport.requests_for("POST", "/api/rooms/connect");
    assert_eq!(connects.len(), 1);
    assert_eq!(
        connects[0].body,
        Some(json!({"roomId": "room-2", "accountId": "anchor"}))
    );
    let webhooks = transport.requests_for("POST", "/api/webhooks");
    assert_eq!(webhooks.len(), 1);
    assert_eq!(
        webhooks[0].body,
        Some(json!({
            "roomId": "room-2",
            "url": "http://127.0.0.1:8787/ingest/danmaku",
            "secret": "secret value"
        }))
    );
    let observed = client.cached_probe();
    assert_eq!(
        observed.last_reconnect_result,
        Some(zhouzhou_dyhub_adapter::DyHubActionOutcome::HttpStatus(202))
    );
    // The original webhook handler records only the status of a fresh
    // registration and reports failures as short strings.
    assert_eq!(observed.webhook, None);
    assert_eq!(observed.webhook_re_registered, Some(201));
}

#[tokio::test]
async fn reconnect_and_webhook_checks_respect_cooldowns_and_step_listening() {
    let transport = MockTransport::new();
    transport.queue_get(
        "/api/rooms",
        Reply::Json(json!({
            "rooms": [{
                "roomId": "room-3",
                "status": "error",
                "progress": {"step": "listening"}
            }]
        })),
    );
    transport.queue_get("/api/webhooks", Reply::Json(json!({"webhooks": []})));
    transport.queue_post(
        "/api/webhooks",
        Reply::Error(zhouzhou_dyhub_adapter::TransportError::Network(
            "offline".to_string(),
        )),
    );
    let mut config = test_config("room-3", "");
    config.probe_cache_ttl = Duration::from_millis(1);
    let client = Arc::new(DyHubClient::new(config, transport.clone()));
    client.probe().await;
    client.drain_background().await;

    assert!(
        transport
            .requests_for("POST", "/api/rooms/connect")
            .is_empty(),
        "step=listening suppresses reconnect even when status=error"
    );
    let observed = client.cached_probe();
    assert_eq!(
        observed.webhook.as_deref(),
        Some("ERR network error: offline")
    );
    assert_eq!(observed.webhook_re_registered, None);

    tokio::time::sleep(Duration::from_millis(5)).await;
    client.probe().await;
    client.drain_background().await;
    assert_eq!(
        transport.requests_for("GET", "/api/webhooks").len(),
        1,
        "15 second webhook cooldown prevents repeated checks"
    );
}

#[tokio::test]
async fn unreachable_probe_fails_soft_and_expires_cache() {
    let transport = MockTransport::new();
    transport.queue_get(
        "/api/rooms",
        Reply::Error(zhouzhou_dyhub_adapter::TransportError::Network(
            "connection refused".to_string(),
        )),
    );
    let mut config = test_config("room", "");
    config.probe_cache_ttl = Duration::from_millis(10);
    let client = Arc::new(DyHubClient::new(config, transport));
    let probe = client.probe().await;
    assert!(!probe.reachable);
    assert_eq!(probe.status, "unknown");
    tokio::time::sleep(Duration::from_millis(15)).await;
    let second = client.probe().await;
    assert!(!second.reachable);
}

#[tokio::test]
async fn reset_background_throttles_allows_forced_retry() {
    let transport = MockTransport::new();
    for _ in 0..2 {
        transport.queue_get(
            "/api/rooms",
            Reply::Json(json!({"rooms": [{"roomId": "room-4", "status": "closed"}]})),
        );
        transport.queue_get("/api/accounts", Reply::Json(json!({"accounts": []})));
        transport.queue_post("/api/rooms/connect", Reply::Status(202));
        transport.queue_get(
            "/api/webhooks",
            Reply::Json(json!({"webhooks": [{
                "roomId": "room-4",
                "url": "http://127.0.0.1:8787/ingest/danmaku"
            }]})),
        );
    }
    let mut config = test_config("room-4", "");
    config.probe_cache_ttl = Duration::from_millis(1);
    config.reconnect_cooldown = Duration::from_secs(300);
    config.webhook_check_cooldown = Duration::from_secs(300);
    let client = Arc::new(DyHubClient::new(config, transport.clone()));
    client.probe().await;
    client.drain_background().await;
    client.reset_background_throttles();
    tokio::time::sleep(Duration::from_millis(5)).await;
    client.probe().await;
    client.drain_background().await;
    assert_eq!(
        transport.requests_for("POST", "/api/rooms/connect").len(),
        2
    );
    assert_eq!(transport.requests_for("GET", "/api/webhooks").len(), 2);
}

#[tokio::test]
async fn probe_timeout_is_soft_and_returns_within_bound() {
    let transport = MockTransport::new();
    transport.queue_get("/api/rooms", Reply::Hang(Duration::from_millis(500)));
    let mut config = test_config("room", "");
    config.probe_timeout = Duration::from_millis(20);
    let client = Arc::new(DyHubClient::new(config, transport));
    let started = Instant::now();
    let probe = client.probe().await;
    assert!(!probe.reachable);
    assert!(started.elapsed() < Duration::from_millis(250));
}
