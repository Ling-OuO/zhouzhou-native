use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::Value;
use zhouzhou_application::{LastSession, RuntimePersistence, StoredSession};
use zhouzhou_configuration::{ConfigurationStore, SettingsDocument};
use zhouzhou_domain::{SongLibrary, StoredEvent};
use zhouzhou_event_store::{EventStore, SessionStatus};

pub struct SqlitePersistence {
    store: Arc<EventStore>,
    config: ConfigurationStore,
    data_dir: PathBuf,
    current_session_id: String,
    last: Option<LastSession>,
}

impl SqlitePersistence {
    pub fn new(
        store: Arc<EventStore>,
        data_dir: impl Into<PathBuf>,
        current_session_id: impl Into<String>,
    ) -> Result<Self, String> {
        let data_dir = data_dir.into();
        let config = ConfigurationStore::open(&data_dir).map_err(|error| error.to_string())?;
        Ok(Self {
            store,
            config,
            data_dir,
            current_session_id: current_session_id.into(),
            last: None,
        })
    }

    pub fn set_current_session(&mut self, session_id: impl Into<String>) {
        self.current_session_id = session_id.into();
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0)
    }

    fn archive_current(&self, at: i64) -> Result<(), String> {
        let Some(record) = self
            .store
            .get_session(&self.current_session_id)
            .map_err(|error| error.to_string())?
        else {
            return Ok(());
        };
        if record.status != SessionStatus::Archived {
            self.store
                .archive_session(&self.current_session_id, at)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

impl RuntimePersistence for SqlitePersistence {
    fn append_events(&mut self, session_id: &str, events: &[StoredEvent]) -> Result<(), String> {
        self.store
            .append_events(session_id, events)
            .map_err(|error| error.to_string())?;
        self.current_session_id = session_id.to_string();
        Ok(())
    }

    fn replace_session(&mut self, session_id: &str, events: &[StoredEvent]) -> Result<(), String> {
        let now = Self::now();
        self.archive_current(now)?;
        let created_at = events.first().map(|event| event.t).unwrap_or(now);
        if let Some(existing) = self
            .store
            .get_session(session_id)
            .map_err(|error| error.to_string())?
        {
            if existing.status == SessionStatus::Active
                && self
                    .store
                    .events_for_session(session_id)
                    .map_err(|e| e.to_string())?
                    .is_empty()
            {
                self.store
                    .append_events(session_id, events)
                    .map_err(|error| error.to_string())?;
                self.current_session_id = session_id.to_string();
                return Ok(());
            }
            return Err(format!("session already exists: {session_id}"));
        }
        self.store
            .create_session(session_id, created_at)
            .map_err(|error| error.to_string())?;
        self.store
            .append_events(session_id, events)
            .map_err(|error| error.to_string())?;
        self.current_session_id = session_id.to_string();
        Ok(())
    }

    fn set_last(&mut self, last: Option<&LastSession>) -> Result<(), String> {
        self.last = last.cloned();
        Ok(())
    }

    fn dismiss_last(&mut self, session_id: &str) -> Result<(), String> {
        let sessions = self.data_dir.join("sessions");
        fs::create_dir_all(&sessions).map_err(|error| error.to_string())?;
        fs::write(sessions.join(".last-dismissed"), session_id).map_err(|error| error.to_string())
    }

    fn save_settings(&mut self, settings: &Value) -> Result<(), String> {
        let document =
            SettingsDocument::from_value(settings.clone()).map_err(|error| error.to_string())?;
        self.config
            .save_settings(&document)
            .map_err(|error| error.to_string())?;
        self.store
            .save_settings(settings)
            .map_err(|error| error.to_string())
    }

    fn save_library(&mut self, library: &SongLibrary) -> Result<(), String> {
        let value = serde_json::to_value(library).map_err(|error| error.to_string())?;
        self.config
            .save_library(&value)
            .map_err(|error| error.to_string())?;
        self.store
            .save_library(&value)
            .map_err(|error| error.to_string())
    }

    fn session_exists(&self, session_id: &str) -> Result<bool, String> {
        self.store
            .get_session(session_id)
            .map(|session| session.is_some())
            .map_err(|error| error.to_string())
    }

    fn session_records(&self) -> Result<Vec<StoredSession>, String> {
        let sessions = self
            .store
            .list_sessions()
            .map_err(|error| error.to_string())?;
        let mut records = Vec::with_capacity(sessions.len());
        for session in sessions {
            let events = self
                .store
                .events_for_session(&session.id)
                .map_err(|error| error.to_string())?;
            records.push(StoredSession {
                session_id: session.id,
                created_at: session.created_at,
                started_at: session.started_at,
                ended_at: session.ended_at,
                status: session.status.as_str().to_string(),
                archived_at: session.archived_at,
                restored_from: session.restored_from,
                events,
            });
        }
        Ok(records)
    }

    fn delete_session_record(&mut self, session_id: &str) -> Result<bool, String> {
        if session_id == self.current_session_id {
            return Err("不能删除当前正在使用的场次".to_string());
        }
        self.store
            .delete_session(session_id)
            .map_err(|error| error.to_string())
    }
}

pub fn database_path(data_dir: &Path) -> PathBuf {
    data_dir.join("events.db")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use serde_json::json;
    use zhouzhou_application::{CoreRuntime, SystemRandom};
    use zhouzhou_domain::SongLibrary;

    use super::*;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new(name: &str) -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "zhouzhou-native-{name}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn runtime_with_store(temp: &TestDirectory, now: i64) -> (CoreRuntime, Arc<EventStore>) {
        let store = Arc::new(EventStore::open(database_path(&temp.0)).unwrap());
        let session_id = "2026-12-29_190000".to_string();
        let initial = StoredEvent {
            seq: 1,
            t: now,
            kind: "session_new".to_string(),
            p: json!({"sessionId": session_id, "startedAt": now}),
        };
        store.create_session(&session_id, now).unwrap();
        store.append_event(&session_id, &initial).unwrap();
        let persistence =
            SqlitePersistence::new(store.clone(), &temp.0, session_id.clone()).unwrap();
        let runtime = CoreRuntime::from_parts(
            json!({}),
            json!({}),
            SongLibrary::default(),
            vec![initial],
            session_id,
            None,
            Box::new(SystemRandom),
            Some(Box::new(persistence)),
        );
        (runtime, store)
    }

    #[test]
    fn runtime_manages_sessions_against_sqlite_store() {
        let temp = TestDirectory::new("session-manager");
        let now = 1_800_000_000_000i64;
        let (mut runtime, store) = runtime_with_store(&temp, now);
        runtime
            .perform_action("addSong", json!({"value": "晴天"}), now + 1_000)
            .unwrap();
        runtime
            .perform_action("F1", json!({}), now + 2_000)
            .unwrap();
        runtime
            .perform_action("F1", json!({}), now + 5_000)
            .unwrap();

        let original = runtime.session_id().to_string();
        let new_session = runtime.new_session(now + 60_000).unwrap();
        assert_ne!(new_session, original);
        let sessions = runtime.managed_sessions(now + 60_000).unwrap();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].session_id, new_session);
        assert!(sessions[0].current && !sessions[0].can_delete);
        let old = sessions
            .iter()
            .find(|session| session.session_id == original)
            .unwrap();
        assert!(old.can_restore && old.can_delete);
        assert_eq!(old.summary.sung, 1);

        let export = runtime.export_session(&original, now + 61_000).unwrap();
        assert_eq!(export.session.session_id, original);
        assert!(export.events.len() >= 4);
        assert!(export.recap.contains("晴天"));

        let restored = runtime
            .restore_session_from(&original, now + 62_000)
            .unwrap();
        assert_ne!(restored, new_session);
        assert_eq!(runtime.session_id(), restored);
        let sessions = runtime.managed_sessions(now + 62_000).unwrap();
        assert_eq!(sessions[0].session_id, restored);
        assert_eq!(
            sessions[0].restored_from.as_deref(),
            Some(original.as_str())
        );
        assert_eq!(sessions.len(), 3);
        let stats = runtime.statistics(now + 62_000).unwrap();
        assert_eq!(stats.total_sung, 1);

        assert!(runtime.delete_session(&restored, now + 63_000).is_err());
        runtime.delete_session(&new_session, now + 63_000).unwrap();
        assert!(store.get_session(&new_session).unwrap().is_none());
        assert!(runtime
            .managed_sessions(now + 63_000)
            .unwrap()
            .iter()
            .all(|session| session.session_id != new_session));
    }
}
