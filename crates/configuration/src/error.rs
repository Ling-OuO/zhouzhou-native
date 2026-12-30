use std::fmt;
use std::io;
use std::path::PathBuf;

use thiserror::Error;

use crate::migration::MigrationMarker;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataFileKind {
    Settings,
    DefaultSettings,
    Library,
    LibraryLog,
    SessionLog,
    DismissedMarker,
    MigrationMarker,
    BackupManifest,
}

impl fmt::Display for DataFileKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Settings => "settings file",
            Self::DefaultSettings => "default settings file",
            Self::Library => "library file",
            Self::LibraryLog => "library log",
            Self::SessionLog => "session log",
            Self::DismissedMarker => "dismissed-session marker",
            Self::MigrationMarker => "migration marker",
            Self::BackupManifest => "backup manifest",
        })
    }
}

#[derive(Debug, Error)]
pub enum ConfigurationError {
    #[error("raw data directory not found from {0}")]
    RawDataNotFound(PathBuf),

    #[error("raw settings file is missing: {0}")]
    MissingSettings(PathBuf),

    #[error("invalid {kind} at {path}{}: {source}", self.line_suffix())]
    InvalidJson {
        kind: DataFileKind,
        path: PathBuf,
        line: Option<usize>,
        #[source]
        source: serde_json::Error,
    },

    #[error("invalid {kind} at {path}{}: {message}", self.line_suffix())]
    InvalidData {
        kind: DataFileKind,
        path: PathBuf,
        line: Option<usize>,
        message: String,
    },

    #[error("I/O error while {action} {path}: {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("migration target is inside the raw data directory: {target}")]
    TargetInsideSource { target: PathBuf },

    #[error("raw data directory is inside the migration target: {raw}")]
    SourceInsideTarget { raw: PathBuf },

    #[error("migration target already contains data without a migration marker: {0}")]
    TargetNotEmpty(PathBuf),

    #[error("migration target is not a directory: {0}")]
    TargetNotDirectory(PathBuf),

    #[error("migration target contains a migration for a different source or version: {0}")]
    MigrationMarkerMismatch(PathBuf),

    #[error("raw data changed after the existing migration: {0}")]
    SourceChangedSinceMigration(PathBuf),

    #[error("raw data changed while the migration was being copied: {0}")]
    SourceChangedDuringMigration(PathBuf),

    #[error("invalid migration marker at {path}: {message}")]
    InvalidMigrationMarker { path: PathBuf, message: String },

    #[error("source data has already been migrated")]
    AlreadyMigrated(Box<MigrationMarker>),

    #[error("invalid migration options: {0}")]
    InvalidMigrationOptions(String),

    #[error("raw data contains a path reserved by the native application: {0}")]
    ReservedPath(PathBuf),

    #[error("unsupported filesystem entry in raw data (expected file or directory): {0}")]
    UnsupportedEntry(PathBuf),

    #[error("settings document must be a JSON object")]
    SettingsNotObject,

    #[error("library document must be a JSON object with a 'songs' array of objects")]
    InvalidLibraryShape,

    #[error("migration staging directory already exists: {0}")]
    StagingExists(PathBuf),

    #[error("failed to finalize migration atomically: {message}")]
    FinalizeMigration { message: String },

    #[error("JSON serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

impl ConfigurationError {
    pub fn line_suffix(&self) -> String {
        match self {
            Self::InvalidJson {
                line: Some(line), ..
            }
            | Self::InvalidData {
                line: Some(line), ..
            } => format!(" line {line}"),
            _ => String::new(),
        }
    }
}
