mod common;

use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, HeaderValue};
use serde_json::{json, Value};
use zhouzhou_danmaku_interface::{
    ConnectionState, DanmakuEvent, EmitOutcome, EventBody, EventIngress, EventSink, IngressOutcome,
    IngressRequest,
};
use zhouzhou_domain::{Badge, DanmakuInput};
use zhouzhou_dyhub_adapter::{
    hmac_sha256_hex, js_trim, normalize_webhook_chat, strip_emoji_placeholders, to_domain_input,
    verify_signature, DyHubWebhookIngress, WebhookIgnoreReason, WebhookNormalizeError,
};

const ROOM: &str = "100000000001";
const NOW: i64 = 1_800_000_000_000;

fn chat_body() -> Value {
    json!({
        "id": "msg-001",
        "roomId": ROOM,
        "platform": "douyin",
        "type": "chat",
        "ts": 1_798_700_004_900i64,
        "receivedAt": 1,
        "user": {
            "id": "10001",
            "nickname": "小A",
            "fansClub": {
                "name": "星光",
                "level": 9,
                "anchorId": "100000000000001",
                "status": 1
            }
        },
        "data": { "content": "排队 晴天" }
    })
}

fn sig_headers(raw: &[u8], secret: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-dyhub-signature",
        HeaderValue::from_str(&format!("sha256={}", hmac_sha256_hex(raw, secret)))
            .expect("signature header"),
    );
    headers
}

fn request(raw: &[u8], headers: HeaderMap, received_at: i64) -> IngressRequest {
    IngressRequest {
        headers,
        raw_body: Bytes::copy_from_slice(raw),
        received_at,
    }
}

fn normalize(body: &Value) -> DanmakuEvent {
    normalize_webhook_chat(body, Some("fallback-room"), NOW, ConnectionState::Connected)
        .expect("body normalizes")
}

#[test]
fn full_chat_mapping_preserves_envelope_user_and_cleaned_content() {
    let body = json!({
        "id": 12345,
        "roomId": 100000000001u64,
        "platform": "douyin",
        "type": "chat",
        "ts": 1_798_700_004_900i64,
        "receivedAt": 42,
        "user": {
            "id": 42,
            "nickname": " 小A ",
            "fansClub": {
                "name": "星光",
                "level": 9,
                "anchorId": "100000000000001",
                "status": 1
            }
        },
        "data": { "content": "  [比心] 排队 [玫瑰]晴天[笑]  " }
    });
    let event = normalize(&body);

    assert_eq!(event.schema_version, "1.0");
    assert_eq!(event.platform.as_str(), "douyin");
    assert_eq!(event.room_id.as_deref(), Some(ROOM));
    assert_eq!(event.message_id.as_deref(), Some("12345"));
    assert_eq!(event.timestamp, 1_798_700_004_900);
    assert_eq!(
        event.received_at, NOW,
        "body.receivedAt must not replace local receive time"
    );
    assert_eq!(event.connection_state, ConnectionState::Connected);
    match &event.body {
        EventBody::Chat(payload) => assert_eq!(payload.content, "排队 晴天"),
        other => panic!("unexpected body: {other:?}"),
    }
    let user = event.user.as_ref().expect("chat has user");
    assert_eq!(user.user_id.as_deref(), Some("42"));
    assert_eq!(user.nickname.as_deref(), Some(" 小A "));
    let fans_club = user.fans_club.as_ref().expect("fans club preserved");
    assert_eq!(fans_club.name.as_deref(), Some("星光"));
    assert_eq!(fans_club.level, Some(9));
    assert_eq!(fans_club.anchor_id.as_deref(), Some("100000000000001"));
    assert_eq!(fans_club.status, Some(1));
}

#[test]
fn platform_room_id_message_id_and_fallback_semantics() {
    let mut body = chat_body();
    body.as_object_mut().unwrap().remove("platform");
    body["roomId"] = Value::Null;
    body["id"] = json!("");
    let event = normalize(&body);
    assert_eq!(
        event.platform.as_str(),
        "douyin",
        "missing platform uses adapter capability"
    );
    assert_eq!(event.room_id.as_deref(), Some("fallback-room"));
    assert_eq!(event.message_id, None);

    body["platform"] = json!("kuaishou");
    body["roomId"] = json!("  ");
    body["id"] = json!(0);
    let event = normalize(&body);
    assert_eq!(
        event.platform.as_str(),
        "kuaishou",
        "explicit unknown platform must not be silently rewritten"
    );
    assert_eq!(event.room_id.as_deref(), Some("fallback-room"));
    assert_eq!(event.message_id.as_deref(), Some("0"));

    body["roomId"] = json!(roomless_value());
    let event = normalize_webhook_chat(&body, None, NOW, ConnectionState::Connected)
        .expect("normalizes without fallback");
    assert_eq!(
        event.room_id, None,
        "blank/missing room stays null without fallback"
    );

    body["platform"] = json!("   ");
    let event = normalize(&body);
    assert_eq!(event.platform.as_str(), "douyin");
}

fn roomless_value() -> Value {
    json!("   ")
}

#[test]
fn timestamp_requires_positive_integer_or_falls_back_to_received_at() {
    let mut valid = chat_body();
    valid["ts"] = json!(1_798_700_009_999i64);
    assert_eq!(normalize(&valid).timestamp, 1_798_700_009_999);

    for invalid in [
        Value::Null,
        json!(0),
        json!(-1),
        json!(1.5),
        json!("1798700004900"),
        json!(true),
        json!({}),
    ] {
        let mut body = chat_body();
        body["ts"] = invalid;
        assert_eq!(
            normalize(&body).timestamp,
            NOW,
            "invalid ts should fall back to receivedAt"
        );
    }

    let mut body = chat_body();
    body.as_object_mut().unwrap().remove("ts");
    assert_eq!(normalize(&body).timestamp, NOW);
}

#[test]
fn missing_or_invalid_user_maps_to_unknown_snapshot() {
    for user in [
        None,
        Some(Value::Null),
        Some(json!("not-an-object")),
        Some(json!(["list"])),
    ] {
        let mut body = chat_body();
        match user {
            None => {
                body.as_object_mut().unwrap().remove("user");
            }
            Some(value) => body["user"] = value,
        }
        let event = normalize(&body);
        let snapshot = event.user.expect("chat must carry user object");
        assert_eq!(snapshot.user_id, None);
        assert_eq!(snapshot.nickname, None);
        assert_eq!(snapshot.fans_club, None);
    }

    let mut body = chat_body();
    body["user"] = json!({"id": "  ", "nickname": " \t\u{3000}\u{FEFF} "});
    let snapshot = normalize(&body).user.unwrap();
    assert_eq!(snapshot.user_id, None);
    assert_eq!(snapshot.nickname, None, "pure whitespace nickname is null");
    assert_eq!(snapshot.fans_club, None);
}

#[test]
fn fans_club_preserves_three_states_and_clamps_invalid_fields_to_null() {
    let mut body = chat_body();
    body["user"]["fansClub"] = Value::Null;
    assert!(normalize(&body).user.unwrap().fans_club.is_none());
    body.as_object_mut().unwrap()["user"]
        .as_object_mut()
        .unwrap()
        .remove("fansClub");
    assert!(normalize(&body).user.unwrap().fans_club.is_none());
    body["user"]["fansClub"] = json!("not-object");
    assert!(normalize(&body).user.unwrap().fans_club.is_none());
    body["user"]["fansClub"] = json!([]);
    assert!(normalize(&body).user.unwrap().fans_club.is_none());

    body["user"]["fansClub"] = json!({});
    let fans_club = normalize(&body).user.unwrap().fans_club;
    let fans_club = fans_club.expect("empty object still proves presence");
    assert_eq!(fans_club.name, None);
    assert_eq!(fans_club.level, None);
    assert_eq!(fans_club.anchor_id, None);
    assert_eq!(fans_club.status, None);

    body["user"]["fansClub"] = json!({
        "name": "   ",
        "level": 0,
        "anchorId": " \t ",
        "status": -1
    });
    let fans_club = normalize(&body).user.unwrap().fans_club.unwrap();
    assert_eq!(fans_club.name, None);
    assert_eq!(fans_club.level, None);
    assert_eq!(fans_club.anchor_id, None);
    assert_eq!(fans_club.status, None);

    for valid_level in [1, 5, 19] {
        body["user"]["fansClub"] = json!({
            "name": "",
            "level": valid_level,
            "anchorId": "501",
            "status": 0
        });
        let fans_club = normalize(&body).user.unwrap().fans_club.unwrap();
        assert_eq!(fans_club.name, None, "empty name is null");
        assert_eq!(fans_club.level, Some(valid_level));
        assert_eq!(fans_club.anchor_id.as_deref(), Some("501"));
        assert_eq!(fans_club.status, Some(0), "status zero is valid");
    }

    for invalid_level in [
        json!(-1),
        json!(5.5),
        json!("9"),
        json!("abc"),
        json!(true),
        Value::Null,
        json!(u64::from(u32::MAX) + 1),
    ] {
        body["user"]["fansClub"] = json!({
            "name": "星光",
            "level": invalid_level,
            "anchorId": "501",
            "status": 2
        });
        let fans_club = normalize(&body).user.unwrap().fans_club.unwrap();
        assert_eq!(fans_club.level, None, "invalid level must become null");
        assert_eq!(fans_club.name.as_deref(), Some("星光"));
        assert_eq!(fans_club.status, Some(2));
    }
}

#[test]
fn emoji_placeholder_removal_matches_js_utf16_character_count() {
    assert_eq!(
        strip_emoji_placeholders("[比心]排队[玫瑰] 晴天[笑]"),
        "排队 晴天"
    );
    assert_eq!(strip_emoji_placeholders("[123456789012]歌名"), "歌名");
    assert_eq!(
        strip_emoji_placeholders("[1234567890123]歌名"),
        "[1234567890123]歌名"
    );
    assert_eq!(strip_emoji_placeholders("[]x"), "[]x");
    assert_eq!(strip_emoji_placeholders("[unclosed"), "[unclosed");
    assert_eq!(strip_emoji_placeholders("[[abc]"), "");
    assert_eq!(
        strip_emoji_placeholders("[😀😀😀😀😀😀]x"),
        "x",
        "six emoji are 12 UTF-16 units and match"
    );
    assert_eq!(
        strip_emoji_placeholders("[😀😀😀😀😀😀a]x"),
        "[😀😀😀😀😀😀a]x",
        "six emoji plus ASCII are 13 UTF-16 units and do not match"
    );
    assert_eq!(
        strip_emoji_placeholders("[😀😀😀😀😀a]x"),
        "x",
        "five emoji plus ASCII are 11 UTF-16 units and match"
    );

    assert_eq!(js_trim("\u{FEFF}\u{3000}\u{00A0}abc\u{2028}"), "abc");
    assert_eq!(js_trim("\t\n abc \r"), "abc");
    assert_eq!(js_trim("\u{0085}abc\u{0085}"), "\u{0085}abc\u{0085}");
}

#[test]
fn content_validation_matches_legacy_null_and_pure_emoji_ignoring() {
    let mut body = chat_body();
    for pure in [
        json!("[比心]"),
        json!("[比心][玫瑰] [笑]"),
        json!(" \u{3000}\u{FEFF} "),
        json!("[123456789012]"),
        json!(["[比心]"]),
        Value::Null,
    ] {
        body["data"]["content"] = pure;
        assert_eq!(
            normalize_webhook_chat(&body, Some("x"), NOW, ConnectionState::Connected),
            Err(WebhookNormalizeError::Ignored(
                WebhookIgnoreReason::EmptyContent
            ))
        );
    }

    body["data"] = json!({});
    assert!(matches!(
        normalize_webhook_chat(&body, Some("x"), NOW, ConnectionState::Connected),
        Err(WebhookNormalizeError::Ignored(
            WebhookIgnoreReason::EmptyContent
        ))
    ));
    body["data"] = json!("not-object");
    assert!(matches!(
        normalize_webhook_chat(&body, Some("x"), NOW, ConnectionState::Connected),
        Err(WebhookNormalizeError::Ignored(
            WebhookIgnoreReason::EmptyContent
        ))
    ));

    body = chat_body();
    body["data"]["content"] = json!(123);
    assert_eq!(
        normalize(&body).body,
        EventBody::Chat(zhouzhou_danmaku_interface::ChatPayload {
            content: "123".to_string()
        })
    );
    body["data"]["content"] = json!(true);
    assert_eq!(
        normalize(&body).body,
        EventBody::Chat(zhouzhou_danmaku_interface::ChatPayload {
            content: "true".to_string()
        })
    );
}

#[test]
fn non_chat_and_non_object_bodies_are_ignored() {
    for body in [
        json!({"type": "gift", "data": {"content": "x"}}),
        json!({"data": {"content": "x"}}),
        json!({"type": 123, "data": {"content": "x"}}),
        json!(null),
        json!([]),
        json!("chat"),
        json!(42),
    ] {
        assert_eq!(
            normalize_webhook_chat(&body, Some("x"), NOW, ConnectionState::Connected),
            Err(WebhookNormalizeError::Ignored(WebhookIgnoreReason::NonChat))
        );
    }
    let mut body = chat_body();
    assert!(matches!(
        normalize_webhook_chat(&body, Some("x"), 0, ConnectionState::Connected),
        Err(WebhookNormalizeError::InvalidReceivedAt(0))
    ));
    body["type"] = json!("chat");
    assert!(matches!(
        normalize_webhook_chat(&body, Some("x"), -5, ConnectionState::Connected),
        Err(WebhookNormalizeError::InvalidReceivedAt(-5))
    ));
}

#[test]
fn legacy_domain_projection_matches_old_normalized_input() {
    let mut body = chat_body();
    body["user"]["nickname"] = json!("😀".repeat(21));
    body["user"]["fansClub"]["name"] = Value::Null;
    let event = normalize(&body);
    let input = to_domain_input(&event, Some("other-room")).expect("chat projects");
    let expected_emoji_nick = "😀".repeat(20);
    assert_eq!(input.nick.as_deref(), Some(expected_emoji_nick.as_str()));
    assert_eq!(input.text, "排队 晴天");
    assert_eq!(input.ts, Some(1_798_700_004_900));
    assert_eq!(input.source, "dyhub");
    assert_eq!(input.room_id, Some(json!(ROOM)));
    assert_eq!(
        input.badge,
        Some(Badge {
            name: String::new(),
            level: 9.0
        })
    );

    let mut long_ascii = chat_body();
    long_ascii["user"]["nickname"] = json!("a".repeat(41));
    let projected = to_domain_input(&normalize(&long_ascii), None).unwrap();
    let expected_ascii_nick = "a".repeat(40);
    assert_eq!(
        projected.nick.as_deref(),
        Some(expected_ascii_nick.as_str())
    );

    let mut unknown_level = chat_body();
    unknown_level["user"]["fansClub"]["level"] = json!("9");
    let projected = to_domain_input(&normalize(&unknown_level), None).unwrap();
    assert_eq!(projected.badge, None);

    let mut no_club = chat_body();
    no_club["user"]["fansClub"] = Value::Null;
    let projected = to_domain_input(&normalize(&no_club), None).unwrap();
    assert_eq!(projected.badge, None);

    let mut roomless = chat_body();
    roomless.as_object_mut().unwrap().remove("roomId");
    roomless.as_object_mut().unwrap().remove("user");
    roomless.as_object_mut().unwrap().remove("ts");
    let event = normalize_webhook_chat(&roomless, None, NOW, ConnectionState::Connected)
        .expect("roomless chat normalizes");
    assert_eq!(event.room_id, None);
    let projected_with_fallback = to_domain_input(&event, Some("anchor-room")).unwrap();
    assert_eq!(projected_with_fallback.room_id, Some(json!("anchor-room")));
    assert_eq!(projected_with_fallback.nick.as_deref(), Some(""));
    let projected_without = to_domain_input(&event, None).unwrap();
    assert_eq!(
        projected_without.room_id,
        Some(json!("")),
        "legacy roomId uses empty string"
    );
    assert_eq!(
        projected_without,
        DanmakuInput {
            nick: Some(String::new()),
            badge: None,
            text: "排队 晴天".to_string(),
            ts: Some(NOW),
            source: "dyhub".to_string(),
            room_id: Some(json!("")),
        }
    );

    let system_event = DanmakuEvent::new(
        zhouzhou_danmaku_interface::Platform::douyin(),
        Some(ROOM.to_string()),
        None,
        NOW,
        NOW,
        ConnectionState::Connected,
        None,
        EventBody::RoomStatus(zhouzhou_danmaku_interface::RoomStatusPayload {
            live: true,
            started_at: Some(NOW),
            title: None,
        }),
    )
    .unwrap();
    assert_eq!(to_domain_input(&system_event, None), None);
}

#[tokio::test]
async fn ingress_accepts_signed_raw_bytes_and_queues_contract_event() {
    let raw = r#"{ "id": "m1", "type": "chat", "roomId": "100000000001",
        "ts": 1798700004900, "user": { "id": "42", "nickname": "小A", "fansClub": null },
        "data": { "content": " [比心]排队 晴天 " } }"#;
    let raw = raw.as_bytes();
    let secret = "top-secret-hmac";
    let ingress = DyHubWebhookIngress::new(secret)
        .with_fallback_room_id("fallback")
        .with_connection_state(ConnectionState::Reconnecting);
    assert_eq!(ingress.collector_id(), "dyhub");
    assert_eq!(ingress.fallback_room_id(), Some("fallback"));
    let (sink, mut queue) = EventSink::with_capacity(8);

    let outcome = ingress
        .accept(request(raw, sig_headers(raw, secret), NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Accepted {
            emitted: 1,
            dropped: 0
        }
    );
    let event = queue.recv().await.expect("event queued");
    assert_eq!(event.message_id.as_deref(), Some("m1"));
    assert_eq!(event.room_id.as_deref(), Some(ROOM));
    assert_eq!(event.timestamp, 1_798_700_004_900);
    assert_eq!(event.received_at, NOW);
    assert_eq!(event.connection_state, ConnectionState::Reconnecting);
    match event.body {
        EventBody::Chat(payload) => assert_eq!(payload.content, "排队 晴天"),
        other => panic!("unexpected body: {other:?}"),
    }
    assert_eq!(sink.metrics().events_received, 1);
    assert_eq!(sink.metrics().events_dropped, 0);
}

#[tokio::test]
async fn ingress_rejects_bad_raw_signature_even_when_json_is_equivalent() {
    let raw = br#"{ "type": "chat", "roomId": "100000000001", "data": { "content": "hi" } }"#;
    let compact = br#"{"type":"chat","roomId":"100000000001","data":{"content":"hi"}}"#;
    let secret = "top-secret-hmac";
    let ingress = DyHubWebhookIngress::new(secret);
    let (sink, mut queue) = EventSink::with_capacity(4);

    let forged = sig_headers(compact, secret);
    let outcome = ingress
        .accept(request(raw, forged, NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Rejected {
            reason: "bad-signature".to_string()
        }
    );
    assert!(queue.try_recv().is_err());
    assert_eq!(sink.metrics(), Default::default());

    let mut uppercase = sig_headers(raw, secret);
    let value = uppercase
        .get("x-dyhub-signature")
        .unwrap()
        .to_str()
        .unwrap();
    let uppercase_value = format!(
        "SHA256={}",
        value.trim_start_matches("sha256=").to_ascii_uppercase()
    );
    uppercase.insert(
        "x-dyhub-signature",
        HeaderValue::from_str(&uppercase_value).unwrap(),
    );
    let outcome = ingress
        .accept(request(raw, uppercase, NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Accepted {
            emitted: 1,
            dropped: 0
        }
    );
    assert!(queue.try_recv().is_ok());

    assert!(verify_signature(raw, &HeaderMap::new(), ""));
}

#[tokio::test]
async fn ingress_parses_json_before_signature_and_reports_stable_reasons() {
    let secret = "secret-value";
    let ingress = DyHubWebhookIngress::new(secret);
    let (sink, mut queue) = EventSink::with_capacity(4);

    let invalid_json = br#"{not json"#;
    let outcome = ingress
        .accept(
            request(invalid_json, sig_headers(invalid_json, secret), NOW),
            &sink,
        )
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Rejected {
            reason: "invalid-json".to_string()
        }
    );

    let bad_json_bad_sig = br#"{not json"#;
    let outcome = ingress
        .accept(request(bad_json_bad_sig, HeaderMap::new(), NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Rejected {
            reason: "invalid-json".to_string()
        }
    );

    let non_chat = br#"{"type":"gift","data":{"content":"x"}}"#;
    let outcome = ingress
        .accept(request(non_chat, HeaderMap::new(), NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Rejected {
            reason: "bad-signature".to_string()
        },
        "signature is verified before chat filtering"
    );
    let outcome = ingress
        .accept(request(non_chat, sig_headers(non_chat, secret), NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Ignored {
            reason: "non-chat".to_string()
        }
    );

    let pure_emoji = r#"{"type":"chat","data":{"content":"[比心] [玫瑰]"}}"#;
    let pure_emoji = pure_emoji.as_bytes();
    let outcome = ingress
        .accept(
            request(pure_emoji, sig_headers(pure_emoji, secret), NOW),
            &sink,
        )
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Ignored {
            reason: "empty-content".to_string()
        }
    );

    let zero_time = br#"{"type":"chat","data":{"content":"hi"}}"#;
    let outcome = ingress
        .accept(request(zero_time, sig_headers(zero_time, secret), 0), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Rejected {
            reason: "invalid-received-at".to_string()
        }
    );
    assert!(queue.try_recv().is_err());
    assert_eq!(sink.metrics().events_received, 0);
}

#[tokio::test]
async fn ingress_empty_secret_disables_hmac_and_applies_fallback_room() {
    let raw = r#"{"type":"chat","data":{"content":"排队 晴天"}}"#;
    let raw = raw.as_bytes();
    let ingress = DyHubWebhookIngress::new("").with_fallback_room_id("anchor-room");
    let (sink, mut queue) = EventSink::with_capacity(4);

    let outcome = ingress
        .accept(request(raw, HeaderMap::new(), NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Accepted {
            emitted: 1,
            dropped: 0
        }
    );
    let event = queue.recv().await.unwrap();
    assert_eq!(event.room_id.as_deref(), Some("anchor-room"));
    assert_eq!(event.timestamp, NOW);
    let user = event.user.as_ref().unwrap();
    assert_eq!(user.user_id, None);
    assert_eq!(user.nickname, None);
    assert_eq!(user.fans_club, None);
    let input = ingress.project_legacy_input(&event).unwrap();
    assert_eq!(input.room_id, Some(json!("anchor-room")));
    assert_eq!(input.nick.as_deref(), Some(""));

    let mut wrong = HeaderMap::new();
    wrong.insert(
        "x-dyhub-signature",
        HeaderValue::from_static("sha256=deadbeef"),
    );
    let outcome = ingress
        .accept(request(raw, wrong, NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Accepted {
            emitted: 1,
            dropped: 0
        }
    );
}

#[tokio::test]
async fn ingress_reports_dropped_queue_without_panicking() {
    let raw = r#"{"type":"chat","data":{"content":"排队 晴天"}}"#;
    let raw = raw.as_bytes();
    let secret = "s";
    let ingress = DyHubWebhookIngress::new(secret);
    let (sink, mut queue) = EventSink::with_capacity_and_timeout(1, Duration::from_millis(10));
    queue.close();

    let outcome = ingress
        .accept(request(raw, sig_headers(raw, secret), NOW), &sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Accepted {
            emitted: 0,
            dropped: 1
        }
    );
    assert_eq!(sink.metrics().events_received, 1);
    assert_eq!(sink.metrics().events_dropped, 1);

    let full_ingress = DyHubWebhookIngress::new("");
    let (full_sink, _full_queue) =
        EventSink::with_capacity_and_timeout(1, Duration::from_millis(10));
    assert_eq!(
        full_sink.emit(normalize(&chat_body())).await,
        EmitOutcome::Queued
    );
    let outcome = full_ingress
        .accept(request(raw, HeaderMap::new(), NOW), &full_sink)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        IngressOutcome::Accepted {
            emitted: 0,
            dropped: 1
        }
    );
    assert_eq!(full_sink.metrics().events_received, 2);
    assert_eq!(full_sink.metrics().events_dropped, 1);
}

#[test]
fn debug_output_never_contains_hmac_secret() {
    let secret = "do-not-print-this-secret";
    let ingress = DyHubWebhookIngress::new(secret);
    let debug = format!("{ingress:?}");
    assert!(!debug.contains(secret));
    assert!(debug.contains("<redacted>"));
}
