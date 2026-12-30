//! SQLite-backed persistence for event sourcing, snapshots, sessions, and config.
//!
//! File databases use WAL mode with `synchronous=FULL` and foreign keys
//! enabled. All multi-row mutations run in explicit SQLite transactions.

mod error;
mod model;
mod repository;
mod schema;

pub use error::EventStoreError;
pub use model::{
    BackupReport, IntegrityReport, SchemaMigration, SessionBundle, SessionCounts, SessionEvent,
    SessionRecord, SessionStatus, SnapshotRecord,
};
pub use repository::{EventStore, OpenMode};
pub use rusqlite;
pub use schema::LATEST_SCHEMA_VERSION;
