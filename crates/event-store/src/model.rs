use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use zhouzhou_domain::{State, StoredEvent};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    Active,
    Ended,
    Archived,
}

impl SessionStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Ended => "ended",
            Self::Archived => "archived",
        }
    }
}

impl fmt::Display for SessionStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for SessionStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "active" => Ok(Self::Active),
            "ended" => Ok(Self::Ended),
            "archived" => Ok(Self::Archived),
            other => Err(format!("unknown session status: {other}")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub status: SessionStatus,
    pub archived_at: Option<i64>,
    pub restored_from: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionEvent {
    pub session_id: String,
    pub event: StoredEvent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotRecord {
    pub id: i64,
    pub session_id: String,
    pub last_seq: i64,
    pub state: State,
    pub created_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SchemaMigration {
    pub version: i64,
    pub name: String,
    pub applied_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionCounts {
    pub event_count: u64,
    pub last_event_seq: i64,
    pub snapshot_count: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntegrityReport {
    pub integrity_messages: Vec<String>,
    pub foreign_key_messages: Vec<String>,
}

impl IntegrityReport {
    pub fn is_ok(&self) -> bool {
        self.integrity_messages
            .iter()
            .all(|message| message == "ok")
            && self.foreign_key_messages.is_empty()
            && !self.integrity_messages.is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackupReport {
    pub path: std::path::PathBuf,
    pub bytes: u64,
    pub integrity: IntegrityReport,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionBundle {
    pub session: SessionRecord,
    pub events: Vec<StoredEvent>,
    pub latest_snapshot: Option<SnapshotRecord>,
}
