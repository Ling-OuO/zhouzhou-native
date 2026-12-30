use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;

use serde_json::{json, Value};
use zhouzhou_domain::{State, StoredEvent};
use zhouzhou_event_store::{
    EventStore, EventStoreError, OpenMode, SessionEvent, SessionStatus, LATEST_SCHEMA_VERSION,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new(name: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "zhouzhou-event-store-{name}-{}-{id}",
            std::process::id()
        ));
        if path.exists() {
            fs::remove_dir_all(&path).unwrap();
        }
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn database(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn event(seq: i64, t: i64, kind: &str, payload: Value) -> StoredEvent {
    StoredEvent {
        seq,
        t,
        kind: kind.to_string(),
        p: payload,
    }
}

fn snapshot_state(session_id: &str) -> State {
    let mut state = State::initial(json!({
        "port": 8787,
        "layout": {"futureLayer": {"x": 12, "enabled": true}},
        "unknownTopLevel": {"keep": [1, 2, 3]}
    }));
    state.session_id = Some(session_id.to_string());
    state.started_at = Some(1_798_540_230_400);
    state.x = 7;
    state.n = 3;
    state.hidden = true;
    state
}

#[test]
fn file_database_uses_wal_full_sync_and_foreign_keys() {
    let temp = TestDirectory::new("pragmas");
    let file = temp.database("events.db");
    let store = EventStore::open(&file).unwrap();

    assert_eq!(store.mode(), OpenMode::ReadWrite);
    assert_eq!(store.journal_mode().unwrap().to_ascii_lowercase(), "wal");
    assert_eq!(store.synchronous_level().unwrap(), 2);
    assert!(store.foreign_keys_enabled().unwrap());
    assert_eq!(store.busy_timeout().unwrap().as_millis(), 5_000);
    assert_eq!(store.schema_version().unwrap(), LATEST_SCHEMA_VERSION);

    let migrations = store.applied_migrations().unwrap();
    assert_eq!(migrations.len(), 1);
    assert_eq!(migrations[0].version, LATEST_SCHEMA_VERSION);
    assert_eq!(migrations[0].name, "initial_event_store");
    assert!(migrations[0].applied_at > 0);

    let report = store.integrity_check().unwrap();
    assert!(report.is_ok());
    assert_eq!(report.integrity_messages, vec!["ok"]);
    assert!(report.foreign_key_messages.is_empty());
    assert!(matches!(
        store.append_event("missing", &event(1, 10, "session_new", json!({}))),
        Err(EventStoreError::SessionNotFound(id)) if id == "missing"
    ));
}

#[test]
fn reopening_is_idempotent_and_rejects_future_schema_versions() {
    let temp = TestDirectory::new("migration");
    let file = temp.database("events.db");
    {
        let store = EventStore::open(&file).unwrap();
        assert_eq!(store.applied_migrations().unwrap().len(), 1);
        store.create_session("s1", 100).unwrap();
    }
    {
        let store = EventStore::open(&file).unwrap();
        assert_eq!(store.schema_version().unwrap(), 1);
        assert_eq!(store.applied_migrations().unwrap().len(), 1);
        assert_eq!(store.get_session("s1").unwrap().unwrap().created_at, 100);
    }

    {
        let connection = rusqlite::Connection::open(&file).unwrap();
        connection.pragma_update(None, "user_version", 999).unwrap();
    }
    assert!(matches!(
        EventStore::open(&file),
        Err(EventStoreError::UnsupportedSchemaVersion {
            found: 999,
            supported: LATEST_SCHEMA_VERSION
        })
    ));

    let inconsistent = temp.database("inconsistent.db");
    {
        let connection = rusqlite::Connection::open(&inconsistent).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                    version INTEGER PRIMARY KEY NOT NULL,
                    name TEXT NOT NULL,
                    applied_at INTEGER NOT NULL
                );
                PRAGMA user_version = 1;",
            )
            .unwrap();
    }
    assert!(matches!(
        EventStore::open(&inconsistent),
        Err(EventStoreError::InvalidSchemaHistory { .. })
    ));
}

#[test]
fn session_lifecycle_restore_and_transaction_rollback() {
    let temp = TestDirectory::new("sessions");
    let file = temp.database("events.db");
    let store = EventStore::open(&file).unwrap();

    let created = store.create_session("s1", 1_000).unwrap();
    assert_eq!(created.status, SessionStatus::Active);
    assert_eq!(created.restored_from, None);
    assert_eq!(
        store.create_session("s1", 2_000).unwrap_err().to_string(),
        "session already exists: s1"
    );

    let started = store.start_session("s1", 1_100).unwrap();
    assert_eq!(started.started_at, Some(1_100));
    assert!(matches!(
        store.start_session("s1", 1_200),
        Err(EventStoreError::InvalidSessionTransition { .. })
    ));

    let source_events = vec![
        event(
            1,
            1_100,
            "session_new",
            json!({"sessionId": "s1", "startedAt": 1_000}),
        ),
        event(
            2,
            1_200,
            "queue_add",
            json!({"kind": "song", "value": "晴天"}),
        ),
        event(
            3,
            1_300,
            "request_auto",
            json!({"requestId": "r1", "kind": "song", "value": "七里香"}),
        ),
    ];
    store.append_events("s1", &source_events).unwrap();
    assert_eq!(store.events_for_session("s1").unwrap(), source_events);
    assert_eq!(store.session_counts("s1").unwrap().last_event_seq, 3);

    let ended = store.finish_session("s1", 2_000).unwrap();
    assert_eq!(ended.status, SessionStatus::Ended);
    assert_eq!(ended.ended_at, Some(2_000));
    assert!(matches!(
        store.finish_session("s1", 3_000),
        Err(EventStoreError::InvalidSessionTransition { .. })
    ));
    let archived = store.archive_session("s1", 2_100).unwrap();
    assert_eq!(archived.status, SessionStatus::Archived);
    assert_eq!(archived.archived_at, Some(2_100));

    let restored = store.restore_session("s1", "s1-restored", 2_200).unwrap();
    assert_eq!(restored.status, SessionStatus::Active);
    assert_eq!(restored.restored_from.as_deref(), Some("s1"));
    assert_eq!(restored.started_at, Some(1_100));
    assert_eq!(restored.ended_at, None);
    assert_eq!(restored.created_at, 2_200);

    let restored_events = store.events_for_session("s1-restored").unwrap();
    assert_eq!(restored_events.len(), 4);
    assert_eq!(&restored_events[..3], &source_events[..]);
    assert_eq!(restored_events[3].seq, 4);
    assert_eq!(restored_events[3].kind, "session_restore");
    assert_eq!(restored_events[3].p, json!({"fromSessionId": "s1"}));
    let source_after = store.get_session("s1").unwrap().unwrap();
    assert_eq!(source_after.status, SessionStatus::Archived);
    assert_eq!(source_after.archived_at, Some(2_100));
    assert_eq!(
        store.latest_active_session().unwrap().unwrap().id,
        "s1-restored"
    );
    assert_eq!(store.list_sessions().unwrap().len(), 2);

    assert!(matches!(
        store.restore_session("s1", "s1-restored", 2_300),
        Err(EventStoreError::SessionAlreadyExists(id)) if id == "s1-restored"
    ));
    assert!(matches!(
        store.restore_session("s1", "s1", 2_300),
        Err(EventStoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.restore_session("missing", "new-id", 2_300),
        Err(EventStoreError::SessionNotFound(id)) if id == "missing"
    ));
    assert_eq!(store.events_for_session("s1-restored").unwrap().len(), 4);

    let bundle = store.load_session_bundle("s1-restored").unwrap().unwrap();
    assert_eq!(bundle.session.id, "s1-restored");
    assert_eq!(bundle.events, restored_events);
    assert!(bundle.latest_snapshot.is_none());
    assert!(store.load_session_bundle("absent").unwrap().is_none());
}

#[test]
fn deleting_session_clears_restore_links_and_cascades_events_and_snapshots() {
    let temp = TestDirectory::new("session-delete");
    let store = EventStore::open(temp.database("events.db")).unwrap();
    store.create_session("source", 1_000).unwrap();
    let source_events = vec![
        event(
            1,
            1_000,
            "session_new",
            json!({"sessionId": "source", "startedAt": 1_000}),
        ),
        event(
            2,
            1_100,
            "queue_add",
            json!({"itemId": "q1", "kind": "song", "value": "晴天"}),
        ),
    ];
    store.append_events("source", &source_events).unwrap();
    store
        .save_snapshot("source", &snapshot_state("source"), 2, 1_200)
        .unwrap();

    let first = store
        .restore_session("source", "restored-a", 2_000)
        .unwrap();
    let second = store
        .restore_session("source", "restored-b", 2_100)
        .unwrap();
    assert_eq!(first.restored_from.as_deref(), Some("source"));
    assert_eq!(second.restored_from.as_deref(), Some("source"));

    assert!(store.delete_session("source").unwrap());
    assert!(store.get_session("source").unwrap().is_none());
    assert!(store.events_for_session("source").unwrap().is_empty());
    assert!(store.latest_snapshot("source").unwrap().is_none());
    for restored_id in ["restored-a", "restored-b"] {
        let restored = store.get_session(restored_id).unwrap().unwrap();
        assert_eq!(restored.restored_from, None);
        assert_eq!(
            store.events_for_session(restored_id).unwrap().len(),
            source_events.len() + 1
        );
    }
    assert!(!store.delete_session("source").unwrap());
    assert!(store.integrity_check().unwrap().is_ok());
}

#[test]
fn duplicate_sequences_and_batch_failures_are_atomic() {
    let temp = TestDirectory::new("events");
    let store = EventStore::open(temp.database("events.db")).unwrap();
    store.create_session("s1", 10).unwrap();
    store.create_session("s2", 20).unwrap();

    let first = event(1, 100, "session_new", json!({"sessionId": "s1"}));
    let second = event(2, 200, "queue_add", json!({"value": "晴天"}));
    store
        .append_events("s1", &[first.clone(), second.clone()])
        .unwrap();
    assert_eq!(
        store.events_for_session("s1").unwrap(),
        vec![first.clone(), second.clone()]
    );

    assert!(matches!(
        store.append_event("s1", &first),
        Err(EventStoreError::DuplicateEvent { session_id, seq }) if session_id == "s1" && seq == 1
    ));
    assert_eq!(store.events_for_session("s1").unwrap().len(), 2);

    let within_batch = [
        event(3, 300, "queue_add", json!({"value": "A"})),
        event(3, 301, "queue_add", json!({"value": "B"})),
    ];
    assert!(matches!(
        store.append_events("s1", &within_batch),
        Err(EventStoreError::DuplicateEvent { seq: 3, .. })
    ));
    assert_eq!(store.events_for_session("s1").unwrap().len(), 2);

    let conflicting_batch = [
        event(3, 300, "queue_add", json!({"value": "A"})),
        event(2, 301, "queue_add", json!({"value": "B"})),
    ];
    assert!(matches!(
        store.append_events("s1", &conflicting_batch),
        Err(EventStoreError::DuplicateEvent { seq: 2, .. })
    ));
    assert_eq!(store.events_for_session("s1").unwrap(), vec![first, second]);

    for invalid in [
        event(0, 1, "queue_add", json!({})),
        event(-5, 1, "queue_add", json!({})),
        event(1, 1, "   ", json!({})),
    ] {
        assert!(matches!(
            store.append_event("s1", &invalid),
            Err(EventStoreError::InvalidEvent { .. })
        ));
    }
    store
        .append_event("s2", &event(1, 1, "session_new", json!({})))
        .unwrap();
    let all: Vec<SessionEvent> = store.all_events().unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].session_id, "s1");
    assert_eq!(all[0].event.seq, 1);
    assert_eq!(all[1].event.seq, 2);
    assert_eq!(all[2].session_id, "s2");
}

#[test]
fn snapshots_round_trip_order_prune_and_detect_corruption() {
    let temp = TestDirectory::new("snapshots");
    let file = temp.database("events.db");
    let store = EventStore::open(&file).unwrap();
    store.create_session("s1", 100).unwrap();

    let first_state = snapshot_state("s1");
    let mut second_state = first_state.clone();
    second_state.x = 99;
    let first_id = store.save_snapshot("s1", &first_state, 5, 1_000).unwrap();
    let second_id = store.save_snapshot("s1", &second_state, 10, 2_000).unwrap();
    let third_id = store.save_snapshot("s1", &first_state, 10, 3_000).unwrap();
    assert!(first_id < second_id && second_id < third_id);
    assert!(matches!(
        store.save_snapshot("missing", &first_state, 1, 1),
        Err(EventStoreError::SessionNotFound(_))
    ));
    assert!(matches!(
        store.save_snapshot("s1", &first_state, -1, 1),
        Err(EventStoreError::InvalidInput(_))
    ));

    let latest = store.latest_snapshot("s1").unwrap().unwrap();
    assert_eq!(latest.id, third_id);
    assert_eq!(latest.last_seq, 10);
    assert_eq!(latest.state, first_state);
    assert_eq!(latest.created_at, 3_000);

    let at_five = store.snapshot_at_or_before("s1", 5).unwrap().unwrap();
    assert_eq!(at_five.id, first_id);
    assert_eq!(at_five.state, first_state);
    assert!(store.snapshot_at_or_before("s1", 4).unwrap().is_none());
    assert!(store.latest_snapshot("missing").unwrap().is_none());

    assert_eq!(store.prune_snapshots("s1", 1).unwrap(), 2);
    let count = store.session_counts("s1").unwrap();
    assert_eq!(count.snapshot_count, 1);
    assert_eq!(store.latest_snapshot("s1").unwrap().unwrap().id, third_id);

    store.save_snapshot("s1", &first_state, 20, 4_000).unwrap();
    drop(store);
    {
        let connection = rusqlite::Connection::open(&file).unwrap();
        connection
            .execute(
                "UPDATE snapshots SET state_json = '{bad json' WHERE last_seq = 20",
                [],
            )
            .unwrap();
    }
    let store = EventStore::open(&file).unwrap();
    assert!(matches!(
        store.latest_snapshot("s1"),
        Err(EventStoreError::CorruptSnapshot { .. })
    ));
}

#[test]
fn settings_and_library_preserve_unknown_fields() {
    let temp = TestDirectory::new("documents");
    let store = EventStore::open(temp.database("events.db")).unwrap();
    assert_eq!(store.load_settings().unwrap(), None);
    assert_eq!(store.load_library().unwrap(), None);
    assert_eq!(store.settings_updated_at().unwrap(), None);
    assert_eq!(store.library_updated_at().unwrap(), None);

    let settings = json!({
        "port": 8787,
        "autoApproveLevel": 5,
        "layout": {
            "panel": {"x": 5, "futurePanelField": {"enabled": true}},
            "futureLayoutLayer": {"rotation": 12}
        },
        "style": {"futureColor": "#123456"},
        "unknownTopLevel": [1, 2, {"three": 3}]
    });
    let library = json!({
        "songs": [{
            "id": "s_1",
            "title": "晴天",
            "tags": ["流行"],
            "artist": "周杰伦",
            "futureSongField": {"mood": "sunny"}
        }],
        "futureLibraryField": {"kept": true}
    });

    store.save_settings_at(&settings, 1_234).unwrap();
    store.save_library_at(&library, 5_678).unwrap();
    assert_eq!(store.load_settings().unwrap(), Some(settings.clone()));
    assert_eq!(store.load_library().unwrap(), Some(library.clone()));
    assert_eq!(store.settings_updated_at().unwrap(), Some(1_234));
    assert_eq!(store.library_updated_at().unwrap(), Some(5_678));

    let settings_v2 = json!({
        "port": 9000,
        "layout": {"newFutureField": "preserved"}
    });
    let library_v2 = json!({
        "songs": [],
        "newTopLevel": true
    });
    store.save_settings(&settings_v2).unwrap();
    store.save_library(&library_v2).unwrap();
    assert_eq!(store.load_settings().unwrap(), Some(settings_v2));
    assert_eq!(store.load_library().unwrap(), Some(library_v2));
    assert!(store.settings_updated_at().unwrap().unwrap() > 1_234);
    assert!(store.library_updated_at().unwrap().unwrap() > 5_678);

    for invalid in [json!([]), json!("string"), json!(null)] {
        assert!(matches!(
            store.save_settings(&invalid),
            Err(EventStoreError::InvalidSettingsShape)
        ));
    }
    for invalid in [
        json!([]),
        json!({}),
        json!({"songs": "not-array"}),
        json!({"songs": ["not-object"]}),
    ] {
        assert!(matches!(
            store.save_library(&invalid),
            Err(EventStoreError::InvalidLibraryShape)
        ));
    }

    let file = temp.database("documents.db");
    let store = EventStore::open(&file).unwrap();
    store.save_settings(&settings).unwrap();
    store.save_library(&library).unwrap();
    drop(store);
    {
        let connection = rusqlite::Connection::open(&file).unwrap();
        connection
            .execute("UPDATE settings SET json = '{broken' WHERE id = 1", [])
            .unwrap();
        connection
            .execute("UPDATE library SET json = '{broken' WHERE id = 1", [])
            .unwrap();
    }
    let store = EventStore::open(&file).unwrap();
    assert!(matches!(
        store.load_settings(),
        Err(EventStoreError::CorruptDocument {
            kind: "settings",
            ..
        })
    ));
    assert!(matches!(
        store.load_library(),
        Err(EventStoreError::CorruptDocument {
            kind: "library",
            ..
        })
    ));
}

#[test]
fn backup_is_consistent_standalone_and_verified() {
    let temp = TestDirectory::new("backup");
    let file = temp.database("events.db");
    let store = EventStore::open(&file).unwrap();
    store.create_session("s1", 100).unwrap();
    store.start_session("s1", 110).unwrap();
    let inserted = vec![
        event(1, 110, "session_new", json!({"sessionId": "s1"})),
        event(
            2,
            120,
            "queue_add",
            json!({"kind": "song", "value": "晴天"}),
        ),
        event(3, 130, "song_start", json!({"itemId": "q_2"})),
    ];
    store.append_events("s1", &inserted).unwrap();
    let state = snapshot_state("s1");
    store.save_snapshot("s1", &state, 3, 140).unwrap();
    store
        .save_settings(&json!({"port": 8787, "extra": true}))
        .unwrap();
    store
        .save_library(&json!({"songs": [{"id": "s1", "extra": 1}]}))
        .unwrap();

    let backup_path = temp.database("backup.db");
    let report = store.backup_to(&backup_path).unwrap();
    assert_eq!(report.path, backup_path);
    assert!(report.bytes > 0);
    assert!(report.integrity.is_ok());
    assert!(backup_path.exists());

    let backup_store = EventStore::open_read_only(&backup_path).unwrap();
    assert_eq!(backup_store.mode(), OpenMode::ReadOnly);
    assert_eq!(
        backup_store.schema_version().unwrap(),
        LATEST_SCHEMA_VERSION
    );
    assert_eq!(
        backup_store.journal_mode().unwrap().to_ascii_lowercase(),
        "delete"
    );
    assert_eq!(backup_store.events_for_session("s1").unwrap(), inserted);
    assert_eq!(
        backup_store.latest_snapshot("s1").unwrap().unwrap().state,
        state
    );
    assert_eq!(
        backup_store.load_settings().unwrap().unwrap()["extra"],
        true
    );
    assert_eq!(
        backup_store.load_library().unwrap().unwrap()["songs"][0]["extra"],
        1
    );
    assert!(backup_store.integrity_check().unwrap().is_ok());

    assert!(matches!(
        backup_store.append_event("s1", &event(4, 150, "queue_add", json!({}))),
        Err(EventStoreError::ReadOnly { .. })
    ));
    assert!(matches!(
        backup_store.save_settings(&json!({"x": 1})),
        Err(EventStoreError::ReadOnly { .. })
    ));
    assert!(matches!(
        backup_store.create_session("readonly-session", 1),
        Err(EventStoreError::ReadOnly { .. })
    ));
    assert!(matches!(
        backup_store.backup_to(temp.database("nested-backup.db")),
        Err(EventStoreError::InvalidInput(_))
    ));

    assert!(matches!(
        store.backup_to(&backup_path),
        Err(EventStoreError::BackupDestinationExists(path)) if path == backup_path
    ));

    let live_backup = temp.database("live-backup.db");
    store
        .append_event("s1", &event(4, 140, "queue_rename", json!({"title": "A"})))
        .unwrap();
    store.backup_to(&live_backup).unwrap();
    let live_backup_store = EventStore::open_read_only(&live_backup).unwrap();
    assert_eq!(live_backup_store.events_for_session("s1").unwrap().len(), 4);
    assert_eq!(
        live_backup_store.load_settings().unwrap().unwrap()["extra"],
        true
    );

    let original_before = store.events_for_session("s1").unwrap();
    let corrupted_backup = temp.database("corrupted-backup.db");
    store.backup_to(&corrupted_backup).unwrap();
    drop(store);
    {
        let connection = rusqlite::Connection::open(&corrupted_backup).unwrap();
        connection
            .execute(
                "UPDATE events SET payload = '{not-json' WHERE session_id = 's1' AND seq = 1",
                [],
            )
            .unwrap();
    }
    let corrupted = EventStore::open(&corrupted_backup).unwrap();
    assert!(matches!(
        corrupted.events_for_session("s1"),
        Err(EventStoreError::CorruptEvent { session_id, seq: 1, .. }) if session_id == "s1"
    ));
    assert!(matches!(
        corrupted.all_events(),
        Err(EventStoreError::CorruptEvent { .. })
    ));
    assert_eq!(original_before.len(), 4);
}

#[test]
fn corrupt_and_invalid_database_files_fail_explicitly() {
    let temp = TestDirectory::new("corruption");
    let corrupt_path = temp.database("corrupt.db");
    fs::write(&corrupt_path, b"this is definitely not a sqlite database").unwrap();
    assert!(matches!(
        EventStore::open(&corrupt_path),
        Err(EventStoreError::DatabaseCorrupt { .. })
    ));
    assert!(matches!(
        EventStore::open_read_only(&corrupt_path),
        Err(EventStoreError::DatabaseCorrupt { .. })
    ));

    let empty_file = temp.database("empty.db");
    fs::write(&empty_file, b"plain text without header").unwrap();
    let corrupt = EventStore::open(&empty_file);
    assert!(matches!(
        corrupt,
        Err(EventStoreError::DatabaseCorrupt { .. })
    ));

    let directory = temp.path().join("directory.db");
    fs::create_dir(&directory).unwrap();
    assert!(EventStore::open(&directory).is_err());

    let foreign_key_path = temp.database("orphan.db");
    let store = EventStore::open(&foreign_key_path).unwrap();
    store.create_session("source", 1).unwrap();
    store.create_session("orphan", 2).unwrap();
    drop(store);
    {
        let connection = rusqlite::Connection::open(&foreign_key_path).unwrap();
        connection
            .execute_batch("PRAGMA foreign_keys = OFF;")
            .unwrap();
        connection
            .execute(
                "INSERT INTO events (session_id, seq, t, event_type, payload)
                 VALUES ('does-not-exist', 1, 1, 'session_new', '{}')",
                [],
            )
            .unwrap();
    }
    let store = EventStore::open(&foreign_key_path).unwrap();
    assert!(matches!(
        store.integrity_check(),
        Err(EventStoreError::IntegrityCheckFailed { messages })
            if messages.iter().any(|message| message.contains("events"))
                && messages.iter().any(|message| message.contains("sessions"))
    ));
    assert!(matches!(
        store.archive_session("orphan", 100),
        Ok(record) if record.status == SessionStatus::Archived
    ));
}

#[test]
fn concurrent_appends_are_serialized_without_lost_events() {
    let temp = TestDirectory::new("concurrency");
    let file = temp.database("events.db");
    let store = Arc::new(EventStore::open(&file).unwrap());
    store.create_session("shared", 1).unwrap();

    let mut handles = Vec::new();
    for worker in 0..8i64 {
        let store = Arc::clone(&store);
        handles.push(thread::spawn(move || {
            for item in 0..25i64 {
                let seq = worker * 100 + item + 1;
                store
                    .append_event(
                        "shared",
                        &event(
                            seq,
                            1_000 + seq,
                            "queue_add",
                            json!({"worker": worker, "item": item}),
                        ),
                    )
                    .unwrap();
                if item % 5 == 0 {
                    let _ = store.events_for_session("shared").unwrap();
                    let _ = store.integrity_check().unwrap();
                }
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let events = store.events_for_session("shared").unwrap();
    assert_eq!(events.len(), 200);
    let mut by_worker: BTreeMap<i64, i64> = BTreeMap::new();
    for item in events {
        assert_eq!(item.kind, "queue_add");
        let worker = item.p["worker"].as_i64().unwrap();
        *by_worker.entry(worker).or_default() += 1;
    }
    assert_eq!(by_worker.len(), 8);
    assert!(by_worker.values().all(|count| *count == 25));
    assert!(store.integrity_check().unwrap().is_ok());

    store.checkpoint().unwrap();
    store
        .backup_to(temp.database("concurrent-backup.db"))
        .unwrap();

    let store2 = Arc::clone(&store);
    let store3 = Arc::clone(&store);
    let writer = thread::spawn(move || {
        for seq in 900..950 {
            store2
                .append_event(
                    "shared",
                    &event(seq, seq, "queue_move", json!({"toIndex": 1})),
                )
                .unwrap();
        }
    });
    let reader = thread::spawn(move || {
        let mut observed = 0usize;
        for _ in 0..100 {
            observed = observed.max(store3.events_for_session("shared").unwrap().len());
            assert!(store3.integrity_check().unwrap().is_ok());
        }
        observed
    });
    writer.join().unwrap();
    let observed = reader.join().unwrap();
    assert!(observed >= 200);
    assert_eq!(store.events_for_session("shared").unwrap().len(), 250);
}
