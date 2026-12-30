use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;
use zhouzhou_application::SessionSummary;
use zhouzhou_configuration::{ConfigurationStore, MigrationOptions, MigrationStatus};
use zhouzhou_domain::{js, SongLibrary, StoredEvent};
use zhouzhou_event_store::EventStore;

use zhouzhou_application::LastSession;

#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("configuration error: {0}")]
    Configuration(String),
    #[error("event store error: {0}")]
    EventStore(String),
}

impl From<zhouzhou_configuration::ConfigurationError> for BootstrapError {
    fn from(error: zhouzhou_configuration::ConfigurationError) -> Self {
        Self::Configuration(error.to_string())
    }
}

impl From<zhouzhou_event_store::EventStoreError> for BootstrapError {
    fn from(error: zhouzhou_event_store::EventStoreError) -> Self {
        Self::EventStore(error.to_string())
    }
}

pub struct Bootstrapped {
    pub settings: Value,
    pub defaults: Value,
    pub library: SongLibrary,
    pub events: Vec<StoredEvent>,
    pub session_id: String,
    pub last: Option<LastSession>,
    pub imported_files: usize,
    pub migration_message: Option<String>,
}

pub struct BootstrapOptions {
    pub raw_data: Option<PathBuf>,
    pub now: i64,
}

fn ensure_shutdown_marker(data_dir: &Path) -> Result<(), std::io::Error> {
    let marker = data_dir.join(".running");
    if marker.exists() {
        let log = data_dir.join("crash-recovery.log");
        let previous = fs::read_to_string(&marker).unwrap_or_default();
        let message = format!(
            "{} previous run did not shut down cleanly: {}\n",
            zhouzhou_application::session_id_for(zhouzhou_now()),
            previous.trim()
        );
        let mut existing = fs::read_to_string(&log).unwrap_or_default();
        existing.push_str(&message);
        fs::write(log, existing)?;
        fs::remove_file(&marker)?;
    }
    fs::create_dir_all(data_dir)?;
    fs::write(
        &marker,
        format!("pid={} started={}\n", std::process::id(), zhouzhou_now()),
    )
}

fn zhouzhou_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn default_settings() -> Value {
    serde_json::json!({
        "anchor": {},
        "layout": serde_json::from_str::<Value>(include_str!("../../../assets/default-layout.json")).expect("bundled layout"),
        "acceptRequests": true,
        "reviewEnabled": true,
        "autoApproveLevel": 5,
        "autoApproveEnabled": true,
        "queueMax": 0,
        "perUserQueueMax": 3,
        "duplicatePolicy": "allow",
        "autoStartOnLive": true,
        "statusTexts": {
            "idle": "待唱",
            "singing": "唱歌中",
            "break": "中场休息",
            "empty": "当前无歌曲排队",
            "prestream": "未开播",
            "ended": "已结束"
        },
        "overlayFit": true,
        "undoLevels": 1,
        "hotkeys": {
            "startNext": "F1",
            "break": "F2",
            "draw": "F3",
            "undo": "F4",
            "resingOrSkip": "F5",
            "approve": "F6",
            "reject": "F7",
            "toggleHidden": "F9"
        },
        "style": {
            "font": "",
            "colorTitle": "#ffffff",
            "colorText": "#ffffff",
            "colorAccent": "#ffd166",
            "colorBg": "rgba(0,0,0,0.35)",
            "opacity": 1,
            "cardRadius": 18,
            "statusFont": "",
            "statusWeight": 700,
            "statusColor": "#ffd166"
        }
    })
}

fn random_secret() -> String {
    let mut bytes = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut bytes);
    let mut result = String::from("bs-");
    for byte in bytes {
        result.push_str(&format!("{byte:02x}"));
    }
    result
}

fn finish_settings(mut settings: Value) -> Value {
    if !settings.is_object() {
        settings = serde_json::json!({});
    }
    let object = settings.as_object_mut().unwrap();
    let defaults = default_settings();
    for key in ["anchor", "style", "hotkeys", "layout", "statusTexts"] {
        let Some(default_value) = defaults.get(key) else {
            continue;
        };
        let entry = object
            .entry(key.to_string())
            .or_insert_with(|| default_value.clone());
        if let (Some(target), Some(default_object)) =
            (entry.as_object_mut(), default_value.as_object())
        {
            for (key, value) in default_object {
                target.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    for key in [
        "acceptRequests",
        "reviewEnabled",
        "autoApproveLevel",
        "autoApproveEnabled",
        "queueMax",
        "perUserQueueMax",
        "duplicatePolicy",
        "autoStartOnLive",
        "overlayFit",
        "undoLevels",
    ] {
        if let Some(value) = defaults.get(key) {
            object
                .entry(key.to_string())
                .or_insert_with(|| value.clone());
        }
    }
    if !object
        .get("dyhubSecret")
        .is_some_and(|secret| js::truthy(Some(secret)))
    {
        object.insert("dyhubSecret".to_string(), Value::String(random_secret()));
    }
    settings
}

fn configured_raw_data(raw: &Path) -> Option<PathBuf> {
    zhouzhou_configuration::detect_raw_data(raw)
        .ok()
        .map(|layout| layout.root)
}

fn configure_and_migrate(
    data_dir: &Path,
    raw_data: Option<PathBuf>,
    now: i64,
) -> Result<(Value, Value, SongLibrary, Option<String>, usize), BootstrapError> {
    let store = ConfigurationStore::open(data_dir)?;
    let mut message = None;
    if let Some(ref raw) = raw_data {
        let status = zhouzhou_configuration::inspect_migration(data_dir)
            .map_err(|error| BootstrapError::Configuration(error.to_string()))?;
        match status {
            MigrationStatus::NotMigrated => {
                let options = MigrationOptions {
                    migration_id: None,
                    created_at_ms: Some(now),
                };
                let report =
                    zhouzhou_configuration::migrate_from_raw_with_options(raw, data_dir, &options)?;
                message = Some(format!(
                    "migrated {} files and {} sessions",
                    report.files_copied, report.sessions_copied
                ));
            }
            MigrationStatus::Migrated(marker) => {
                message = Some(format!(
                    "existing migration {} ({})",
                    marker.migration_id, marker.source_fingerprint
                ));
            }
            MigrationStatus::TargetNotEmpty(_) => {
                message = Some(
                    "existing data directory retained; raw data was not overwritten".to_string(),
                );
            }
        }
        let _ = store;
    }
    let defaults = store
        .load_default_settings()?
        .map(|document| document.into_value())
        .unwrap_or_else(default_settings);
    let settings_path = store.settings_path();
    let settings = if settings_path.exists() {
        finish_settings(store.load_settings()?.into_value())
    } else {
        finish_settings(defaults.clone())
    };
    let library_value = store
        .load_optional_library()?
        .unwrap_or_else(|| serde_json::json!({"songs": []}));
    let library: SongLibrary = serde_json::from_value(library_value)
        .map_err(|error| BootstrapError::Configuration(error.to_string()))?;
    let imported_files = if raw_data.is_some() {
        count_files(&data_dir.join("sessions"))
    } else {
        0
    };
    Ok((settings, defaults, library, message, imported_files))
}

fn count_files(directory: &Path) -> usize {
    fs::read_dir(directory)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| {
                    if entry.path().is_dir() {
                        count_files(&entry.path())
                    } else {
                        1
                    }
                })
                .sum()
        })
        .unwrap_or(0)
}

pub fn parse_jsonl_events(path: &Path) -> Vec<StoredEvent> {
    fs::read_to_string(path)
        .ok()
        .map(|text| {
            text.lines()
                .filter(|line| !line.trim().is_empty())
                .filter_map(|line| serde_json::from_str::<StoredEvent>(line).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn session_id_from_events(events: &[StoredEvent], fallback: &str) -> String {
    events
        .first()
        .and_then(|event| event.p.get("sessionId"))
        .map(|value| js::string(Some(value)))
        .unwrap_or_else(|| fallback.to_string())
}

struct ImportedJsonl {
    session_id: String,
    events: Vec<StoredEvent>,
}

fn list_jsonl(directory: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("jsonl"))
                .collect()
        })
        .unwrap_or_default();
    paths.sort();
    paths
}

fn import_jsonl_sessions(
    store: &EventStore,
    data_dir: &Path,
    now: i64,
) -> Result<(), BootstrapError> {
    if store.latest_active_session()?.is_some() || !store.list_sessions()?.is_empty() {
        return Ok(());
    }
    let current_dir = data_dir.join("sessions");
    let archive_dir = current_dir.join("archive");
    let mut imported = Vec::<ImportedJsonl>::new();
    for path in list_jsonl(&archive_dir) {
        let events = parse_jsonl_events(&path);
        if events.is_empty() {
            continue;
        }
        let fallback = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("archived");
        let session_id = session_id_from_events(&events, fallback).to_string();
        imported.push(ImportedJsonl { session_id, events });
    }
    if imported.is_empty() {
        return Ok(());
    }
    let mut seen = HashSet::new();
    for item in imported {
        let base_id = item.session_id.clone();
        let mut id = item.session_id;
        let mut suffix = 2;
        while !seen.insert(id.clone()) || store.get_session(&id)?.is_some() {
            id = format!("{}_{}", base_id, suffix);
            suffix += 1;
        }
        let created = item.events.first().map(|event| event.t).unwrap_or(now);
        store.create_session(&id, created)?;
        store.append_events(&id, &item.events)?;
        store.archive_session(&id, now)?;
    }
    Ok(())
}

fn archive_jsonl_file(data_dir: &Path, path: &Path) -> Result<PathBuf, std::io::Error> {
    let archive_dir = data_dir.join("sessions").join("archive");
    fs::create_dir_all(&archive_dir)?;
    let filename = path.file_name().unwrap_or_default();
    let destination = archive_dir.join(filename);
    if path != destination.as_path() {
        if destination.exists() {
            let timestamp = zhouzhou_application::session_id_for(zhouzhou_now());
            let alt = archive_dir.join(format!("{timestamp}_{}", filename.to_string_lossy()));
            fs::rename(path, alt)?;
        } else {
            fs::rename(path, destination)?;
        }
    }
    Ok(archive_dir)
}

fn bootstrap_database(
    data_dir: &Path,
    settings: Value,
    library: SongLibrary,
    now: i64,
) -> Result<(Vec<StoredEvent>, String, usize), BootstrapError> {
    let database_path = data_dir.join("events.db");
    let store = EventStore::open(&database_path)?;
    import_jsonl_sessions(&store, data_dir, now)?;
    if let Some(active) = store.latest_active_session()? {
        let events = store.events_for_session(&active.id)?;
        let fresh = events
            .last()
            .is_some_and(|event| event.kind != "session_end" && now - event.t < 2 * 60 * 60 * 1000);
        if fresh {
            return Ok((events, active.id, 0));
        }
        store.archive_session(&active.id, now)?;
    }
    let current_dir = data_dir.join("sessions");
    let active_paths = list_jsonl(&current_dir);
    let mut imported_active = None;
    if let Some(path) = active_paths.last().cloned() {
        let events = parse_jsonl_events(&path);
        if !events.is_empty() {
            let fallback = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("restored");
            let session_id = session_id_from_events(&events, fallback);
            let last = events.last();
            let fresh = last.is_some_and(|event| {
                event.kind != "session_end" && now - event.t < 2 * 60 * 60 * 1000
            });
            if fresh {
                let created = events.first().map(|event| event.t).unwrap_or(now);
                store.create_session(&session_id, created)?;
                store.append_events(&session_id, &events)?;
                imported_active = Some((events, session_id));
            } else {
                let mut id = session_id.clone();
                let mut suffix = 2;
                while store.get_session(&id)?.is_some() {
                    id = format!("{}_{}", session_id, suffix);
                    suffix += 1;
                }
                let created = events.first().map(|event| event.t).unwrap_or(now);
                store.create_session(&id, created)?;
                store.append_events(&id, &events)?;
                store.archive_session(&id, now)?;
                let _ = archive_jsonl_file(data_dir, &path);
            }
        }
    }
    if let Some(active) = imported_active {
        return Ok((active.0, active.1, active_paths.len()));
    }

    let base_session_id = zhouzhou_application::session_id_for(now);
    let mut session_id = base_session_id.clone();
    let mut suffix = 2;
    while store.get_session(&session_id)?.is_some() {
        session_id = format!("{base_session_id}_{suffix}");
        suffix += 1;
    }
    let initial = StoredEvent {
        seq: 1,
        t: now,
        kind: "session_new".to_string(),
        p: serde_json::json!({"sessionId": session_id, "startedAt": now}),
    };
    store.create_session(&session_id, now)?;
    store.append_event(&session_id, &initial)?;
    store.save_settings(&settings)?;
    let library_value = serde_json::to_value(&library)
        .map_err(|error| BootstrapError::Configuration(error.to_string()))?;
    store.save_library(&library_value)?;
    Ok((vec![initial], session_id, active_paths.len()))
}

fn last_session_for(
    store: &EventStore,
    data_dir: &Path,
    events: &[StoredEvent],
    _now: i64,
) -> Option<LastSession> {
    let dismissed = fs::read_to_string(data_dir.join("sessions/.last-dismissed"))
        .unwrap_or_default()
        .trim()
        .to_string();
    for record in store.list_sessions().ok().unwrap_or_default() {
        if record.status != zhouzhou_event_store::SessionStatus::Archived || record.id == dismissed
        {
            continue;
        }
        let Ok(archived_events) = store.events_for_session(&record.id) else {
            continue;
        };
        if archived_events.is_empty() {
            continue;
        }
        let summary = summarize_events(&archived_events);
        if summary.sung <= 0 && summary.total_ms <= 0 {
            continue;
        }
        return Some(LastSession {
            session_id: record.id,
            summary,
            events: archived_events,
        });
    }
    let archived = list_jsonl(&data_dir.join("sessions").join("archive"));
    let mut candidates: Vec<(PathBuf, Vec<StoredEvent>)> = archived
        .into_iter()
        .rev()
        .map(|path| {
            let events = parse_jsonl_events(&path);
            (path, events)
        })
        .filter(|(_, events)| !events.is_empty())
        .collect();
    if candidates.is_empty() && !events.is_empty() {
        candidates.push((data_dir.join("sessions/current"), events.to_vec()));
    }
    for (path, events) in candidates {
        let fallback = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("session");
        let session_id = session_id_from_events(&events, fallback);
        if session_id == dismissed {
            continue;
        }
        let summary = summarize_events(&events);
        if summary.sung <= 0 && summary.total_ms <= 0 {
            continue;
        }
        return Some(LastSession {
            session_id,
            events,
            summary,
        });
    }
    None
}

fn summarize_events(events: &[StoredEvent]) -> SessionSummary {
    zhouzhou_application::summarize(events)
}

pub fn bootstrap(
    data_dir: &Path,
    options: BootstrapOptions,
) -> Result<Bootstrapped, BootstrapError> {
    fs::create_dir_all(data_dir)?;
    let raw_data = options.raw_data.as_deref().and_then(configured_raw_data);
    let (settings, defaults, library, migration_message, imported_files) =
        configure_and_migrate(data_dir, raw_data, options.now)?;
    ensure_shutdown_marker(data_dir)?;
    let (events, session_id, _) =
        bootstrap_database(data_dir, settings.clone(), library.clone(), options.now)?;
    let database = EventStore::open(data_dir.join("events.db"))?;
    let last = last_session_for(&database, data_dir, &events, options.now);
    Ok(Bootstrapped {
        settings,
        defaults,
        library,
        events,
        session_id,
        last,
        imported_files,
        migration_message,
    })
}
