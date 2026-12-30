use std::fmt;

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use thiserror::Error;

pub const SCHEMA_VERSION_V1: &str = "1.0";
pub const PLATFORM_DOUYIN: &str = "douyin";

pub mod event_types {
    pub const CHAT: &str = "chat";
    pub const USER: &str = "user";
    pub const FANS_CLUB: &str = "fans_club";
    pub const LIVE_STARTED: &str = "live_started";
    pub const LIVE_ENDED: &str = "live_ended";
    pub const ROOM_STATUS: &str = "room_status";
    pub const CONNECTION_STATUS: &str = "connection_status";
    pub const GIFT: &str = "gift";
    pub const FOLLOW: &str = "follow";
    pub const LIKE: &str = "like";
    pub const ENTER: &str = "enter";
    pub const ROOM_STATS: &str = "room_stats";
}

const ENVELOPE_FIELDS: [&str; 10] = [
    "schemaVersion",
    "platform",
    "roomId",
    "messageId",
    "timestamp",
    "receivedAt",
    "type",
    "connectionState",
    "user",
    "payload",
];

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ContractError {
    #[error("missing required field `{field}`")]
    MissingField { field: String },
    #[error("invalid field `{field}`: {message}")]
    InvalidField { field: String, message: String },
    #[error("unsupported schema version `{0}`")]
    UnsupportedSchemaVersion(String),
}

impl ContractError {
    fn invalid(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::InvalidField {
            field: field.into(),
            message: message.into(),
        }
    }
}

fn non_blank(value: &str) -> bool {
    value.chars().any(|character| !character.is_whitespace())
}

fn validate_optional_non_blank(field: &str, value: Option<&str>) -> Result<(), ContractError> {
    if let Some(value) = value {
        if !non_blank(value) {
            return Err(ContractError::invalid(
                field,
                "must contain a non-whitespace character",
            ));
        }
    }
    Ok(())
}

fn validate_schema_version(version: &str) -> Result<(), ContractError> {
    let Some(rest) = version.strip_prefix("1.") else {
        return Err(ContractError::UnsupportedSchemaVersion(version.to_string()));
    };
    if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ContractError::UnsupportedSchemaVersion(version.to_string()));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Platform(String);

impl Platform {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn douyin() -> Self {
        Self(PLATFORM_DOUYIN.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<&str> for Platform {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for Platform {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl AsRef<str> for Platform {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    RoomOffline,
    Reconnecting,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectorLifecycle {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserAction {
    Enter,
    Leave,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FansClubAction {
    Join,
    LevelUp,
    LevelDown,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FansClub {
    pub name: Option<String>,
    pub level: Option<u32>,
    pub anchor_id: Option<String>,
    pub status: Option<u32>,
}

impl FansClub {
    pub fn validate(&self) -> Result<(), ContractError> {
        validate_optional_non_blank("user.fansClub.name", self.name.as_deref())?;
        if self.level == Some(0) {
            return Err(ContractError::invalid(
                "user.fansClub.level",
                "must be greater than or equal to 1",
            ));
        }
        validate_optional_non_blank("user.fansClub.anchorId", self.anchor_id.as_deref())
    }
}

impl<'de> Deserialize<'de> for FansClub {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| de::Error::custom("fansClub must be an object or null"))?;
        for field in ["name", "level", "anchorId", "status"] {
            if !object.contains_key(field) {
                return Err(de::Error::custom(format!(
                    "missing required field `user.fansClub.{field}`"
                )));
            }
        }
        let name: Option<String> =
            serde_json::from_value(object["name"].clone()).map_err(de::Error::custom)?;
        let level: Option<u32> =
            serde_json::from_value(object["level"].clone()).map_err(de::Error::custom)?;
        let anchor_id: Option<String> =
            serde_json::from_value(object["anchorId"].clone()).map_err(de::Error::custom)?;
        let status: Option<u32> =
            serde_json::from_value(object["status"].clone()).map_err(de::Error::custom)?;
        let fans_club = Self {
            name,
            level,
            anchor_id,
            status,
        };
        fans_club.validate().map_err(de::Error::custom)?;
        Ok(fans_club)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub user_id: Option<String>,
    pub nickname: Option<String>,
    pub fans_club: Option<FansClub>,
}

impl User {
    pub fn unknown() -> Self {
        Self {
            user_id: None,
            nickname: None,
            fans_club: None,
        }
    }

    pub fn validate(&self) -> Result<(), ContractError> {
        validate_optional_non_blank("user.userId", self.user_id.as_deref())?;
        validate_optional_non_blank("user.nickname", self.nickname.as_deref())?;
        if let Some(fans_club) = &self.fans_club {
            fans_club.validate()?;
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for User {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| de::Error::custom("user must be an object or null"))?;
        for field in ["userId", "nickname", "fansClub"] {
            if !object.contains_key(field) {
                return Err(de::Error::custom(format!(
                    "missing required field `user.{field}`"
                )));
            }
        }
        let user_id: Option<String> =
            serde_json::from_value(object["userId"].clone()).map_err(de::Error::custom)?;
        let nickname: Option<String> =
            serde_json::from_value(object["nickname"].clone()).map_err(de::Error::custom)?;
        let fans_club = if object["fansClub"].is_null() {
            None
        } else {
            Some(serde_json::from_value(object["fansClub"].clone()).map_err(de::Error::custom)?)
        };
        let user = Self {
            user_id,
            nickname,
            fans_club,
        };
        user.validate().map_err(de::Error::custom)?;
        Ok(user)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPayload {
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserEventPayload {
    pub action: UserAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FansClubPayload {
    pub action: FansClubAction,
    pub level: Option<u32>,
    pub anchor_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStartedPayload {
    pub started_at: i64,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveEndedPayload {
    pub ended_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomStatusPayload {
    pub live: bool,
    pub started_at: Option<i64>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionStatusPayload {
    pub previous: Option<ConnectionState>,
    pub reason: Option<String>,
    pub retry_in_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GiftPayload {
    pub gift_id: Option<String>,
    pub gift_name: Option<String>,
    pub count: u64,
    pub diamond: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowPayload {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LikePayload {
    pub count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnterPayload {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomStatsPayload {
    pub viewer_count: Option<u64>,
    pub like_count: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventBody {
    Chat(ChatPayload),
    User(UserEventPayload),
    FansClub(FansClubPayload),
    LiveStarted(LiveStartedPayload),
    LiveEnded(LiveEndedPayload),
    RoomStatus(RoomStatusPayload),
    ConnectionStatus(ConnectionStatusPayload),
    Gift(GiftPayload),
    Follow(FollowPayload),
    Like(LikePayload),
    Enter(EnterPayload),
    RoomStats(RoomStatsPayload),
    Unknown {
        event_type: String,
        payload: Map<String, Value>,
    },
}

impl EventBody {
    pub fn event_type(&self) -> &str {
        match self {
            Self::Chat(_) => event_types::CHAT,
            Self::User(_) => event_types::USER,
            Self::FansClub(_) => event_types::FANS_CLUB,
            Self::LiveStarted(_) => event_types::LIVE_STARTED,
            Self::LiveEnded(_) => event_types::LIVE_ENDED,
            Self::RoomStatus(_) => event_types::ROOM_STATUS,
            Self::ConnectionStatus(_) => event_types::CONNECTION_STATUS,
            Self::Gift(_) => event_types::GIFT,
            Self::Follow(_) => event_types::FOLLOW,
            Self::Like(_) => event_types::LIKE,
            Self::Enter(_) => event_types::ENTER,
            Self::RoomStats(_) => event_types::ROOM_STATS,
            Self::Unknown { event_type, .. } => event_type,
        }
    }

    pub fn requires_user(&self) -> Option<bool> {
        match self {
            Self::Chat(_)
            | Self::User(_)
            | Self::FansClub(_)
            | Self::Gift(_)
            | Self::Follow(_)
            | Self::Like(_)
            | Self::Enter(_) => Some(true),
            Self::LiveStarted(_)
            | Self::LiveEnded(_)
            | Self::RoomStatus(_)
            | Self::ConnectionStatus(_)
            | Self::RoomStats(_) => Some(false),
            Self::Unknown { .. } => None,
        }
    }

    fn from_wire(event_type: String, payload: Value) -> Result<Self, ContractError> {
        if !non_blank(&event_type) {
            return Err(ContractError::invalid(
                "type",
                "must contain a non-whitespace character",
            ));
        }
        if !payload.is_object() {
            return Err(ContractError::invalid("payload", "must be an object"));
        }

        let body = match event_type.as_str() {
            event_types::CHAT => Self::Chat(parse_payload(&event_type, &payload, &["content"])?),
            event_types::USER => Self::User(parse_payload(&event_type, &payload, &["action"])?),
            event_types::FANS_CLUB => Self::FansClub(parse_payload(
                &event_type,
                &payload,
                &["action", "level", "anchorId"],
            )?),
            event_types::LIVE_STARTED => Self::LiveStarted(parse_payload(
                &event_type,
                &payload,
                &["startedAt", "title"],
            )?),
            event_types::LIVE_ENDED => {
                Self::LiveEnded(parse_payload(&event_type, &payload, &["endedAt"])?)
            }
            event_types::ROOM_STATUS => Self::RoomStatus(parse_payload(
                &event_type,
                &payload,
                &["live", "startedAt", "title"],
            )?),
            event_types::CONNECTION_STATUS => Self::ConnectionStatus(parse_payload(
                &event_type,
                &payload,
                &["previous", "reason", "retryInMs"],
            )?),
            event_types::GIFT => Self::Gift(parse_payload(
                &event_type,
                &payload,
                &["giftId", "giftName", "count", "diamond"],
            )?),
            event_types::FOLLOW => Self::Follow(parse_payload(&event_type, &payload, &[])?),
            event_types::LIKE => Self::Like(parse_payload(&event_type, &payload, &["count"])?),
            event_types::ENTER => Self::Enter(parse_payload(&event_type, &payload, &[])?),
            event_types::ROOM_STATS => Self::RoomStats(parse_payload(
                &event_type,
                &payload,
                &["viewerCount", "likeCount"],
            )?),
            _ => Self::Unknown {
                event_type,
                payload: payload.as_object().cloned().unwrap_or_default(),
            },
        };
        Ok(body)
    }
}

fn parse_payload<T>(
    event_type: &str,
    payload: &Value,
    required_keys: &[&str],
) -> Result<T, ContractError>
where
    T: for<'de> Deserialize<'de>,
{
    let object = payload
        .as_object()
        .ok_or_else(|| ContractError::invalid("payload", "must be an object"))?;
    for key in required_keys {
        if !object.contains_key(*key) {
            return Err(ContractError::MissingField {
                field: format!("payload.{key}"),
            });
        }
    }
    serde_json::from_value(payload.clone()).map_err(|error| {
        ContractError::invalid(
            "payload",
            format!("invalid payload for `{event_type}`: {error}"),
        )
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct DanmakuEvent {
    pub schema_version: String,
    pub platform: Platform,
    pub room_id: Option<String>,
    pub message_id: Option<String>,
    pub timestamp: i64,
    pub received_at: i64,
    pub connection_state: ConnectionState,
    pub user: Option<User>,
    pub body: EventBody,
}

impl DanmakuEvent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        platform: Platform,
        room_id: Option<String>,
        message_id: Option<String>,
        timestamp: i64,
        received_at: i64,
        connection_state: ConnectionState,
        user: Option<User>,
        body: EventBody,
    ) -> Result<Self, ContractError> {
        let event = Self {
            schema_version: SCHEMA_VERSION_V1.to_string(),
            platform,
            room_id,
            message_id,
            timestamp,
            received_at,
            connection_state,
            user,
            body,
        };
        event.validate()?;
        Ok(event)
    }

    pub fn event_type(&self) -> &str {
        self.body.event_type()
    }

    pub fn validate(&self) -> Result<(), ContractError> {
        validate_schema_version(&self.schema_version)?;
        if !non_blank(self.platform.as_str()) {
            return Err(ContractError::invalid(
                "platform",
                "must contain a non-whitespace character",
            ));
        }
        validate_optional_non_blank("roomId", self.room_id.as_deref())?;
        validate_optional_non_blank("messageId", self.message_id.as_deref())?;
        if self.timestamp < 1 {
            return Err(ContractError::invalid(
                "timestamp",
                "must be greater than or equal to 1",
            ));
        }
        if self.received_at < 1 {
            return Err(ContractError::invalid(
                "receivedAt",
                "must be greater than or equal to 1",
            ));
        }
        if !non_blank(self.event_type()) {
            return Err(ContractError::invalid(
                "type",
                "must contain a non-whitespace character",
            ));
        }
        if let Some(user) = &self.user {
            user.validate()?;
        }

        match self.body.requires_user() {
            Some(true) if self.user.is_none() => {
                return Err(ContractError::invalid(
                    "user",
                    format!(
                        "event type `{}` requires a non-null user",
                        self.event_type()
                    ),
                ));
            }
            Some(false) if self.user.is_some() => {
                return Err(ContractError::invalid(
                    "user",
                    format!(
                        "system event type `{}` requires user=null",
                        self.event_type()
                    ),
                ));
            }
            _ => {}
        }

        match &self.body {
            EventBody::Chat(payload) => {
                if !non_blank(&payload.content) {
                    return Err(ContractError::invalid(
                        "payload.content",
                        "must contain a non-whitespace character",
                    ));
                }
            }
            EventBody::User(_) | EventBody::Follow(_) | EventBody::Enter(_) => {}
            EventBody::FansClub(payload) => {
                if payload.level == Some(0) {
                    return Err(ContractError::invalid(
                        "payload.level",
                        "must be greater than or equal to 1",
                    ));
                }
                validate_optional_non_blank("payload.anchorId", payload.anchor_id.as_deref())?;
            }
            EventBody::LiveStarted(payload) => {
                if payload.started_at < 1 {
                    return Err(ContractError::invalid(
                        "payload.startedAt",
                        "must be greater than or equal to 1",
                    ));
                }
                validate_optional_non_blank("payload.title", payload.title.as_deref())?;
            }
            EventBody::LiveEnded(payload) => {
                if payload.ended_at < 1 {
                    return Err(ContractError::invalid(
                        "payload.endedAt",
                        "must be greater than or equal to 1",
                    ));
                }
            }
            EventBody::RoomStatus(payload) => {
                if payload.started_at.is_some_and(|value| value < 1) {
                    return Err(ContractError::invalid(
                        "payload.startedAt",
                        "must be greater than or equal to 1",
                    ));
                }
                validate_optional_non_blank("payload.title", payload.title.as_deref())?;
            }
            EventBody::ConnectionStatus(payload) => {
                validate_optional_non_blank("payload.reason", payload.reason.as_deref())?;
            }
            EventBody::Gift(payload) => {
                validate_optional_non_blank("payload.giftId", payload.gift_id.as_deref())?;
                validate_optional_non_blank("payload.giftName", payload.gift_name.as_deref())?;
                if payload.count < 1 {
                    return Err(ContractError::invalid(
                        "payload.count",
                        "must be greater than or equal to 1",
                    ));
                }
            }
            EventBody::Like(payload) => {
                if payload.count < 1 {
                    return Err(ContractError::invalid(
                        "payload.count",
                        "must be greater than or equal to 1",
                    ));
                }
            }
            EventBody::RoomStats(_) => {}
            EventBody::Unknown { .. } => {}
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for DanmakuEvent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| de::Error::custom("danmaku event must be a JSON object"))?;
        for field in ENVELOPE_FIELDS {
            if !object.contains_key(field) {
                return Err(de::Error::custom(format!(
                    "missing required field `{field}`"
                )));
            }
        }

        let schema_version: String =
            serde_json::from_value(object["schemaVersion"].clone()).map_err(de::Error::custom)?;
        let platform: Platform =
            serde_json::from_value(object["platform"].clone()).map_err(de::Error::custom)?;
        let room_id: Option<String> =
            serde_json::from_value(object["roomId"].clone()).map_err(de::Error::custom)?;
        let message_id: Option<String> =
            serde_json::from_value(object["messageId"].clone()).map_err(de::Error::custom)?;
        let timestamp: i64 =
            serde_json::from_value(object["timestamp"].clone()).map_err(de::Error::custom)?;
        let received_at: i64 =
            serde_json::from_value(object["receivedAt"].clone()).map_err(de::Error::custom)?;
        let connection_state: ConnectionState =
            serde_json::from_value(object["connectionState"].clone()).map_err(de::Error::custom)?;
        let event_type: String =
            serde_json::from_value(object["type"].clone()).map_err(de::Error::custom)?;
        let user = if object["user"].is_null() {
            None
        } else {
            Some(serde_json::from_value(object["user"].clone()).map_err(de::Error::custom)?)
        };
        let body = EventBody::from_wire(event_type, object["payload"].clone())
            .map_err(de::Error::custom)?;

        let event = Self {
            schema_version,
            platform,
            room_id,
            message_id,
            timestamp,
            received_at,
            connection_state,
            user,
            body,
        };
        event.validate().map_err(de::Error::custom)?;
        Ok(event)
    }
}

impl Serialize for DanmakuEvent {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut object = Map::new();
        object.insert(
            "schemaVersion".to_string(),
            Value::String(self.schema_version.clone()),
        );
        object.insert(
            "platform".to_string(),
            Value::String(self.platform.as_str().to_string()),
        );
        object.insert(
            "roomId".to_string(),
            self.room_id
                .as_ref()
                .map_or(Value::Null, |value| Value::String(value.clone())),
        );
        object.insert(
            "messageId".to_string(),
            self.message_id
                .as_ref()
                .map_or(Value::Null, |value| Value::String(value.clone())),
        );
        object.insert("timestamp".to_string(), Value::from(self.timestamp));
        object.insert("receivedAt".to_string(), Value::from(self.received_at));
        object.insert(
            "type".to_string(),
            Value::String(self.event_type().to_string()),
        );
        object.insert(
            "connectionState".to_string(),
            serde_json::to_value(self.connection_state).map_err(serde::ser::Error::custom)?,
        );
        object.insert(
            "user".to_string(),
            match &self.user {
                Some(user) => serde_json::to_value(user).map_err(serde::ser::Error::custom)?,
                None => Value::Null,
            },
        );
        let payload = match &self.body {
            EventBody::Chat(payload) => serde_json::to_value(payload),
            EventBody::User(payload) => serde_json::to_value(payload),
            EventBody::FansClub(payload) => serde_json::to_value(payload),
            EventBody::LiveStarted(payload) => serde_json::to_value(payload),
            EventBody::LiveEnded(payload) => serde_json::to_value(payload),
            EventBody::RoomStatus(payload) => serde_json::to_value(payload),
            EventBody::ConnectionStatus(payload) => serde_json::to_value(payload),
            EventBody::Gift(payload) => serde_json::to_value(payload),
            EventBody::Follow(payload) => serde_json::to_value(payload),
            EventBody::Like(payload) => serde_json::to_value(payload),
            EventBody::Enter(payload) => serde_json::to_value(payload),
            EventBody::RoomStats(payload) => serde_json::to_value(payload),
            EventBody::Unknown { payload, .. } => Ok(Value::Object(payload.clone())),
        }
        .map_err(serde::ser::Error::custom)?;
        object.insert("payload".to_string(), payload);
        object.serialize(serializer)
    }
}
