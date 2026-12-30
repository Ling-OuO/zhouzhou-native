use serde_json::{Map, Value};
use thiserror::Error;
use zhouzhou_danmaku_interface::{
    ChatPayload, ConnectionState, ContractError, DanmakuEvent, EventBody, FansClub, Platform, User,
};
use zhouzhou_domain::{js, Badge, DanmakuInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebhookIgnoreReason {
    NonChat,
    EmptyContent,
}

impl WebhookIgnoreReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NonChat => "non-chat",
            Self::EmptyContent => "empty-content",
        }
    }
}

impl std::fmt::Display for WebhookIgnoreReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum WebhookNormalizeError {
    #[error("ignored webhook: {0}")]
    Ignored(WebhookIgnoreReason),
    #[error("receivedAt must be a positive Unix millisecond timestamp, got {0}")]
    InvalidReceivedAt(i64),
    #[error(transparent)]
    Contract(#[from] ContractError),
}

fn is_js_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// Matches ECMAScript `String.prototype.trim` whitespace rather than Rust's
/// slightly different Unicode `White_Space` set.
pub fn js_trim(value: &str) -> &str {
    value.trim_matches(is_js_whitespace)
}

fn has_non_whitespace(value: &str) -> bool {
    !js_trim(value).is_empty()
}

pub(crate) fn js_value_string(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => {
            if let Some(integer) = number.as_i64() {
                integer.to_string()
            } else if let Some(unsigned) = number.as_u64() {
                unsigned.to_string()
            } else {
                number.to_string()
            }
        }
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| js_value_string(Some(item)))
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_string(),
    }
}

/// Emulates `text.replace(/\[[^\]]{1,12}\]/g, "")`, where JavaScript counts
/// UTF-16 code units rather than Unicode scalar values.
pub fn strip_emoji_placeholders(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let character = text[index..]
            .chars()
            .next()
            .expect("index always points to a character boundary");
        if character == '[' {
            let mut cursor = index + character.len_utf8();
            let mut units = 0usize;
            let mut closing = None;
            while cursor < text.len() {
                let candidate = text[cursor..]
                    .chars()
                    .next()
                    .expect("cursor always points to a character boundary");
                if candidate == ']' {
                    if (1..=12).contains(&units) {
                        closing = Some(cursor);
                    }
                    break;
                }
                units += candidate.len_utf16();
                if units > 12 {
                    break;
                }
                cursor += candidate.len_utf8();
            }
            if let Some(end) = closing {
                index = end + ']'.len_utf8();
                continue;
            }
        }
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn scalar_id(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if has_non_whitespace(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn positive_timestamp(value: Option<&Value>) -> Option<i64> {
    let number = value?.as_number()?;
    if let Some(integer) = number.as_i64() {
        return (integer >= 1).then_some(integer);
    }
    if let Some(integer) = number.as_u64() {
        return i64::try_from(integer).ok().filter(|value| *value >= 1);
    }
    let float = number.as_f64()?;
    if float.is_finite() && float.fract() == 0.0 && float >= 1.0 && float <= i64::MAX as f64 {
        Some(float as i64)
    } else {
        None
    }
}

fn integer_u32(value: Option<&Value>, minimum: u32) -> Option<u32> {
    let number = value?.as_number()?;
    if let Some(integer) = number.as_u64() {
        if integer >= u64::from(minimum) && integer <= u64::from(u32::MAX) {
            return Some(integer as u32);
        }
        return None;
    }
    if let Some(integer) = number.as_i64() {
        if integer >= i64::from(minimum) && integer <= i64::from(u32::MAX) {
            return Some(integer as u32);
        }
        return None;
    }
    let float = number.as_f64()?;
    if float.is_finite()
        && float.fract() == 0.0
        && float >= f64::from(minimum)
        && float <= f64::from(u32::MAX)
    {
        Some(float as u32)
    } else {
        None
    }
}

fn non_blank_string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if has_non_whitespace(text) => Some(text.clone()),
        _ => None,
    }
}

fn map_fans_club(value: Option<&Value>) -> Option<FansClub> {
    let object = value?.as_object()?;
    Some(FansClub {
        name: non_blank_string(object.get("name")),
        level: integer_u32(object.get("level"), 1),
        anchor_id: non_blank_string(object.get("anchorId")),
        status: integer_u32(object.get("status"), 0),
    })
}

fn map_user(value: Option<&Value>) -> User {
    let Some(object) = value.and_then(Value::as_object) else {
        return User::unknown();
    };
    User {
        user_id: scalar_id(object.get("id")),
        nickname: non_blank_string(object.get("nickname")),
        fans_club: map_fans_club(object.get("fansClub")),
    }
}

fn map_platform(object: &Map<String, Value>) -> Platform {
    match object.get("platform") {
        Some(Value::String(platform)) if has_non_whitespace(platform) => {
            Platform::new(platform.clone())
        }
        _ => Platform::douyin(),
    }
}

fn fallback_room(fallback_room_id: Option<&str>) -> Option<String> {
    fallback_room_id
        .filter(|room| has_non_whitespace(room))
        .map(str::to_string)
}

/// Maps a legacy DyHub webhook JSON value to the unified event contract.
///
/// Non-object bodies, non-`chat` events and chats whose content becomes empty
/// after placeholder removal/trimming are classified as ignored. Valid chats
/// retain the legacy null/missing-field behavior by filling unknown user
/// fields with `null`, falling back to `received_at` for invalid timestamps
/// and optionally falling back to the configured anchor room ID.
pub fn normalize_webhook_chat(
    body: &Value,
    fallback_room_id: Option<&str>,
    received_at: i64,
    connection_state: ConnectionState,
) -> Result<DanmakuEvent, WebhookNormalizeError> {
    if received_at < 1 {
        return Err(WebhookNormalizeError::InvalidReceivedAt(received_at));
    }
    let Some(object) = body.as_object() else {
        return Err(WebhookNormalizeError::Ignored(WebhookIgnoreReason::NonChat));
    };
    if object.get("type").and_then(Value::as_str) != Some("chat") {
        return Err(WebhookNormalizeError::Ignored(WebhookIgnoreReason::NonChat));
    }
    let raw_content = object
        .get("data")
        .and_then(Value::as_object)
        .and_then(|data| data.get("content"));
    let cleaned = strip_emoji_placeholders(&js_value_string(raw_content));
    let content = js_trim(&cleaned);
    if content.is_empty() {
        return Err(WebhookNormalizeError::Ignored(
            WebhookIgnoreReason::EmptyContent,
        ));
    }

    let room_id = scalar_id(object.get("roomId")).or_else(|| fallback_room(fallback_room_id));
    let message_id = scalar_id(object.get("id"));
    let timestamp = positive_timestamp(object.get("ts")).unwrap_or(received_at);
    let user = map_user(object.get("user"));
    let event = DanmakuEvent::new(
        map_platform(object),
        room_id,
        message_id,
        timestamp,
        received_at,
        connection_state,
        Some(user),
        EventBody::Chat(ChatPayload {
            content: content.to_string(),
        }),
    )?;
    Ok(event)
}

/// Projects a unified chat event back into the legacy domain input consumed by
/// `DanmakuRouter`. Non-chat events never enter command parsing.
pub fn to_domain_input(
    event: &DanmakuEvent,
    fallback_room_id: Option<&str>,
) -> Option<DanmakuInput> {
    let EventBody::Chat(payload) = &event.body else {
        return None;
    };
    let nickname = event
        .user
        .as_ref()
        .and_then(|user| user.nickname.as_deref())
        .unwrap_or("");
    let badge = event
        .user
        .as_ref()
        .and_then(|user| user.fans_club.as_ref())
        .and_then(|fans_club| {
            fans_club.level.map(|level| Badge {
                name: fans_club.name.clone().unwrap_or_default(),
                level: f64::from(level),
            })
        });
    let room_id = event
        .room_id
        .clone()
        .or_else(|| fallback_room(fallback_room_id))
        .unwrap_or_default();

    Some(DanmakuInput {
        nick: Some(js::slice_utf16(nickname, 40)),
        badge,
        text: payload.content.clone(),
        ts: Some(event.timestamp),
        source: crate::DYHUB_SOURCE.to_string(),
        room_id: Some(Value::String(room_id)),
    })
}
