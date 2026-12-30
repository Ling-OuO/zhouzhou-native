//! Configuration documents, legacy data discovery, and read-only migration.
//!
//! The crate keeps legacy JSON objects as `serde_json::Value`-backed documents
//! so unknown fields in settings, layout, style, and library data survive a
//! round trip. Migration never writes to the source tree and publishes the
//! destination atomically after a verified backup and marker are complete.

mod error;
mod layout;
mod migration;
mod settings;
mod sha256;
mod store;

pub use error::{ConfigurationError, DataFileKind};
pub use layout::{detect_raw_data, RawDataDetector, RawDataLayout};
pub use migration::{
    inspect_migration, migrate_from_raw, migrate_from_raw_with_options, BackupManifest, FileDigest,
    MigrationMarker, MigrationOptions, MigrationReport, MigrationStatus, BACKUPS_DIRECTORY,
    MIGRATION_MARKER_FILE, MIGRATION_MARKER_VERSION,
};
pub use settings::{empty_library, validate_library, AppConfig, SettingsDocument};
pub use store::ConfigurationStore;
