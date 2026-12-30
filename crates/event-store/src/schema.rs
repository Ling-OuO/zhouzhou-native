use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{is_unique_violation, EventStoreError};
use crate::model::SchemaMigration;

/// Highest schema migration version supported by this crate.
pub const LATEST_SCHEMA_VERSION: i64 = 1;

struct MigrationDefinition {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[MigrationDefinition] = &[MigrationDefinition {
    version: 1,
    name: "initial_event_store",
    sql: r#"
CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE library (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    ended_at INTEGER,
    status TEXT NOT NULL CHECK (status IN ('active', 'ended', 'archived')),
    archived_at INTEGER,
    restored_from TEXT REFERENCES sessions(id) ON DELETE RESTRICT,
    updated_at INTEGER NOT NULL
);

CREATE INDEX sessions_created_at_idx ON sessions (created_at DESC, id DESC);
CREATE INDEX sessions_status_idx ON sessions (status);

CREATE TABLE events (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL CHECK (seq > 0),
    t INTEGER NOT NULL,
    event_type TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (session_id, seq)
);

CREATE INDEX events_order_idx ON events (session_id, seq);
CREATE INDEX events_time_idx ON events (session_id, t);

CREATE TABLE snapshots (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    last_seq INTEGER NOT NULL CHECK (last_seq >= 0),
    state_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX snapshots_latest_idx ON snapshots (session_id, last_seq DESC, id DESC);
"#,
}];

pub(crate) fn migrate(connection: &mut Connection) -> Result<(), EventStoreError> {
    let database_path: std::path::PathBuf = connection
        .path()
        .map_or_else(|| "<memory>".into(), |path| path.into());
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                applied_at INTEGER NOT NULL
            );",
        )
        .map_err(|source| EventStoreError::Sqlite {
            operation: "initializing schema migrations",
            path: database_path.clone(),
            source,
        })?;

    let current_user_version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|source| EventStoreError::Sqlite {
            operation: "reading schema version",
            path: database_path.clone(),
            source,
        })?;

    if current_user_version > LATEST_SCHEMA_VERSION {
        return Err(EventStoreError::UnsupportedSchemaVersion {
            found: current_user_version,
            supported: LATEST_SCHEMA_VERSION,
        });
    }

    let applied = applied_migrations(connection)?;
    validate_history(&applied, current_user_version)?;

    for migration in MIGRATIONS {
        if applied
            .iter()
            .any(|record| record.version == migration.version)
        {
            continue;
        }
        let transaction = connection
            .transaction()
            .map_err(|source| EventStoreError::Sqlite {
                operation: "starting schema migration transaction",
                path: database_path.clone(),
                source,
            })?;
        transaction
            .execute_batch(migration.sql)
            .map_err(|source| EventStoreError::Sqlite {
                operation: "applying schema migration",
                path: database_path.clone(),
                source,
            })?;
        let applied_at = now_millis();
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                params![migration.version, migration.name, applied_at],
            )
            .map_err(|source| EventStoreError::Sqlite {
                operation: "recording schema migration",
                path: database_path.clone(),
                source,
            })?;
        transaction
            .pragma_update(None, "user_version", migration.version)
            .map_err(|source| EventStoreError::Sqlite {
                operation: "updating schema user_version",
                path: database_path.clone(),
                source,
            })?;
        transaction
            .commit()
            .map_err(|source| EventStoreError::Sqlite {
                operation: "committing schema migration",
                path: database_path.clone(),
                source,
            })?;
    }

    let final_user_version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|source| EventStoreError::Sqlite {
            operation: "verifying schema version",
            path: database_path.clone(),
            source,
        })?;
    if final_user_version != LATEST_SCHEMA_VERSION {
        return Err(EventStoreError::InvalidSchemaHistory {
            message: format!(
                "expected user_version {LATEST_SCHEMA_VERSION}, found {final_user_version}"
            ),
        });
    }
    Ok(())
}

pub(crate) fn applied_migrations(
    connection: &Connection,
) -> Result<Vec<SchemaMigration>, EventStoreError> {
    let mut statement = connection
        .prepare("SELECT version, name, applied_at FROM schema_migrations ORDER BY version ASC")
        .map_err(|source| EventStoreError::Sqlite {
            operation: "preparing schema migration query",
            path: connection
                .path()
                .map_or_else(|| "<memory>".into(), |path| path.into()),
            source,
        })?;
    let rows = statement
        .query_map([], |row| {
            let version: i64 = row.get(0)?;
            let name: String = row.get(1)?;
            Ok(SchemaMigration {
                version,
                name,
                applied_at: row.get(2)?,
            })
        })
        .map_err(|source| EventStoreError::Sqlite {
            operation: "querying schema migrations",
            path: connection
                .path()
                .map_or_else(|| "<memory>".into(), |path| path.into()),
            source,
        })?;
    let mut migrations = Vec::new();
    for row in rows {
        migrations.push(row.map_err(|source| {
            EventStoreError::Sqlite {
                operation: "reading schema migration",
                path: connection
                    .path()
                    .map_or_else(|| "<memory>".into(), |path| path.into()),
                source,
            }
        })?);
    }
    Ok(migrations)
}

fn validate_history(applied: &[SchemaMigration], user_version: i64) -> Result<(), EventStoreError> {
    let mut expected_versions = BTreeSet::new();
    for migration in MIGRATIONS {
        if migration.version <= user_version {
            expected_versions.insert(migration.version);
        }
    }
    let actual_versions: BTreeSet<i64> = applied.iter().map(|record| record.version).collect();
    if applied.len() != actual_versions.len() {
        return Err(EventStoreError::InvalidSchemaHistory {
            message: "duplicate schema migration versions were recorded".to_string(),
        });
    }
    if actual_versions != expected_versions {
        return Err(EventStoreError::InvalidSchemaHistory {
            message: format!(
                "user_version {user_version} expects migrations {expected_versions:?}, found {actual_versions:?}"
            ),
        });
    }
    for record in applied {
        let definition = MIGRATIONS
            .iter()
            .find(|migration| migration.version == record.version)
            .ok_or_else(|| EventStoreError::InvalidSchemaHistory {
                message: format!("unknown schema migration version {}", record.version),
            })?;
        if record.name != definition.name {
            return Err(EventStoreError::InvalidSchemaHistory {
                message: format!(
                    "schema migration {} was recorded as '{}' instead of '{}'",
                    record.version, record.name, definition.name
                ),
            });
        }
    }
    Ok(())
}

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

pub(crate) fn map_session_write_error(error: rusqlite::Error, session_id: &str) -> EventStoreError {
    if is_unique_violation(&error) {
        EventStoreError::SessionAlreadyExists(session_id.to_string())
    } else {
        EventStoreError::Sqlite {
            operation: "writing session",
            path: "<connection>".into(),
            source: error,
        }
    }
}

pub(crate) fn session_exists(
    connection: &Connection,
    session_id: &str,
) -> Result<bool, rusqlite::Error> {
    connection
        .query_row(
            "SELECT 1 FROM sessions WHERE id = ?1",
            params![session_id],
            |_| Ok(()),
        )
        .optional()
        .map(|row| row.is_some())
}
