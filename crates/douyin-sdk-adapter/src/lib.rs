//! Adapter from the native Douyin SDK event stream to the existing domain router.
//!
//! The SDK owns transport, protocol decoding, reconnects and event normalization.
//! This crate only translates native Chat events into the stable domain input.

use douyin_live_sdk::{
    command::{NormalizedDanmaku, Source},
    events::EventEnvelope,
};
use zhouzhou_domain::{Badge, DanmakuInput};

pub const SOURCE: &str = "douyin-sdk";

#[derive(Clone, Debug, Default)]
pub struct DouyinSdkAdapter;

impl DouyinSdkAdapter {
    pub fn new() -> Self {
        Self
    }

    pub fn to_domain_input(&self, event: &EventEnvelope) -> Option<DanmakuInput> {
        let normalized = NormalizedDanmaku::from_event(event)?;
        Some(normalized_to_domain(normalized))
    }

    pub fn accepts_event(&self, event: &EventEnvelope) -> bool {
        matches!(event.kind, douyin_live_sdk::events::EventKind::Chat { .. })
    }
}

pub fn from_event(event: &EventEnvelope) -> Option<DanmakuInput> {
    DouyinSdkAdapter::new().to_domain_input(event)
}

fn normalized_to_domain(input: NormalizedDanmaku) -> DanmakuInput {
    let source = match input.source {
        Source::Native => SOURCE,
        Source::Dyhub => "dyhub",
        Source::Userscript => "userscript",
    };
    DanmakuInput {
        nick: Some(input.nick),
        badge: input.badge.map(|badge| Badge {
            name: badge.name,
            level: badge.level as f64,
        }),
        text: input.text,
        ts: Some(input.ts),
        source: source.to_string(),
        room_id: Some(serde_json::Value::String(input.room_id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use douyin_live_sdk::events::{EventEnvelope, EventKind, User};

    #[test]
    fn maps_chat_to_domain_input() {
        let event = EventEnvelope {
            id: "evt-1".to_string(),
            room_id: "room-1".to_string(),
            timestamp: 123,
            received_at: 124,
            kind: EventKind::Chat {
                user: User {
                    id: "user-1".to_string(),
                    nickname: "小舟".to_string(),
                    fans_club: Some(douyin_live_sdk::events::FansClub {
                        name: "舟舟团".to_string(),
                        level: 8,
                        status: 1,
                        anchor_id: "anchor".to_string(),
                    }),
                    ..User::default()
                },
                content: "[笑脸] 排队 晴天".to_string(),
                sticker: false,
                emoji_id: None,
                event_time_ms: Some(125),
            },
        };
        let input = from_event(&event).expect("chat event should map");
        assert_eq!(input.nick.as_deref(), Some("小舟"));
        assert_eq!(input.text, "排队 晴天");
        assert_eq!(input.source, SOURCE);
        assert_eq!(input.ts, Some(125));
        assert_eq!(input.badge.as_ref().map(|badge| badge.level), Some(8.0));
    }

    #[test]
    fn ignores_non_chat_events() {
        let event = EventEnvelope {
            id: "evt-2".to_string(),
            room_id: "room-1".to_string(),
            timestamp: 123,
            received_at: 124,
            kind: EventKind::Unknown {
                method: "x".to_string(),
                payload_len: 0,
            },
        };
        assert!(from_event(&event).is_none());
    }
}
