use std::io;
use std::path::PathBuf;

use rusqlite::ErrorCode;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EventStoreError {
    #[error("SQLite error while {operation} at {path}: {source}")]
    Sqlite {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },

    #[error("database is corrupt at {path}: {source}")]
    DatabaseCorrupt {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },

    #[error("database is read-only at {path}: {source}")]
    ReadOnly {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },

    #[error("disk is full while writing database {path}: {source}")]
    DiskFull {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },

    #[error("I/O error while {action} {path}: {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("unsupported schema version {found}; this build supports up to {supported}")]
    UnsupportedSchemaVersion { found: i64, supported: i64 },

    #[error("invalid schema migration history: {message}")]
    InvalidSchemaHistory { message: String },

    #[error("session already exists: {0}")]
    SessionAlreadyExists(String),

    #[error("session not found: {0}")]
    SessionNotFound(String),

    #[error("session {id} cannot perform '{action}' from status {status}")]
    InvalidSessionTransition {
        id: String,
        action: &'static str,
        status: String,
    },

    #[error("duplicate event sequence {seq} in session {session_id}")]
    DuplicateEvent { session_id: String, seq: i64 },

    #[error("invalid event for session {session_id}: {message}")]
    InvalidEvent { session_id: String, message: String },

    #[error("corrupt event at sequence {seq} in session {session_id}: {source}")]
    CorruptEvent {
        session_id: String,
        seq: i64,
        #[source]
        source: serde_json::Error,
    },

    #[error("event payload is not valid JSON: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error(
        "snapshot {snapshot_id} in session {session_id} contains invalid state JSON: {source}"
    )]
    CorruptSnapshot {
        snapshot_id: i64,
        session_id: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("stored {kind} document is not valid JSON: {source}")]
    CorruptDocument {
        kind: &'static str,
        #[source]
        source: serde_json::Error,
    },

    #[error("settings document must be a JSON object")]
    InvalidSettingsShape,

    #[error("library document must be a JSON object with a 'songs' array of objects")]
    InvalidLibraryShape,

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("backup destination already exists: {0}")]
    BackupDestinationExists(PathBuf),

    #[error("database integrity check failed: {messages:?}")]
    IntegrityCheckFailed { messages: Vec<String> },

    #[error("database backup failed: {message}")]
    BackupFailed { message: String },
}

impl EventStoreError {
    pub fn is_io(&self) -> bool {
        matches!(self, Self::Io { .. })
    }
}

pub(crate) fn is_unique_violation(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(details, _)
            if details.code == ErrorCode::ConstraintViolation
    )
}
