use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::backup::Backup;
use rusqlite::{params, Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use zhouzhou_domain::{State, StoredEvent};

use crate::error::{is_unique_violation, EventStoreError};
use crate::model::{
    BackupReport, IntegrityReport, SchemaMigration, SessionBundle, SessionCounts, SessionEvent,
    SessionRecord, SessionStatus, SnapshotRecord,
};
use crate::schema::{
    applied_migrations, map_session_write_error, migrate, now_millis, session_exists,
    LATEST_SCHEMA_VERSION,
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenMode {
    ReadWrite,
    ReadOnly,
}

pub struct EventStore {
    path: PathBuf,
    mode: OpenMode,
    connection: Mutex<Connection>,
}

impl EventStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, EventStoreError> {
        let path = path.as_ref();
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).map_err(|source| EventStoreError::Io {
                action: "creating database directory",
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let connection = Connection::open(path)
            .map_err(|source| map_open_error(path, "opening database", source))?;
        let mut connection = connection;
        configure_write_connection(&connection, path)?;
        migrate(&mut connection).map_err(|error| map_context_error(path, error))?;
        Ok(Self {
            path: path.to_path_buf(),
            mode: OpenMode::ReadWrite,
            connection: Mutex::new(connection),
        })
    }

    pub fn open_in_memory() -> Result<Self, EventStoreError> {
        let connection = Connection::open_in_memory().map_err(|source| {
            map_open_error(Path::new(":memory:"), "opening in-memory database", source)
        })?;
        let mut connection = connection;
        configure_memory_connection(&connection)?;
        migrate(&mut connection)?;
        Ok(Self {
            path: PathBuf::from(":memory:"),
            mode: OpenMode::ReadWrite,
            connection: Mutex::new(connection),
        })
    }

    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self, EventStoreError> {
        let path = path.as_ref();
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(path, flags)
            .map_err(|source| map_open_error(path, "opening read-only database", source))?;
        configure_read_only_connection(&connection, path)?;
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|source| map_sqlite_error(path, "reading schema version", source))?;
        if version > LATEST_SCHEMA_VERSION {
            return Err(EventStoreError::UnsupportedSchemaVersion {
                found: version,
                supported: LATEST_SCHEMA_VERSION,
            });
        }
        if version < LATEST_SCHEMA_VERSION {
            return Err(EventStoreError::InvalidSchemaHistory {
                message: format!(
                    "read-only database schema version is {version}, expected {LATEST_SCHEMA_VERSION}"
                ),
            });
        }
        let migrations = applied_migrations(&connection)?;
        if migrations.is_empty() {
            return Err(EventStoreError::InvalidSchemaHistory {
                message: "database has no schema migration records".to_string(),
            });
        }
        Ok(Self {
            path: path.to_path_buf(),
            mode: OpenMode::ReadOnly,
            connection: Mutex::new(connection),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mode(&self) -> OpenMode {
        self.mode
    }

    pub fn schema_version(&self) -> Result<i64, EventStoreError> {
        let connection = self.lock()?;
        connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|source| self.sqlite_error("reading schema version", source))
    }

    pub fn applied_migrations(&self) -> Result<Vec<SchemaMigration>, EventStoreError> {
        let connection = self.lock()?;
        applied_migrations(&connection)
    }

    pub fn journal_mode(&self) -> Result<String, EventStoreError> {
        let connection = self.lock()?;
        connection
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .map_err(|source| self.sqlite_error("reading journal mode", source))
    }

    pub fn foreign_keys_enabled(&self) -> Result<bool, EventStoreError> {
        let connection = self.lock()?;
        let enabled: i64 = connection
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .map_err(|source| self.sqlite_error("reading foreign key setting", source))?;
        Ok(enabled == 1)
    }

    pub fn synchronous_level(&self) -> Result<i64, EventStoreError> {
        let connection = self.lock()?;
        connection
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .map_err(|source| self.sqlite_error("reading synchronous setting", source))
    }

    pub fn busy_timeout(&self) -> Result<Duration, EventStoreError> {
        let connection = self.lock()?;
        let timeout: i64 = connection
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .map_err(|source| self.sqlite_error("reading busy timeout", source))?;
        Ok(Duration::from_millis(timeout.max(0) as u64))
    }

    pub fn checkpoint(&self) -> Result<(), EventStoreError> {
        self.require_writable("checkpointing database")?;
        let connection = self.lock()?;
        connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .optional()
            .map_err(|source| self.sqlite_error("checkpointing WAL", source))?;
        Ok(())
    }

    pub fn create_session(
        &self,
        id: &str,
        created_at: i64,
    ) -> Result<SessionRecord, EventStoreError> {
        self.require_writable("creating session")?;
        validate_session_id(id)?;
        let connection = self.lock()?;
        connection
            .execute(
                "INSERT INTO sessions (
                    id, created_at, started_at, ended_at, status,
                    archived_at, restored_from, updated_at
                 ) VALUES (?1, ?2, NULL, NULL, 'active', NULL, NULL, ?2)",
                params![id, created_at],
            )
            .map_err(|source| map_session_write_error(source, id))?;
        read_session(&connection, id)?
            .ok_or_else(|| EventStoreError::SessionNotFound(id.to_string()))
    }

    pub fn start_session(
        &self,
        id: &str,
        started_at: i64,
    ) -> Result<SessionRecord, EventStoreError> {
        self.require_writable("starting session")?;
        let connection = self.lock()?;
        let session = require_session(&connection, id)?;
        if session.status != SessionStatus::Active || session.started_at.is_some() {
            return Err(EventStoreError::InvalidSessionTransition {
                id: id.to_string(),
                action: "start",
                status: session.status.to_string(),
            });
        }
        connection
            .execute(
                "UPDATE sessions SET started_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![id, started_at],
            )
            .map_err(|source| map_sqlite_error(&self.path, "starting session", source))?;
        require_session(&connection, id)
    }

    pub fn finish_session(
        &self,
        id: &str,
        ended_at: i64,
    ) -> Result<SessionRecord, EventStoreError> {
        self.require_writable("finishing session")?;
        let connection = self.lock()?;
        let session = require_session(&connection, id)?;
        if session.status != SessionStatus::Active {
            return Err(EventStoreError::InvalidSessionTransition {
                id: id.to_string(),
                action: "finish",
                status: session.status.to_string(),
            });
        }
        connection
            .execute(
                "UPDATE sessions
                    SET ended_at = ?2, status = 'ended', updated_at = ?2
                  WHERE id = ?1",
                params![id, ended_at],
            )
            .map_err(|source| map_sqlite_error(&self.path, "finishing session", source))?;
        require_session(&connection, id)
    }

    pub fn archive_session(
        &self,
        id: &str,
        archived_at: i64,
    ) -> Result<SessionRecord, EventStoreError> {
        self.require_writable("archiving session")?;
        let connection = self.lock()?;
        let session = require_session(&connection, id)?;
        if session.status == SessionStatus::Archived {
            return Err(EventStoreError::InvalidSessionTransition {
                id: id.to_string(),
                action: "archive",
                status: session.status.to_string(),
            });
        }
        connection
            .execute(
                "UPDATE sessions
                    SET status = 'archived', archived_at = ?2, updated_at = ?2
                  WHERE id = ?1",
                params![id, archived_at],
            )
            .map_err(|source| map_sqlite_error(&self.path, "archiving session", source))?;
        require_session(&connection, id)
    }

    pub fn restore_session(
        &self,
        from_session_id: &str,
        new_session_id: &str,
        restored_at: i64,
    ) -> Result<SessionRecord, EventStoreError> {
        self.require_writable("restoring session")?;
        validate_session_id(new_session_id)?;
        if from_session_id == new_session_id {
            return Err(EventStoreError::InvalidInput(
                "restored session id must differ from the source session id".to_string(),
            ));
        }

        let mut connection = self.lock()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|source| self.sqlite_error("starting session restore transaction", source))?;
        let source_session = require_session(&transaction, from_session_id)?;
        if session_exists(&transaction, new_session_id).map_err(|source| {
            map_sqlite_error(&self.path, "checking restored session id", source)
        })? {
            return Err(EventStoreError::SessionAlreadyExists(
                new_session_id.to_string(),
            ));
        }

        let mut restored = SessionRecord {
            id: new_session_id.to_string(),
            created_at: restored_at,
            started_at: source_session.started_at,
            ended_at: None,
            status: SessionStatus::Active,
            archived_at: None,
            restored_from: Some(from_session_id.to_string()),
            updated_at: restored_at,
        };
        transaction
            .execute(
                "INSERT INTO sessions (
                    id, created_at, started_at, ended_at, status,
                    archived_at, restored_from, updated_at
                 ) VALUES (?1, ?2, ?3, NULL, 'active', NULL, ?4, ?2)",
                params![
                    restored.id,
                    restored.created_at,
                    restored.started_at,
                    restored.restored_from,
                ],
            )
            .map_err(|source| map_session_write_error(source, &restored.id))?;

        let source_events = read_session_events(&transaction, from_session_id, &self.path)?;
        let next_seq = source_events
            .iter()
            .map(|event| event.seq)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| EventStoreError::InvalidInput("event sequence overflow".to_string()))?;
        for event in &source_events {
            insert_event(&transaction, new_session_id, event, &self.path)?;
        }
        let restore_event = StoredEvent {
            seq: next_seq,
            t: restored_at,
            kind: "session_restore".to_string(),
            p: serde_json::json!({ "fromSessionId": from_session_id }),
        };
        insert_event(&transaction, new_session_id, &restore_event, &self.path)?;

        transaction
            .execute(
                "UPDATE sessions
                    SET status = 'archived',
                        archived_at = COALESCE(archived_at, ?2),
                        updated_at = ?2
                  WHERE id = ?1",
                params![from_session_id, restored_at],
            )
            .map_err(|source| map_sqlite_error(&self.path, "archiving source session", source))?;

        restored = read_session(&transaction, new_session_id)?
            .ok_or_else(|| EventStoreError::SessionNotFound(new_session_id.to_string()))?;
        transaction
            .commit()
            .map_err(|source| map_sqlite_error(&self.path, "committing session restore", source))?;
        Ok(restored)
    }

    pub fn delete_session(&self, id: &str) -> Result<bool, EventStoreError> {
        self.require_writable("deleting session")?;
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|source| self.sqlite_error("starting session delete transaction", source))?;
        if !session_exists(&transaction, id).map_err(|source| {
            map_sqlite_error(&self.path, "checking session before delete", source)
        })? {
            return Ok(false);
        }
        transaction
            .execute(
                "UPDATE sessions SET restored_from = NULL WHERE restored_from = ?1",
                params![id],
            )
            .map_err(|source| {
                map_sqlite_error(&self.path, "clearing session restore references", source)
            })?;
        transaction
            .execute("DELETE FROM sessions WHERE id = ?1", params![id])
            .map_err(|source| map_sqlite_error(&self.path, "deleting session", source))?;
        transaction
            .commit()
            .map_err(|source| map_sqlite_error(&self.path, "committing session delete", source))?;
        Ok(true)
    }

    pub fn get_session(&self, id: &str) -> Result<Option<SessionRecord>, EventStoreError> {
        let connection = self.lock()?;
        read_session(&connection, id)
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionRecord>, EventStoreError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id, created_at, started_at, ended_at, status,
                        archived_at, restored_from, updated_at
                   FROM sessions
                  ORDER BY created_at DESC, id DESC",
            )
            .map_err(|source| self.sqlite_error("preparing session list query", source))?;
        let rows = statement
            .query_map([], map_session_row)
            .map_err(|source| self.sqlite_error("listing sessions", source))?;
        collect_rows(rows, &self.path, "reading session row")
    }

    pub fn latest_active_session(&self) -> Result<Option<SessionRecord>, EventStoreError> {
        let connection = self.lock()?;
        let session = connection
            .query_row(
                "SELECT id, created_at, started_at, ended_at, status,
                        archived_at, restored_from, updated_at
                   FROM sessions
                  WHERE status = 'active'
                  ORDER BY created_at DESC, id DESC
                  LIMIT 1",
                [],
                map_session_row,
            )
            .optional()
            .map_err(|source| self.sqlite_error("querying latest active session", source))?;
        Ok(session)
    }

    pub fn append_event(
        &self,
        session_id: &str,
        event: &StoredEvent,
    ) -> Result<(), EventStoreError> {
        self.append_events(session_id, std::slice::from_ref(event))
    }

    pub fn append_events(
        &self,
        session_id: &str,
        events: &[StoredEvent],
    ) -> Result<(), EventStoreError> {
        self.require_writable("appending events")?;
        validate_event_batch(session_id, events)?;
        if events.is_empty() {
            let connection = self.lock()?;
            require_session(&connection, session_id)?;
            return Ok(());
        }
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|source| self.sqlite_error("starting event transaction", source))?;
        require_session(&transaction, session_id)?;
        for event in events {
            insert_event(&transaction, session_id, event, &self.path)?;
        }
        transaction
            .commit()
            .map_err(|source| self.sqlite_error("committing event transaction", source))
    }

    pub fn events_for_session(
        &self,
        session_id: &str,
    ) -> Result<Vec<StoredEvent>, EventStoreError> {
        let connection = self.lock()?;
        read_session_events(&connection, session_id, &self.path)
    }

    pub fn all_events(&self) -> Result<Vec<SessionEvent>, EventStoreError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT session_id, seq, t, event_type, payload
                   FROM events
                  ORDER BY session_id ASC, seq ASC",
            )
            .map_err(|source| self.sqlite_error("preparing all-events query", source))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|source| self.sqlite_error("querying all events", source))?;
        let mut output = Vec::new();
        for row in rows {
            let (session_id, seq, t, kind, payload) =
                row.map_err(|source| map_sqlite_error(&self.path, "reading event row", source))?;
            let p: Value =
                serde_json::from_str(&payload).map_err(|source| EventStoreError::CorruptEvent {
                    session_id: session_id.clone(),
                    seq,
                    source,
                })?;
            let event = StoredEvent { seq, t, kind, p };
            output.push(SessionEvent { session_id, event });
        }
        Ok(output)
    }

    pub fn session_counts(&self, session_id: &str) -> Result<SessionCounts, EventStoreError> {
        let connection = self.lock()?;
        require_session(&connection, session_id)?;
        let (event_count, last_event_seq): (u64, Option<i64>) = connection
            .query_row(
                "SELECT COUNT(*), MAX(seq) FROM events WHERE session_id = ?1",
                params![session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|source| map_sqlite_error(&self.path, "counting session events", source))?;
        let snapshot_count: u64 = connection
            .query_row(
                "SELECT COUNT(*) FROM snapshots WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .map_err(|source| map_sqlite_error(&self.path, "counting snapshots", source))?;
        Ok(SessionCounts {
            event_count,
            last_event_seq: last_event_seq.unwrap_or(0),
            snapshot_count,
        })
    }

    pub fn save_snapshot(
        &self,
        session_id: &str,
        state: &State,
        last_seq: i64,
        created_at: i64,
    ) -> Result<i64, EventStoreError> {
        self.require_writable("saving snapshot")?;
        if last_seq < 0 {
            return Err(EventStoreError::InvalidInput(
                "snapshot last_seq must not be negative".to_string(),
            ));
        }
        let state_json = serde_json::to_string(state)?;
        let connection = self.lock()?;
        require_session(&connection, session_id)?;
        connection
            .execute(
                "INSERT INTO snapshots (session_id, last_seq, state_json, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![session_id, last_seq, state_json, created_at],
            )
            .map_err(|source| self.sqlite_error("saving snapshot", source))?;
        Ok(connection.last_insert_rowid())
    }

    pub fn latest_snapshot(
        &self,
        session_id: &str,
    ) -> Result<Option<SnapshotRecord>, EventStoreError> {
        let connection = self.lock()?;
        let snapshot = connection
            .query_row(
                "SELECT id, session_id, last_seq, state_json, created_at
                   FROM snapshots
                  WHERE session_id = ?1
                  ORDER BY last_seq DESC, id DESC
                  LIMIT 1",
                params![session_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|source| self.sqlite_error("loading latest snapshot", source))?;
        snapshot.map(parse_snapshot_row).transpose()
    }

    pub fn snapshot_at_or_before(
        &self,
        session_id: &str,
        last_seq: i64,
    ) -> Result<Option<SnapshotRecord>, EventStoreError> {
        let connection = self.lock()?;
        let snapshot = connection
            .query_row(
                "SELECT id, session_id, last_seq, state_json, created_at
                   FROM snapshots
                  WHERE session_id = ?1 AND last_seq <= ?2
                  ORDER BY last_seq DESC, id DESC
                  LIMIT 1",
                params![session_id, last_seq],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|source| self.sqlite_error("loading snapshot at sequence", source))?;
        snapshot.map(parse_snapshot_row).transpose()
    }

    pub fn prune_snapshots(
        &self,
        session_id: &str,
        keep_latest: u32,
    ) -> Result<usize, EventStoreError> {
        self.require_writable("pruning snapshots")?;
        let connection = self.lock()?;
        require_session(&connection, session_id)?;
        let deleted = connection
            .execute(
                "DELETE FROM snapshots
                  WHERE session_id = ?1
                    AND id NOT IN (
                        SELECT id FROM snapshots
                         WHERE session_id = ?1
                         ORDER BY last_seq DESC, id DESC
                         LIMIT ?2
                    )",
                params![session_id, i64::from(keep_latest)],
            )
            .map_err(|source| self.sqlite_error("pruning snapshots", source))?;
        Ok(deleted)
    }

    pub fn load_session_bundle(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionBundle>, EventStoreError> {
        let Some(session) = self.get_session(session_id)? else {
            return Ok(None);
        };
        let events = self.events_for_session(session_id)?;
        let latest_snapshot = self.latest_snapshot(session_id)?;
        Ok(Some(SessionBundle {
            session,
            events,
            latest_snapshot,
        }))
    }

    pub fn save_settings(&self, settings: &Value) -> Result<(), EventStoreError> {
        self.save_settings_at(settings, now_millis())
    }

    pub fn save_settings_at(
        &self,
        settings: &Value,
        updated_at: i64,
    ) -> Result<(), EventStoreError> {
        self.require_writable("saving settings")?;
        if !settings.is_object() {
            return Err(EventStoreError::InvalidSettingsShape);
        }
        let json = serde_json::to_string(settings)?;
        let connection = self.lock()?;
        connection
            .execute(
                "INSERT INTO settings (id, json, updated_at) VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
                params![json, updated_at],
            )
            .map_err(|source| self.sqlite_error("saving settings", source))?;
        Ok(())
    }

    pub fn load_settings(&self) -> Result<Option<Value>, EventStoreError> {
        let connection = self.lock()?;
        load_document(&connection, "settings", &self.path)
    }

    pub fn settings_updated_at(&self) -> Result<Option<i64>, EventStoreError> {
        self.document_updated_at("settings")
    }

    pub fn save_library(&self, library: &Value) -> Result<(), EventStoreError> {
        self.save_library_at(library, now_millis())
    }

    pub fn save_library_at(&self, library: &Value, updated_at: i64) -> Result<(), EventStoreError> {
        self.require_writable("saving library")?;
        validate_library_shape(library)?;
        let json = serde_json::to_string(library)?;
        let connection = self.lock()?;
        connection
            .execute(
                "INSERT INTO library (id, json, updated_at) VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
                params![json, updated_at],
            )
            .map_err(|source| self.sqlite_error("saving library", source))?;
        Ok(())
    }

    pub fn load_library(&self) -> Result<Option<Value>, EventStoreError> {
        let connection = self.lock()?;
        load_document(&connection, "library", &self.path)
    }

    pub fn library_updated_at(&self) -> Result<Option<i64>, EventStoreError> {
        self.document_updated_at("library")
    }

    pub fn integrity_check(&self) -> Result<IntegrityReport, EventStoreError> {
        let connection = self.lock()?;
        let report = integrity_check_connection(&connection, &self.path)?;
        if !report.is_ok() {
            let mut messages = report.integrity_messages.clone();
            messages.extend(report.foreign_key_messages.iter().cloned());
            return Err(EventStoreError::IntegrityCheckFailed { messages });
        }
        Ok(report)
    }

    pub fn backup_to(
        &self,
        destination: impl AsRef<Path>,
    ) -> Result<BackupReport, EventStoreError> {
        let destination = destination.as_ref();
        if self.mode == OpenMode::ReadOnly {
            return Err(EventStoreError::InvalidInput(
                "backup requires a read-write store handle".to_string(),
            ));
        }
        if destination.exists() {
            return Err(EventStoreError::BackupDestinationExists(
                destination.to_path_buf(),
            ));
        }
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|source| EventStoreError::Io {
            action: "creating backup directory",
            path: parent.to_path_buf(),
            source,
        })?;
        let temp = unique_backup_temp(destination);
        let result = (|| -> Result<BackupReport, EventStoreError> {
            {
                let connection = self.lock()?;
                let mut destination_connection = Connection::open(&temp)
                    .map_err(|source| map_open_error(&temp, "creating backup database", source))?;
                {
                    let backup = Backup::new(&connection, &mut destination_connection)
                        .map_err(|source| map_sqlite_error(&temp, "starting backup", source))?;
                    backup
                        .run_to_completion(32, Duration::from_millis(10), None)
                        .map_err(|source| map_sqlite_error(&temp, "running backup", source))?;
                }
                destination_connection
                    .pragma_update(None, "journal_mode", "DELETE")
                    .map_err(|source| {
                        map_sqlite_error(&temp, "finalizing backup journal", source)
                    })?;
            }
            let backup_connection = Connection::open(&temp)
                .map_err(|source| map_open_error(&temp, "verifying backup database", source))?;
            let integrity = integrity_check_connection(&backup_connection, &temp)?;
            if !integrity.is_ok() {
                let mut messages = integrity.integrity_messages.clone();
                messages.extend(integrity.foreign_key_messages.iter().cloned());
                return Err(EventStoreError::IntegrityCheckFailed { messages });
            }
            drop(backup_connection);
            replace_new_file(&temp, destination)?;
            let bytes = fs::metadata(destination)
                .map_err(|source| EventStoreError::Io {
                    action: "reading backup metadata",
                    path: destination.to_path_buf(),
                    source,
                })?
                .len();
            Ok(BackupReport {
                path: destination.to_path_buf(),
                bytes,
                integrity,
            })
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    fn document_updated_at(&self, table: &'static str) -> Result<Option<i64>, EventStoreError> {
        let connection = self.lock()?;
        let updated_at = connection
            .query_row(
                &format!("SELECT updated_at FROM {table} WHERE id = 1"),
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|source| self.sqlite_error("reading document timestamp", source))?;
        Ok(updated_at)
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>, EventStoreError> {
        self.connection.lock().map_err(|_| {
            EventStoreError::InvalidInput("database connection lock was poisoned".to_string())
        })
    }

    fn require_writable(&self, action: &str) -> Result<(), EventStoreError> {
        if self.mode == OpenMode::ReadOnly {
            return Err(EventStoreError::ReadOnly {
                path: self.path.clone(),
                source: rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(ErrorCode::ReadOnly as i32),
                    Some(format!("database opened read-only; cannot {action}")),
                ),
            });
        }
        Ok(())
    }

    fn sqlite_error(&self, operation: &'static str, source: rusqlite::Error) -> EventStoreError {
        map_sqlite_error(&self.path, operation, source)
    }
}

fn configure_write_connection(connection: &Connection, path: &Path) -> Result<(), EventStoreError> {
    connection
        .busy_timeout(Duration::from_millis(5_000))
        .map_err(|source| map_sqlite_error(path, "setting busy timeout", source))?;
    let journal_mode: String = connection
        .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
        .map_err(|source| map_sqlite_error(path, "enabling WAL mode", source))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        return Err(EventStoreError::Sqlite {
            operation: "enabling WAL mode",
            path: path.to_path_buf(),
            source: rusqlite::Error::InvalidQuery,
        });
    }
    apply_common_pragmas(connection, path)?;
    connection
        .pragma_update(None, "synchronous", "FULL")
        .map_err(|source| map_sqlite_error(path, "setting FULL synchronization", source))?;
    Ok(())
}

fn configure_memory_connection(connection: &Connection) -> Result<(), EventStoreError> {
    apply_common_pragmas(connection, Path::new(":memory:"))?;
    connection
        .pragma_update(None, "synchronous", "FULL")
        .map_err(|source| {
            map_sqlite_error(
                Path::new(":memory:"),
                "setting FULL synchronization",
                source,
            )
        })?;
    Ok(())
}

fn configure_read_only_connection(
    connection: &Connection,
    path: &Path,
) -> Result<(), EventStoreError> {
    connection
        .busy_timeout(Duration::from_millis(5_000))
        .map_err(|source| map_sqlite_error(path, "setting busy timeout", source))?;
    apply_common_pragmas(connection, path)?;
    connection
        .pragma_update(None, "query_only", "ON")
        .map_err(|source| map_sqlite_error(path, "enabling query_only", source))?;
    Ok(())
}

fn apply_common_pragmas(connection: &Connection, path: &Path) -> Result<(), EventStoreError> {
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|source| map_sqlite_error(path, "enabling foreign keys", source))?;
    let foreign_keys: i64 = connection
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .map_err(|source| map_sqlite_error(path, "verifying foreign keys", source))?;
    if foreign_keys != 1 {
        return Err(EventStoreError::Sqlite {
            operation: "enabling foreign keys",
            path: path.to_path_buf(),
            source: rusqlite::Error::InvalidQuery,
        });
    }
    Ok(())
}

fn validate_session_id(id: &str) -> Result<(), EventStoreError> {
    if id.trim().is_empty() {
        return Err(EventStoreError::InvalidInput(
            "session id must not be empty".to_string(),
        ));
    }
    if id.len() > 200 {
        return Err(EventStoreError::InvalidInput(
            "session id must not exceed 200 bytes".to_string(),
        ));
    }
    Ok(())
}

fn validate_event_batch(session_id: &str, events: &[StoredEvent]) -> Result<(), EventStoreError> {
    let mut seen = std::collections::HashSet::new();
    for event in events {
        validate_event(session_id, event)?;
        if !seen.insert(event.seq) {
            return Err(EventStoreError::DuplicateEvent {
                session_id: session_id.to_string(),
                seq: event.seq,
            });
        }
    }
    Ok(())
}

fn validate_event(session_id: &str, event: &StoredEvent) -> Result<(), EventStoreError> {
    if event.seq <= 0 {
        return Err(EventStoreError::InvalidEvent {
            session_id: session_id.to_string(),
            message: "seq must be positive".to_string(),
        });
    }
    if event.kind.trim().is_empty() {
        return Err(EventStoreError::InvalidEvent {
            session_id: session_id.to_string(),
            message: "event type must not be empty".to_string(),
        });
    }
    Ok(())
}

fn insert_event(
    connection: &Connection,
    session_id: &str,
    event: &StoredEvent,
    path: &Path,
) -> Result<(), EventStoreError> {
    validate_event(session_id, event)?;
    let payload =
        serde_json::to_string(&event.p).map_err(|source| EventStoreError::InvalidEvent {
            session_id: session_id.to_string(),
            message: format!("payload could not be serialized: {source}"),
        })?;
    match connection.execute(
        "INSERT INTO events (session_id, seq, t, event_type, payload)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![session_id, event.seq, event.t, event.kind, payload],
    ) {
        Ok(_) => Ok(()),
        Err(error) if is_unique_violation(&error) => Err(EventStoreError::DuplicateEvent {
            session_id: session_id.to_string(),
            seq: event.seq,
        }),
        Err(error) => Err(map_sqlite_error(path, "appending event", error)),
    }
}

fn read_session_events(
    connection: &Connection,
    session_id: &str,
    path: &Path,
) -> Result<Vec<StoredEvent>, EventStoreError> {
    let mut statement = connection
        .prepare(
            "SELECT seq, t, event_type, payload
               FROM events
              WHERE session_id = ?1
              ORDER BY seq ASC",
        )
        .map_err(|source| map_sqlite_error(path, "preparing event query", source))?;
    let rows = statement
        .query_map(params![session_id], |row| {
            let seq: i64 = row.get(0)?;
            let t: i64 = row.get(1)?;
            let kind: String = row.get(2)?;
            let payload: String = row.get(3)?;
            Ok((seq, t, kind, payload))
        })
        .map_err(|source| map_sqlite_error(path, "querying session events", source))?;
    let mut events = Vec::new();
    for row in rows {
        let (seq, t, kind, payload) =
            row.map_err(|source| map_sqlite_error(path, "reading event row", source))?;
        let p: Value =
            serde_json::from_str(&payload).map_err(|source| EventStoreError::CorruptEvent {
                session_id: session_id.to_string(),
                seq,
                source,
            })?;
        events.push(StoredEvent { seq, t, kind, p });
    }
    Ok(events)
}

fn read_session(
    connection: &Connection,
    id: &str,
) -> Result<Option<SessionRecord>, EventStoreError> {
    connection
        .query_row(
            "SELECT id, created_at, started_at, ended_at, status,
                    archived_at, restored_from, updated_at
               FROM sessions
              WHERE id = ?1",
            params![id],
            map_session_row,
        )
        .optional()
        .map_err(|source| EventStoreError::Sqlite {
            operation: "reading session",
            path: connection
                .path()
                .map_or_else(|| PathBuf::from("<memory>"), PathBuf::from),
            source,
        })
}

fn require_session(connection: &Connection, id: &str) -> Result<SessionRecord, EventStoreError> {
    read_session(connection, id)?.ok_or_else(|| EventStoreError::SessionNotFound(id.to_string()))
}

fn map_session_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRecord> {
    let status: String = row.get(4)?;
    let status = status.parse::<SessionStatus>().map_err(|message| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(ErrorKind::InvalidData, message)),
        )
    })?;
    Ok(SessionRecord {
        id: row.get(0)?,
        created_at: row.get(1)?,
        started_at: row.get(2)?,
        ended_at: row.get(3)?,
        status,
        archived_at: row.get(5)?,
        restored_from: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn collect_rows<T, F>(
    rows: rusqlite::MappedRows<'_, F>,
    path: &Path,
    operation: &'static str,
) -> Result<Vec<T>, EventStoreError>
where
    F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
{
    let mut output = Vec::new();
    for row in rows {
        output.push(row.map_err(|source| map_sqlite_error(path, operation, source))?);
    }
    Ok(output)
}

fn parse_snapshot_row(
    (id, session_id, last_seq, state_json, created_at): (i64, String, i64, String, i64),
) -> Result<SnapshotRecord, EventStoreError> {
    let state = serde_json::from_str::<State>(&state_json).map_err(|source| {
        EventStoreError::CorruptSnapshot {
            snapshot_id: id,
            session_id: session_id.clone(),
            source,
        }
    })?;
    Ok(SnapshotRecord {
        id,
        session_id,
        last_seq,
        state,
        created_at,
    })
}

fn validate_library_shape(value: &Value) -> Result<(), EventStoreError> {
    let Some(object) = value.as_object() else {
        return Err(EventStoreError::InvalidLibraryShape);
    };
    let Some(songs) = object.get("songs").and_then(Value::as_array) else {
        return Err(EventStoreError::InvalidLibraryShape);
    };
    if songs.iter().any(|song| !song.is_object()) {
        return Err(EventStoreError::InvalidLibraryShape);
    }
    Ok(())
}

fn load_document(
    connection: &Connection,
    table: &'static str,
    path: &Path,
) -> Result<Option<Value>, EventStoreError> {
    let json: Option<String> = connection
        .query_row(
            &format!("SELECT json FROM {table} WHERE id = 1"),
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|source| map_sqlite_error(path, "loading document", source))?;
    match json {
        None => Ok(None),
        Some(json) => {
            let value =
                serde_json::from_str(&json).map_err(|source| EventStoreError::CorruptDocument {
                    kind: if table == "settings" {
                        "settings"
                    } else {
                        "library"
                    },
                    source,
                })?;
            Ok(Some(value))
        }
    }
}

fn integrity_check_connection(
    connection: &Connection,
    path: &Path,
) -> Result<IntegrityReport, EventStoreError> {
    let mut integrity_messages = Vec::new();
    {
        let mut statement = connection
            .prepare("PRAGMA integrity_check")
            .map_err(|source| map_sqlite_error(path, "preparing integrity check", source))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|source| map_sqlite_error(path, "running integrity check", source))?;
        for row in rows {
            integrity_messages.push(row.map_err(|source| {
                map_sqlite_error(path, "reading integrity check result", source)
            })?);
        }
    }

    let mut foreign_key_messages = Vec::new();
    {
        let mut statement = connection
            .prepare("PRAGMA foreign_key_check")
            .map_err(|source| map_sqlite_error(path, "preparing foreign key check", source))?;
        let rows = statement
            .query_map([], |row| {
                let table: String = row.get(0)?;
                let row_id: Option<i64> = row.get(1)?;
                let parent: String = row.get(2)?;
                let foreign_key: i64 = row.get(3)?;
                Ok(format!(
                    "table {table} row {row_id:?} references missing {parent} via foreign key {foreign_key}"
                ))
            })
            .map_err(|source| map_sqlite_error(path, "running foreign key check", source))?;
        for row in rows {
            foreign_key_messages.push(row.map_err(|source| {
                map_sqlite_error(path, "reading foreign key check result", source)
            })?);
        }
    }

    Ok(IntegrityReport {
        integrity_messages,
        foreign_key_messages,
    })
}

fn unique_backup_temp(destination: &Path) -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("backup");
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(
        ".{name}.backup-{}-{timestamp}-{counter}",
        std::process::id()
    ))
}

fn replace_new_file(temp: &Path, destination: &Path) -> Result<(), EventStoreError> {
    match fs::rename(temp, destination) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(
            EventStoreError::BackupDestinationExists(destination.to_path_buf()),
        ),
        Err(source) => Err(EventStoreError::Io {
            action: "publishing backup",
            path: destination.to_path_buf(),
            source,
        }),
    }
}

fn map_open_error(
    path: &Path,
    operation: &'static str,
    source: rusqlite::Error,
) -> EventStoreError {
    map_sqlite_error(path, operation, source)
}

fn map_sqlite_error(
    path: &Path,
    operation: &'static str,
    source: rusqlite::Error,
) -> EventStoreError {
    if let rusqlite::Error::SqliteFailure(details, _) = &source {
        match details.code {
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase => {
                return EventStoreError::DatabaseCorrupt {
                    path: path.to_path_buf(),
                    source,
                };
            }
            ErrorCode::ReadOnly => {
                return EventStoreError::ReadOnly {
                    path: path.to_path_buf(),
                    source,
                };
            }
            ErrorCode::DiskFull => {
                return EventStoreError::DiskFull {
                    path: path.to_path_buf(),
                    source,
                };
            }
            _ => {}
        }
    }
    EventStoreError::Sqlite {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

fn map_context_error(path: &Path, error: EventStoreError) -> EventStoreError {
    match error {
        EventStoreError::Sqlite {
            operation, source, ..
        } => map_sqlite_error(path, operation, source),
        other => other,
    }
}
