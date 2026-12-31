use std::{
    collections::HashMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex, Weak},
    time::{Duration, Instant},
};

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex as AsyncMutex;
use zhouzhou_application::CoreRuntime;
use zhouzhou_domain::Song;
use zhouzhou_lyrics_provider::{
    parse_lrc, DurationResolution, LyricLine, LyricsDocument, LyricsLookup, LyricsStatus,
    ProviderAttempt, SongMetadata, SongQuery,
};

use crate::{now_ms, ServerContext};

const PRESETS_CONFIG: &str = include_str!("../../../assets/lyrics-overlay/presets.json");
const RESOLVE_IDEMPOTENCY_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_IDEMPOTENCY_KEY_CHARS: usize = 128;
const LOCAL_LYRICS_FILE: &str = "local-lyrics.json";
const LOCAL_LYRICS_BACKUP_FILE: &str = "local-lyrics.json.bak";
const LOCAL_LYRICS_MAX_ENTRIES: usize = 200;
const LOCAL_LYRICS_MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const LOCAL_LYRICS_MAX_TEXT_BYTES: usize = 256 * 1024;
const LOCAL_LYRICS_MAX_LINES: usize = 4000;
const LOCAL_LYRICS_MAX_FILENAME_CHARS: usize = 120;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalLyricsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    entries: Vec<LocalLyricsEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalLyricsEntry {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    session_id: String,
    item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    song_id: Option<String>,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filename: Option<String>,
    imported_at_ms: i64,
    #[serde(default)]
    revision: u64,
    document: LyricsDocument,
}

enum LocalFileRead {
    Missing,
    Ok(LocalLyricsFile),
    TooLarge(u64),
    Corrupt(String),
    Io(String),
}

impl LocalFileRead {
    fn error_reason(&self) -> Option<String> {
        match self {
            Self::Missing => None,
            Self::Ok(_) => None,
            Self::TooLarge(bytes) => Some(format!(
                "file is {bytes} bytes, exceeding the {LOCAL_LYRICS_MAX_FILE_BYTES} byte limit"
            )),
            Self::Corrupt(error) => Some(format!("invalid JSON: {error}")),
            Self::Io(error) => Some(format!("read failed: {error}")),
        }
    }

    fn error_status(&self) -> &'static str {
        match self {
            Self::TooLarge(_) => "over-limit",
            Self::Corrupt(_) => "corrupt",
            Self::Io(_) => "io-error",
            Self::Missing | Self::Ok(_) => "empty",
        }
    }
}

#[derive(Clone, Debug)]
struct LocalLyricsLoad {
    entries: Vec<LocalLyricsEntry>,
    revision: u64,
    status: &'static str,
    detail: Option<String>,
}

#[derive(Debug)]
enum LocalSaveError {
    LimitExceeded { bytes: u64 },
    Unscoped,
    Unreadable(String),
    Io(String),
}

impl LocalSaveError {
    fn code(&self) -> &'static str {
        match self {
            Self::LimitExceeded { .. } => "local_lyrics_limit_exceeded",
            Self::Unscoped => "session_id_required",
            Self::Unreadable(_) => "local_lyrics_store_unreadable",
            Self::Io(_) => "local_lyrics_save_failed",
        }
    }

    fn message(&self) -> String {
        match self {
            Self::LimitExceeded { bytes } => format!(
                "本地歌词存储将超过 {} MiB 上限（序列化后 {bytes} 字节），已拒绝写入并保留原文件",
                LOCAL_LYRICS_MAX_FILE_BYTES / (1024 * 1024)
            ),
            Self::Unscoped => "本地歌词必须携带场次 sessionId，已拒绝写入".to_string(),
            Self::Unreadable(detail) => {
                format!("本地歌词存储文件损坏或不可读（{detail}），已拒绝覆盖以保护已保存内容")
            }
            Self::Io(detail) => format!("本地歌词保存失败：{detail}"),
        }
    }
}

pub(crate) struct LocalLyricsStore {
    directory: PathBuf,
    lock: StdMutex<()>,
}

impl LocalLyricsStore {
    pub(crate) fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
            lock: StdMutex::new(()),
        }
    }

    fn path(&self) -> PathBuf {
        self.directory.join(LOCAL_LYRICS_FILE)
    }

    fn backup_path(&self) -> PathBuf {
        self.directory.join(LOCAL_LYRICS_BACKUP_FILE)
    }

    fn read_path(path: &Path) -> LocalFileRead {
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => return LocalFileRead::Missing,
            Err(error) => return LocalFileRead::Io(error.to_string()),
        };
        if metadata.len() > LOCAL_LYRICS_MAX_FILE_BYTES {
            return LocalFileRead::TooLarge(metadata.len());
        }
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return LocalFileRead::Missing,
            Err(error) => return LocalFileRead::Io(error.to_string()),
        };
        if bytes.len() as u64 > LOCAL_LYRICS_MAX_FILE_BYTES {
            return LocalFileRead::TooLarge(bytes.len() as u64);
        }
        let mut parsed = match serde_json::from_slice::<LocalLyricsFile>(&bytes) {
            Ok(parsed) => parsed,
            Err(error) => return LocalFileRead::Corrupt(error.to_string()),
        };
        if parsed.entries.len() > LOCAL_LYRICS_MAX_ENTRIES {
            parsed.entries.truncate(LOCAL_LYRICS_MAX_ENTRIES);
        }
        LocalFileRead::Ok(parsed)
    }

    fn load_unlocked(&self) -> LocalLyricsLoad {
        match Self::read_path(&self.path()) {
            LocalFileRead::Ok(file) => LocalLyricsLoad {
                entries: file.entries,
                revision: file.revision,
                status: "ok",
                detail: None,
            },
            LocalFileRead::Missing => match Self::read_path(&self.backup_path()) {
                LocalFileRead::Ok(file) => LocalLyricsLoad {
                    entries: file.entries,
                    revision: file.revision,
                    status: "backup",
                    detail: Some("main file missing; backup used".to_string()),
                },
                LocalFileRead::Missing => LocalLyricsLoad {
                    entries: Vec::new(),
                    revision: 0,
                    status: "empty",
                    detail: None,
                },
                error => LocalLyricsLoad {
                    entries: Vec::new(),
                    revision: 0,
                    status: error.error_status(),
                    detail: Some(format!(
                        "main file missing; backup {}",
                        error.error_reason().unwrap_or_default()
                    )),
                },
            },
            error => {
                let main_reason = error.error_reason().unwrap_or_default();
                match Self::read_path(&self.backup_path()) {
                    LocalFileRead::Ok(file) => LocalLyricsLoad {
                        entries: file.entries,
                        revision: file.revision,
                        status: "backup",
                        detail: Some(format!("main {main_reason}; backup used")),
                    },
                    _ => LocalLyricsLoad {
                        entries: Vec::new(),
                        revision: 0,
                        status: error.error_status(),
                        detail: Some(format!("main {main_reason}; backup unavailable")),
                    },
                }
            }
        }
    }

    fn load(&self) -> LocalLyricsLoad {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.load_unlocked()
    }

    fn load_for_write(&self) -> Result<LocalLyricsFile, String> {
        match Self::read_path(&self.path()) {
            LocalFileRead::Ok(file) => Ok(file),
            LocalFileRead::Missing => match Self::read_path(&self.backup_path()) {
                LocalFileRead::Ok(file) => Ok(file),
                LocalFileRead::Missing => Ok(LocalLyricsFile {
                    version: 3,
                    revision: 0,
                    entries: Vec::new(),
                }),
                error => Err(error
                    .error_reason()
                    .unwrap_or_else(|| "backup unreadable".to_string())),
            },
            error => Err(error
                .error_reason()
                .unwrap_or_else(|| "main unreadable".to_string())),
        }
    }

    fn write_payload(&self, payload: &[u8]) -> Result<(), String> {
        fs::create_dir_all(&self.directory).map_err(|error| error.to_string())?;
        let temporary = self.directory.join(format!(
            ".{LOCAL_LYRICS_FILE}.{}.{}.tmp",
            std::process::id(),
            now_ms()
        ));
        fs::write(&temporary, payload).map_err(|error| error.to_string())?;
        let target = self.path();
        let backup = self.backup_path();
        let had_target = target.exists();
        if had_target {
            let _ = fs::remove_file(&backup);
            if let Err(error) = fs::rename(&target, &backup) {
                let _ = fs::remove_file(&temporary);
                return Err(error.to_string());
            }
        }
        if let Err(error) = fs::rename(&temporary, &target) {
            let _ = fs::remove_file(&temporary);
            if had_target {
                let _ = fs::rename(&backup, &target);
            }
            return Err(error.to_string());
        }
        Ok(())
    }

    fn find(&self, current: &CurrentSongQuery) -> Option<LocalLyricsEntry> {
        let session_id = current
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|session_id| !session_id.is_empty())?;
        let item_id = current.item_id.as_deref()?;
        self.load().entries.into_iter().find(|entry| {
            entry.session_id == session_id
                && entry.item_id == item_id
                && crate::normalize_title(&entry.title)
                    == crate::normalize_title(&current.query.title)
                && match (&current.bound_song_id, &entry.song_id) {
                    (Some(current_song), Some(saved_song)) => current_song == saved_song,
                    (None, Some(_)) => false,
                    (Some(_), None) => {
                        current.raw_song_id.is_none() && current.binding == "selected_candidate"
                    }
                    (None, None) => true,
                }
        })
    }

    fn save(&self, entry: LocalLyricsEntry) -> Result<u64, LocalSaveError> {
        if entry.session_id.trim().is_empty() {
            return Err(LocalSaveError::Unscoped);
        }
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let file = self.load_for_write().map_err(LocalSaveError::Unreadable)?;
        self.save_unlocked(file, entry)
    }

    fn migrate_unbound_to_song(
        &self,
        session_id: &str,
        item_id: &str,
        title: &str,
        song_id: &str,
    ) -> Result<bool, LocalSaveError> {
        let session_id = session_id.trim();
        let item_id = item_id.trim();
        let song_id = song_id.trim();
        if session_id.is_empty() || item_id.is_empty() || song_id.is_empty() {
            return Ok(false);
        }
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let file = self.load_for_write().map_err(LocalSaveError::Unreadable)?;
        let Some(mut entry) = file
            .entries
            .iter()
            .find(|entry| {
                entry.session_id == session_id
                    && entry.item_id == item_id
                    && entry.song_id.is_none()
                    && crate::normalize_title(&entry.title) == crate::normalize_title(title)
            })
            .cloned()
        else {
            return Ok(false);
        };
        entry.song_id = Some(song_id.to_string());
        self.save_unlocked(file, entry)?;
        Ok(true)
    }

    fn save_unlocked(
        &self,
        mut file: LocalLyricsFile,
        mut entry: LocalLyricsEntry,
    ) -> Result<u64, LocalSaveError> {
        if entry.session_id.trim().is_empty() {
            return Err(LocalSaveError::Unscoped);
        }
        file.entries.retain(|existing| {
            !(existing.session_id == entry.session_id && existing.item_id == entry.item_id)
        });
        let max_revision = file
            .entries
            .iter()
            .map(|existing| existing.revision)
            .max()
            .unwrap_or(0);
        let next_revision = file.revision.max(max_revision).saturating_add(1);
        file.revision = next_revision;
        entry.revision = next_revision;
        file.entries.push(entry);
        if file.entries.len() > LOCAL_LYRICS_MAX_ENTRIES {
            let excess = file.entries.len() - LOCAL_LYRICS_MAX_ENTRIES;
            let mut remaining = excess;
            let mut index = 0;
            while remaining > 0 && index < file.entries.len() {
                if !file.entries[index].session_id.is_empty() {
                    file.entries.remove(index);
                    remaining -= 1;
                } else {
                    index += 1;
                }
            }
            while remaining > 0 {
                file.entries.remove(0);
                remaining -= 1;
            }
        }
        file.version = 3;
        let payload = serde_json::to_vec_pretty(&file).map_err(|error| {
            LocalSaveError::Io(format!("serialize local lyrics failed: {error}"))
        })?;
        if payload.len() as u64 > LOCAL_LYRICS_MAX_FILE_BYTES {
            return Err(LocalSaveError::LimitExceeded {
                bytes: payload.len() as u64,
            });
        }
        self.write_payload(&payload).map_err(LocalSaveError::Io)?;
        Ok(next_revision)
    }

    pub(crate) fn item_revision(&self, session_id: Option<&str>, item_id: Option<&str>) -> u64 {
        let Some(session_id) = session_id.map(str::trim).filter(|id| !id.is_empty()) else {
            return 0;
        };
        let Some(item_id) = item_id else {
            return 0;
        };
        self.load()
            .entries
            .into_iter()
            .find(|entry| entry.session_id == session_id && entry.item_id == item_id)
            .map(|entry| entry.revision)
            .unwrap_or(0)
    }

    pub(crate) fn global_revision(&self) -> u64 {
        self.load().revision
    }

    pub(crate) fn status(&self) -> (String, Option<String>) {
        let load = self.load();
        (load.status.to_string(), load.detail)
    }
}

pub(crate) struct ResolveCache {
    entries: StdMutex<HashMap<String, ResolveCacheEntry>>,
    locks: StdMutex<HashMap<String, Weak<AsyncMutex<()>>>>,
}

struct ResolveCacheEntry {
    fingerprint: String,
    status: StatusCode,
    body: Value,
    stored_at: Instant,
}

enum CachedResolve {
    Hit(StatusCode, Value),
    Conflict,
    Miss,
}

impl ResolveCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: StdMutex::new(HashMap::new()),
            locks: StdMutex::new(HashMap::new()),
        }
    }

    fn prune(entries: &mut HashMap<String, ResolveCacheEntry>) {
        entries.retain(|_, entry| entry.stored_at.elapsed() < RESOLVE_IDEMPOTENCY_TTL);
    }

    fn key_lock(&self, key: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = locks.get(key).and_then(Weak::upgrade) {
            return existing;
        }
        let lock = Arc::new(AsyncMutex::new(()));
        locks.insert(key.to_string(), Arc::downgrade(&lock));
        lock
    }

    fn lookup(&self, key: &str, fingerprint: &str) -> CachedResolve {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune(&mut entries);
        match entries.get(key) {
            Some(entry) if entry.fingerprint == fingerprint => {
                CachedResolve::Hit(entry.status, entry.body.clone())
            }
            Some(_) => CachedResolve::Conflict,
            None => CachedResolve::Miss,
        }
    }

    fn store(&self, key: &str, fingerprint: &str, status: StatusCode, body: &Value) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune(&mut entries);
        entries.insert(
            key.to_string(),
            ResolveCacheEntry {
                fingerprint: fingerprint.to_string(),
                status,
                body: body.clone(),
                stored_at: Instant::now(),
            },
        );
    }
}

pub(crate) async fn lyrics_config() -> Response {
    match serde_json::from_str::<Value>(PRESETS_CONFIG) {
        Ok(config) => Json(config).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": "invalid lyrics presets config"})),
        )
            .into_response(),
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LyricsQuery {
    title: Option<String>,
    artist: Option<String>,
    duration_ms: Option<u64>,
    duration_source: Option<String>,
    ncm_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResolveRequest {
    session_id: Option<String>,
    item_id: Option<String>,
    song_id: Option<String>,
    candidate_song_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    expected_revision: Option<u64>,
    idempotency_key: Option<String>,
}

impl ResolveRequest {
    fn has_explicit_identity(&self) -> bool {
        self.session_id.is_some()
            || self.item_id.is_some()
            || self.song_id.is_some()
            || self.candidate_song_id.is_some()
            || self.title.is_some()
            || self.artist.is_some()
            || self.expected_revision.is_some()
    }
}

fn trimmed_option(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn normalize_resolve_key(value: Option<&str>) -> Result<Option<String>, &'static str> {
    let Some(value) = value else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_IDEMPOTENCY_KEY_CHARS {
        return Err("idempotency key is too long");
    }
    if trimmed.chars().any(char::is_control) {
        return Err("idempotency key contains control characters");
    }
    Ok(Some(trimmed.to_string()))
}

struct CurrentSongQuery {
    query: SongQuery,
    session_id: Option<String>,
    item_id: Option<String>,
    raw_song_id: Option<String>,
    credit_artist: Option<String>,
    bound_song_id: Option<String>,
    binding: &'static str,
    inferred: bool,
    selected_candidate: Option<String>,
    candidates: Vec<CandidateInfo>,
    blocked_lookup: Option<&'static str>,
    writeback_block: Option<&'static str>,
}

#[derive(Clone, Debug)]
struct CandidateInfo {
    song_id: String,
    title: String,
    artist: Option<String>,
    duration_ms: Option<u64>,
    aliases: Vec<String>,
    ncm_id: Option<String>,
}

impl CandidateInfo {
    fn from_song(song: &Song) -> Self {
        let (duration_ms, _) = duration_fields(song);
        Self {
            song_id: song.id.clone(),
            title: song.title.clone(),
            artist: song_artist(song),
            duration_ms,
            aliases: song.aliases().map(str::to_string).collect(),
            ncm_id: song.ncm_id().map(str::to_string),
        }
    }

    fn to_json(&self, selected: bool) -> Value {
        json!({
            "songId": self.song_id,
            "title": self.title,
            "artist": self.artist,
            "durationMs": self.duration_ms,
            "aliases": self.aliases,
            "ncmId": self.ncm_id,
            "selected": selected,
        })
    }
}

impl CurrentSongQuery {
    fn empty() -> Self {
        Self {
            query: SongQuery::default(),
            session_id: None,
            item_id: None,
            raw_song_id: None,
            credit_artist: None,
            bound_song_id: None,
            binding: "none",
            inferred: false,
            selected_candidate: None,
            candidates: Vec::new(),
            blocked_lookup: None,
            writeback_block: None,
        }
    }
}

fn song_artist(song: &Song) -> Option<String> {
    song.extra
        .get("artist")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|artist| !artist.is_empty())
        .map(str::to_string)
}

fn duration_fields(song: &Song) -> (Option<u64>, Option<String>) {
    let duration_ms = song.duration_ms();
    let duration_source = duration_ms.map(|_| {
        let source = song.duration_source().trim();
        if source.is_empty() || source == "unknown" {
            "library".to_string()
        } else {
            source.to_string()
        }
    });
    (duration_ms, duration_source)
}

fn bound_query(song: &Song, title: String, fallback_artist: Option<String>) -> SongQuery {
    let (duration_ms, duration_source) = duration_fields(song);
    SongQuery {
        title,
        artist: song_artist(song).or(fallback_artist),
        duration_ms,
        duration_source,
        aliases: song.aliases().map(str::to_string).collect(),
        ncm_id: song.ncm_id().map(str::to_string),
    }
}

fn artist_tokens(value: &str) -> Vec<String> {
    value
        .split(|character: char| {
            matches!(character, '/' | '&' | ',' | ';' | '、' | '，' | '；' | '|')
        })
        .map(normalized_artist)
        .filter(|token| !token.is_empty())
        .collect()
}

fn artist_matches(credit_artist: &str, candidate_artist: &str) -> bool {
    let credit = normalized_artist(credit_artist);
    let candidate = normalized_artist(candidate_artist);
    if credit.is_empty() || candidate.is_empty() {
        return false;
    }
    if credit == candidate {
        return true;
    }
    let credit_tokens = artist_tokens(credit_artist);
    let candidate_tokens = artist_tokens(candidate_artist);
    credit_tokens
        .iter()
        .any(|token| candidate_tokens.contains(token))
}

fn build_current_query(runtime: &CoreRuntime, state: &Value) -> CurrentSongQuery {
    let session_id = Some(runtime.session_id().to_string());
    let Some(current) = state.get("current").filter(|value| !value.is_null()) else {
        return CurrentSongQuery {
            session_id,
            ..CurrentSongQuery::empty()
        };
    };
    if current.get("kind").and_then(Value::as_str) != Some("song") {
        return CurrentSongQuery {
            session_id,
            ..CurrentSongQuery::empty()
        };
    }
    let item_id = current
        .get("itemId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let current_title = current
        .get("title")
        .and_then(Value::as_str)
        .or_else(|| current.get("value").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    let song_id = current
        .get("songId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let credit_artist = current
        .pointer("/credit/artist")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|artist| !artist.is_empty())
        .map(str::to_string);

    if let Some(song_id) = song_id {
        let candidates = runtime.library_song_candidates(Some(&song_id), "", None);
        if candidates.len() == 1 {
            let song = candidates[0];
            let title = if current_title.is_empty() {
                song.title.clone()
            } else {
                current_title
            };
            let query = bound_query(song, title, None);
            return CurrentSongQuery {
                query,
                session_id: session_id.clone(),
                item_id,
                raw_song_id: Some(song_id),
                credit_artist,
                bound_song_id: Some(song.id.clone()),
                binding: "song_id",
                inferred: false,
                selected_candidate: None,
                candidates: Vec::new(),
                blocked_lookup: None,
                writeback_block: None,
            };
        }
        return CurrentSongQuery {
            query: SongQuery {
                title: current_title,
                artist: credit_artist.clone(),
                ..SongQuery::default()
            },
            session_id: session_id.clone(),
            item_id,
            raw_song_id: Some(song_id),
            credit_artist,
            bound_song_id: None,
            binding: "song_id_not_found",
            inferred: false,
            selected_candidate: None,
            candidates: Vec::new(),
            blocked_lookup: Some("song-id-not-found"),
            writeback_block: Some("song-id-not-found"),
        };
    }

    if current_title.is_empty() {
        return CurrentSongQuery::empty();
    }

    let title_candidates = runtime.library_song_candidates_by_title(&current_title);
    let candidate_infos = title_candidates
        .iter()
        .map(|song| CandidateInfo::from_song(song))
        .collect::<Vec<_>>();
    if title_candidates.is_empty() {
        return CurrentSongQuery {
            query: SongQuery {
                title: current_title,
                artist: credit_artist.clone(),
                ..SongQuery::default()
            },
            session_id: session_id.clone(),
            item_id,
            raw_song_id: None,
            credit_artist,
            bound_song_id: None,
            binding: "unbound",
            inferred: false,
            selected_candidate: None,
            candidates: Vec::new(),
            blocked_lookup: None,
            writeback_block: None,
        };
    }

    if title_candidates.len() > 1 {
        if let Some(credit) = credit_artist.as_deref() {
            let matched = title_candidates
                .iter()
                .copied()
                .filter(|song| {
                    song_artist(song)
                        .as_deref()
                        .is_some_and(|artist| artist_matches(credit, artist))
                })
                .collect::<Vec<_>>();
            if matched.len() == 1 {
                let song = matched[0];
                let query = bound_query(song, current_title, Some(credit.to_string()));
                return CurrentSongQuery {
                    query,
                    session_id: session_id.clone(),
                    item_id,
                    raw_song_id: None,
                    credit_artist,
                    bound_song_id: Some(song.id.clone()),
                    binding: "title_artist",
                    inferred: true,
                    selected_candidate: Some(song.id.clone()),
                    candidates: candidate_infos,
                    blocked_lookup: None,
                    writeback_block: None,
                };
            }
        }
        return CurrentSongQuery {
            query: SongQuery {
                title: current_title,
                artist: credit_artist.clone(),
                ..SongQuery::default()
            },
            session_id: session_id.clone(),
            item_id,
            raw_song_id: None,
            credit_artist,
            bound_song_id: None,
            binding: "ambiguous",
            inferred: false,
            selected_candidate: None,
            candidates: candidate_infos,
            blocked_lookup: Some("ambiguous-song-binding"),
            writeback_block: Some("ambiguous-song-binding"),
        };
    }

    let song = title_candidates[0];
    if song_artist(song).is_some() {
        return CurrentSongQuery {
            query: bound_query(song, current_title, None),
            session_id: session_id.clone(),
            item_id,
            raw_song_id: None,
            credit_artist,
            bound_song_id: Some(song.id.clone()),
            binding: "title_artist",
            inferred: true,
            selected_candidate: None,
            candidates: Vec::new(),
            blocked_lookup: None,
            writeback_block: None,
        };
    }
    if let Some(credit) = credit_artist.clone() {
        return CurrentSongQuery {
            query: bound_query(song, current_title, Some(credit)),
            session_id: session_id.clone(),
            item_id,
            raw_song_id: None,
            credit_artist,
            bound_song_id: Some(song.id.clone()),
            binding: "title_credit_artist",
            inferred: true,
            selected_candidate: None,
            candidates: Vec::new(),
            blocked_lookup: None,
            writeback_block: None,
        };
    }
    CurrentSongQuery {
        query: bound_query(song, current_title, None),
        session_id,
        item_id,
        raw_song_id: None,
        credit_artist,
        bound_song_id: Some(song.id.clone()),
        binding: "title_only",
        inferred: true,
        selected_candidate: None,
        candidates: Vec::new(),
        blocked_lookup: None,
        writeback_block: Some("artist-required-for-writeback"),
    }
}

fn apply_candidate_selection(
    runtime: &CoreRuntime,
    current: CurrentSongQuery,
    candidate_song_id: &str,
) -> Result<CurrentSongQuery, &'static str> {
    if current.raw_song_id.is_some() {
        return Err("explicit_song_id_cannot_override");
    }
    if current.query.title.trim().is_empty() {
        return Err("candidate_not_found");
    }
    let title_candidates = runtime.library_song_candidates_by_title(&current.query.title);
    let Some(song) = title_candidates
        .iter()
        .copied()
        .find(|song| song.id == candidate_song_id)
    else {
        return Err("candidate_not_found");
    };
    let candidates = title_candidates
        .iter()
        .map(|song| CandidateInfo::from_song(song))
        .collect::<Vec<_>>();
    Ok(CurrentSongQuery {
        query: bound_query(song, current.query.title, current.credit_artist.clone()),
        session_id: current.session_id,
        item_id: current.item_id,
        raw_song_id: None,
        credit_artist: current.credit_artist,
        bound_song_id: Some(song.id.clone()),
        binding: "selected_candidate",
        inferred: true,
        selected_candidate: Some(song.id.clone()),
        candidates,
        blocked_lookup: None,
        writeback_block: None,
    })
}

struct CurrentSnapshot {
    current: CurrentSongQuery,
    revision: u64,
    library_revision: u64,
}

async fn current_snapshot(
    context: &ServerContext,
    candidate_song_id: Option<&str>,
) -> Result<CurrentSnapshot, (StatusCode, &'static str, &'static str)> {
    let runtime = context.runtime.lock().await;
    let parts = runtime.view_parts(now_ms());
    let mut current = build_current_query(&runtime, &parts.state);
    if let Some(candidate) = trimmed_option(candidate_song_id) {
        current = apply_candidate_selection(&runtime, current, candidate).map_err(|code| {
            if code == "explicit_song_id_cannot_override" {
                (
                    StatusCode::CONFLICT,
                    code,
                    "当前曲目已绑定明确 songId，不能再选择同名候选",
                )
            } else {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    code,
                    "所选候选不属于当前歌曲的同名曲库候选项",
                )
            }
        })?;
    }
    Ok(CurrentSnapshot {
        current,
        revision: parts.revision,
        library_revision: parts.library_revision,
    })
}

fn binding_json(current: &CurrentSongQuery) -> Value {
    let selected_id = current.selected_candidate.as_deref().or_else(|| {
        (current.candidates.len() > 1)
            .then_some(current.bound_song_id.as_deref())
            .flatten()
    });
    let candidates = current
        .candidates
        .iter()
        .map(|candidate| candidate.to_json(selected_id == Some(candidate.song_id.as_str())))
        .collect::<Vec<_>>();
    json!({
        "status": current.binding,
        "sessionId": current.session_id.clone(),
        "rawSongId": current.raw_song_id.clone(),
        "songId": current.bound_song_id.clone(),
        "inferred": current.inferred,
        "selectedCandidateSongId": current.selected_candidate.clone(),
        "writebackBlockedReason": current.writeback_block,
        "lookupBlockedReason": current.blocked_lookup,
        "candidates": candidates,
    })
}

fn unbound_lookup(query: &SongQuery, reason: &str) -> LyricsLookup {
    LyricsLookup {
        query: query.clone(),
        metadata: None,
        duration: DurationResolution::unknown(),
        lyrics: None,
        lyrics_status: LyricsStatus::NotFound,
        attempts: vec![ProviderAttempt {
            stage: "query".to_string(),
            provider: "library-binding".to_string(),
            status: "not_found".to_string(),
            detail: Some(reason.to_string()),
            elapsed_ms: 0,
        }],
        cached: false,
        generated_at: now_ms(),
    }
}

async fn lookup_for_current(context: &ServerContext, current: &CurrentSongQuery) -> LyricsLookup {
    if let Some(entry) = context.local_lyrics.find(current) {
        return local_lookup(current, &entry);
    }
    if let Some(reason) = current.blocked_lookup {
        return unbound_lookup(&current.query, reason);
    }
    context.lyrics.lookup(&current.query).await
}

fn current_duration_resolution(current: &CurrentSongQuery) -> DurationResolution {
    match current.query.duration_ms {
        Some(duration_ms) => DurationResolution::known(
            duration_ms,
            current
                .query
                .duration_source
                .clone()
                .unwrap_or_else(|| "library".to_string()),
        ),
        None => DurationResolution::unknown(),
    }
}

fn local_lookup(current: &CurrentSongQuery, entry: &LocalLyricsEntry) -> LyricsLookup {
    let mut document = entry.document.clone();
    document.provider = "local-import".to_string();
    document.format = if document.has_timed_lines() {
        "lrc".to_string()
    } else {
        "text".to_string()
    };
    document.source_url.clear();
    document.track_id.clear();
    LyricsLookup {
        query: current.query.clone(),
        metadata: None,
        duration: current_duration_resolution(current),
        lyrics: Some(document),
        lyrics_status: LyricsStatus::Found,
        attempts: vec![ProviderAttempt {
            stage: "lyrics".to_string(),
            provider: "local-import".to_string(),
            status: "ok".to_string(),
            detail: entry.filename.clone(),
            elapsed_ms: 0,
        }],
        cached: false,
        generated_at: now_ms(),
    }
}

fn provider_label(provider: &str) -> String {
    match provider {
        "amll-ttml-db" => "AMLL TTML DB（公共只读）".to_string(),
        "netease" => "网易云 LRC（公共只读回退）".to_string(),
        "local-import" => "本地导入（仅本机）".to_string(),
        "test-fixture" => "原创测试歌词（仅预览）".to_string(),
        other if other.trim().is_empty() => "未知来源".to_string(),
        other => format!("{other}（公共只读）"),
    }
}

fn source_json(current: &CurrentSongQuery, lookup: &LyricsLookup) -> Value {
    if let Some(document) = lookup.lyrics.as_ref() {
        let provider = document.provider.trim();
        if provider == "local-import" {
            return json!({
                "kind": "local-import",
                "provider": "local-import",
                "label": "本地导入（仅本机）",
                "authorization": "local-user-file",
                "loginSupported": false,
                "qrSupported": false
            });
        }
        if provider == "test-fixture" {
            return json!({
                "kind": "fixture",
                "provider": "test-fixture",
                "label": "原创测试歌词（仅预览）",
                "authorization": "fixture-only",
                "loginSupported": false,
                "qrSupported": false
            });
        }
        return json!({
            "kind": "provider",
            "provider": provider,
            "label": provider_label(provider),
            "authorization": "public-readonly",
            "loginSupported": false,
            "qrSupported": false
        });
    }
    if current.binding == "preview" {
        return json!({
            "kind": "empty",
            "provider": "",
            "label": "无歌词空态（仅预览）",
            "authorization": "fixture-only",
            "loginSupported": false,
            "qrSupported": false
        });
    }
    if let Some(reason) = current.blocked_lookup {
        let (kind, label) = match reason {
            "ambiguous-song-binding" => ("ambiguous", "同名歌曲待选择（未查询来源）"),
            "song-id-not-found" => ("binding-invalid", "歌曲绑定失效（未查询来源）"),
            _ => ("blocked", "未查询（当前曲目绑定不明确）"),
        };
        return json!({
            "kind": kind,
            "provider": "",
            "label": label,
            "authorization": "none",
            "loginSupported": false,
            "qrSupported": false
        });
    }
    let local_only_miss = lookup.attempts.iter().any(|attempt| {
        attempt.provider == "local-import"
            && attempt
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("仅查询本地导入"))
    });
    if local_only_miss && lookup.lyrics_status == LyricsStatus::NotFound {
        return json!({
            "kind": "local-miss",
            "provider": "",
            "label": "本地未导入（未请求第三方来源）",
            "authorization": "none",
            "loginSupported": false,
            "qrSupported": false
        });
    }
    let (kind, label) = match lookup.lyrics_status {
        LyricsStatus::Unauthorized => ("unauthorized", "来源需要授权（当前不支持登录/扫码）"),
        LyricsStatus::RateLimited => ("rate-limited", "来源限流（暂时失败，可重试）"),
        LyricsStatus::Timeout => ("timeout", "查询超时（暂时失败，可重试）"),
        LyricsStatus::Unavailable => ("unavailable", "来源暂时不可用（可重试）"),
        LyricsStatus::Invalid => ("invalid", "歌词格式无效"),
        LyricsStatus::NotFound => ("not-found", "来源未收录（已查询）"),
        LyricsStatus::Found => ("none", "未找到歌词"),
    };
    json!({
        "kind": kind,
        "provider": "",
        "label": label,
        "authorization": "none",
        "loginSupported": false,
        "qrSupported": false
    })
}

#[derive(Default)]
struct CurrentResponseWriteback {
    binding_saved: bool,
    metadata_saved: bool,
    metadata_warning: Option<String>,
}

fn current_response(
    current: &CurrentSongQuery,
    lookup: LyricsLookup,
    writeback: CurrentResponseWriteback,
    revision: u64,
    library_revision: u64,
    lyrics_revision: u64,
) -> Value {
    let source = source_json(current, &lookup);
    let mut body = json!({
        "ok": true,
        "lookup": lookup,
        "bindingSaved": writeback.binding_saved,
        "metadataSaved": writeback.metadata_saved,
        "binding": binding_json(current),
        "source": source,
        "fixture": false,
        "preview": false,
        "song": {
            "sessionId": current.session_id.clone(),
            "itemId": current.item_id.clone(),
            "songId": current.bound_song_id.clone(),
            "rawSongId": current.raw_song_id.clone(),
            "title": current.query.title.clone(),
            "artist": current.query.artist.clone(),
            "creditArtist": current.credit_artist.clone(),
            "durationMs": current.query.duration_ms,
        },
        "revision": revision,
        "libraryRevision": library_revision,
        "lyricsRevision": lyrics_revision,
    });
    if let Some(warning) = writeback.metadata_warning {
        if let Some(object) = body.as_object_mut() {
            object.insert("metadataWarning".to_string(), Value::String(warning));
        }
    }
    body
}

fn metadata_artist(metadata: &SongMetadata) -> Option<String> {
    let artists = metadata
        .artists
        .iter()
        .map(|artist| artist.trim())
        .filter(|artist| !artist.is_empty())
        .collect::<Vec<_>>();
    (!artists.is_empty()).then(|| artists.join(" / "))
}

fn error_body(code: &str, message: Option<String>, revision: u64, library_revision: u64) -> Value {
    let mut body = json!({
        "ok": false,
        "error": code,
        "revision": revision,
        "libraryRevision": library_revision,
    });
    if let Some(message) = message {
        body["message"] = Value::String(message);
    }
    body
}

async fn current_revisions(context: &ServerContext) -> (u64, u64) {
    let runtime = context.runtime.lock().await;
    (runtime.revision(), runtime.library_revision())
}

async fn reject(
    context: &ServerContext,
    status: StatusCode,
    code: &str,
    message: impl Into<String>,
) -> Response {
    let (revision, library_revision) = current_revisions(context).await;
    crate::json_response(
        status,
        error_body(code, Some(message.into()), revision, library_revision),
    )
}

fn attach_resolve_meta(body: &mut Value, key: Option<&str>, legacy: bool) {
    let Some(object) = body.as_object_mut() else {
        return;
    };
    if let Some(key) = key {
        object.insert("idempotencyKey".to_string(), Value::String(key.to_string()));
    }
    if legacy {
        object.insert("deprecated".to_string(), Value::Bool(true));
        object
            .entry("warning".to_string())
            .or_insert_with(|| Value::String("legacy-resolve-body-deprecated".to_string()));
    }
}

struct ResolveError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ResolveError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
}

fn normalized_artist(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn validate_resolve_request(
    request: &ResolveRequest,
    snapshot: &CurrentSnapshot,
) -> Result<(), ResolveError> {
    if let Some(expected) = request.expected_revision {
        if expected != snapshot.revision {
            return Err(ResolveError::new(
                StatusCode::CONFLICT,
                "stale_revision",
                format!(
                    "expected revision {expected} but current revision is {}",
                    snapshot.revision
                ),
            ));
        }
    }
    if let Some(item_id) = trimmed_option(request.item_id.as_deref()) {
        if snapshot.current.item_id.as_deref() != Some(item_id) {
            return Err(ResolveError::new(
                StatusCode::CONFLICT,
                "stale_current",
                "the current queue item has changed",
            ));
        }
    }
    if let Some(session_id) = trimmed_option(request.session_id.as_deref()) {
        if snapshot.current.session_id.as_deref() != Some(session_id) {
            return Err(ResolveError::new(
                StatusCode::CONFLICT,
                "stale_current",
                "the current session has changed",
            ));
        }
    }
    if let Some(song_id) = trimmed_option(request.song_id.as_deref()) {
        if snapshot.current.bound_song_id.as_deref() != Some(song_id) {
            return Err(ResolveError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "song_binding_mismatch",
                "songId does not match the current bound library song",
            ));
        }
    }
    if let Some(title) = trimmed_option(request.title.as_deref()) {
        if crate::normalize_title(title) != crate::normalize_title(&snapshot.current.query.title) {
            return Err(ResolveError::new(
                StatusCode::CONFLICT,
                "stale_current",
                "title does not match the current song",
            ));
        }
    }
    if let Some(artist) = trimmed_option(request.artist.as_deref()) {
        let matches = snapshot
            .current
            .query
            .artist
            .as_deref()
            .is_some_and(|current| artist_matches(artist, current))
            || snapshot
                .current
                .credit_artist
                .as_deref()
                .is_some_and(|current| artist_matches(artist, current));
        if !matches {
            return Err(ResolveError::new(
                StatusCode::CONFLICT,
                "stale_current",
                "artist does not match the current song",
            ));
        }
    }
    Ok(())
}

fn resolve_fingerprint(request: &ResolveRequest, legacy: bool) -> String {
    let canonical = json!([
        trimmed_option(request.session_id.as_deref()),
        trimmed_option(request.item_id.as_deref()),
        trimmed_option(request.song_id.as_deref()),
        trimmed_option(request.candidate_song_id.as_deref()),
        trimmed_option(request.title.as_deref()),
        trimmed_option(request.artist.as_deref()),
        request.expected_revision,
        legacy,
    ]);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in canonical.to_string().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

struct ResolveOutcome {
    status: StatusCode,
    body: Value,
}

impl ResolveOutcome {
    fn new(status: StatusCode, body: Value) -> Self {
        Self { status, body }
    }
}

struct LookupWriteback {
    has_metadata: bool,
    artist: Option<String>,
    duration_ms: Option<u64>,
    duration_source: String,
    metadata_provider: Option<String>,
    track_id: Option<String>,
}

fn lookup_writeback(lookup: &LyricsLookup) -> LookupWriteback {
    let metadata = lookup.metadata.as_ref();
    LookupWriteback {
        has_metadata: metadata.is_some(),
        artist: metadata.and_then(metadata_artist),
        duration_ms: lookup.duration.duration_ms,
        duration_source: lookup.duration.source.clone(),
        metadata_provider: metadata
            .map(|metadata| metadata.provider.trim())
            .filter(|provider| !provider.is_empty())
            .map(str::to_string),
        track_id: metadata
            .map(|metadata| metadata.track_id.trim())
            .filter(|track_id| !track_id.is_empty())
            .map(str::to_string),
    }
}

async fn execute_resolve(
    context: &ServerContext,
    request: &ResolveRequest,
    legacy: bool,
    key: Option<&str>,
) -> ResolveOutcome {
    let snapshot = match current_snapshot(context, request.candidate_song_id.as_deref()).await {
        Ok(snapshot) => snapshot,
        Err((status, code, message)) => {
            let (revision, library_revision) = current_revisions(context).await;
            return ResolveOutcome::new(
                status,
                error_body(code, Some(message.to_string()), revision, library_revision),
            );
        }
    };
    if let Err(error) = validate_resolve_request(request, &snapshot) {
        return ResolveOutcome::new(
            error.status,
            error_body(
                error.code,
                Some(error.message),
                snapshot.revision,
                snapshot.library_revision,
            ),
        );
    }
    let candidate_song_id =
        trimmed_option(request.candidate_song_id.as_deref()).map(str::to_string);
    if snapshot.current.query.title.trim().is_empty() {
        let lyrics_revision = context.local_lyrics.item_revision(
            snapshot.current.session_id.as_deref(),
            snapshot.current.item_id.as_deref(),
        );
        let mut body = json!({
            "ok": true,
            "lookup": null,
            "bindingSaved": false,
            "metadataSaved": false,
            "binding": binding_json(&snapshot.current),
            "song": null,
            "revision": snapshot.revision,
            "libraryRevision": snapshot.library_revision,
            "lyricsRevision": lyrics_revision,
        });
        attach_resolve_meta(&mut body, key, legacy);
        return ResolveOutcome::new(StatusCode::OK, body);
    }

    let lookup = lookup_for_current(context, &snapshot.current).await;
    let writeback = lookup_writeback(&lookup);
    let now = now_ms();
    let mut runtime = context.runtime.lock().await;
    let parts = runtime.view_parts(now);
    if snapshot.current.session_id.as_deref() != Some(runtime.session_id()) {
        return ResolveOutcome::new(
            StatusCode::CONFLICT,
            error_body(
                "stale_current",
                Some("the current session changed during provider lookup".to_string()),
                parts.revision,
                parts.library_revision,
            ),
        );
    }
    let latest = build_current_query(&runtime, &parts.state);
    let latest = match candidate_song_id.as_deref() {
        Some(candidate) => match apply_candidate_selection(&runtime, latest, candidate) {
            Ok(selected) => selected,
            Err(_) => {
                return ResolveOutcome::new(
                    StatusCode::CONFLICT,
                    error_body(
                        "stale_current",
                        Some("the selected candidate is no longer available".to_string()),
                        parts.revision,
                        parts.library_revision,
                    ),
                )
            }
        },
        None => latest,
    };
    if latest.session_id != snapshot.current.session_id
        || latest.item_id != snapshot.current.item_id
        || latest.raw_song_id != snapshot.current.raw_song_id
        || latest.bound_song_id != snapshot.current.bound_song_id
    {
        return ResolveOutcome::new(
            StatusCode::CONFLICT,
            error_body(
                "stale_current",
                Some("the current queue item changed during provider lookup".to_string()),
                parts.revision,
                parts.library_revision,
            ),
        );
    }
    if parts.revision != snapshot.revision {
        return ResolveOutcome::new(
            StatusCode::CONFLICT,
            error_body(
                "stale_revision",
                Some("state changed during provider lookup".to_string()),
                parts.revision,
                parts.library_revision,
            ),
        );
    }

    let mut binding_saved = false;
    if let Some(candidate) = candidate_song_id.as_deref() {
        match runtime.bind_queue_item_song(
            zhouzhou_application::QueueBindingResolution {
                session_id: snapshot.current.session_id.as_deref().unwrap_or(""),
                item_id: snapshot.current.item_id.as_deref().unwrap_or(""),
                song_id: candidate,
                expected_revision: Some(snapshot.revision),
            },
            now,
        ) {
            Ok(changed) => binding_saved = changed,
            Err(error) => {
                let (status, code, message) = match error.as_str() {
                    "stale-session" | "stale-item" => (
                        StatusCode::CONFLICT,
                        "stale_current",
                        "the current queue item or session changed before binding".to_string(),
                    ),
                    "stale-revision" => (
                        StatusCode::CONFLICT,
                        "stale_revision",
                        "state changed before binding".to_string(),
                    ),
                    "explicit-song-id" => (
                        StatusCode::CONFLICT,
                        "stale_current",
                        "the queue item already has an explicit songId".to_string(),
                    ),
                    "candidate-not-found" | "invalid-binding" | "no-current-song" => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "candidate_not_found",
                        "the selected candidate is no longer available".to_string(),
                    ),
                    _ => (StatusCode::SERVICE_UNAVAILABLE, "persistence_failed", error),
                };
                let revision = runtime.revision();
                let library_revision = runtime.library_revision();
                drop(runtime);
                return ResolveOutcome::new(
                    status,
                    error_body(code, Some(message), revision, library_revision),
                );
            }
        }
    }

    let mut metadata_warning: Option<String> = None;
    if let Some(candidate) = candidate_song_id.as_deref() {
        if snapshot.current.raw_song_id.is_none() {
            if let Err(error) = context.local_lyrics.migrate_unbound_to_song(
                snapshot.current.session_id.as_deref().unwrap_or(""),
                snapshot.current.item_id.as_deref().unwrap_or(""),
                &snapshot.current.query.title,
                candidate,
            ) {
                metadata_warning = Some(format!("local-lyrics-rebind-failed: {}", error.message()));
            }
        }
    }

    let mut failure: Option<(StatusCode, &'static str, String)> = None;
    let metadata_saved = if let Some(reason) = latest.writeback_block {
        metadata_warning = Some(match metadata_warning.take() {
            Some(existing) => format!("{existing}; {reason}"),
            None => reason.to_string(),
        });
        false
    } else if !writeback.has_metadata {
        false
    } else {
        let transaction = runtime.library_tx_snapshot();
        let expected_metadata_revision = runtime.revision();
        match runtime.apply_metadata_resolution(
            zhouzhou_application::MetadataResolution {
                song_id: latest.bound_song_id.as_deref(),
                item_id: latest.item_id.as_deref(),
                expected_revision: Some(expected_metadata_revision),
                title: &snapshot.current.query.title,
                expected_artist: latest.query.artist.as_deref(),
                artist: writeback.artist.as_deref(),
                duration_ms: writeback.duration_ms,
                duration_source: Some(writeback.duration_source.as_str()),
                metadata_provider: writeback.metadata_provider.as_deref(),
                track_id: writeback.track_id.as_deref(),
            },
            now,
        ) {
            Ok(changed) => changed,
            Err(error) => {
                runtime.library_tx_restore(transaction);
                if binding_saved {
                    metadata_warning = Some(format!("metadata-writeback-failed: {error}"));
                } else {
                    failure = Some(match error.as_str() {
                        "stale-revision" => (StatusCode::CONFLICT, "stale_revision", error),
                        "stale-item" => (StatusCode::CONFLICT, "stale_current", error),
                        _ => (StatusCode::SERVICE_UNAVAILABLE, "persistence_failed", error),
                    });
                }
                false
            }
        }
    };
    let final_parts = runtime.view_parts(now);
    let response_current = if candidate_song_id.is_some() {
        build_current_query(&runtime, &final_parts.state)
    } else {
        latest
    };
    let revision = final_parts.revision;
    let library_revision = final_parts.library_revision;
    drop(runtime);

    if let Some((status, code, message)) = failure {
        return ResolveOutcome::new(
            status,
            error_body(code, Some(message), revision, library_revision),
        );
    }
    let lookup = if binding_saved {
        match context.local_lyrics.find(&response_current) {
            Some(entry) => local_lookup(&response_current, &entry),
            None if candidate_song_id.is_none()
                && lookup
                    .lyrics
                    .as_ref()
                    .is_some_and(|document| document.provider == "local-import") =>
            {
                lookup_for_current(context, &response_current).await
            }
            None => lookup,
        }
    } else {
        lookup
    };
    let lyrics_revision = context.local_lyrics.item_revision(
        response_current.session_id.as_deref(),
        response_current.item_id.as_deref(),
    );
    let mut body = current_response(
        &response_current,
        lookup,
        CurrentResponseWriteback {
            binding_saved,
            metadata_saved,
            metadata_warning,
        },
        revision,
        library_revision,
        lyrics_revision,
    );
    attach_resolve_meta(&mut body, key, legacy);
    ResolveOutcome::new(StatusCode::OK, body)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LyricsCurrentQuery {
    local_only: Option<String>,
    candidate_song_id: Option<String>,
}

impl LyricsCurrentQuery {
    fn is_local_only(&self) -> bool {
        matches!(
            self.local_only
                .as_deref()
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("1" | "true" | "yes")
        )
    }
}

/// Local-only lookup: never calls the provider. Used by the console right after a
/// local import so a stale/unknown song can never trigger an external lookup.
fn local_only_miss_lookup(current: &CurrentSongQuery) -> LyricsLookup {
    LyricsLookup {
        query: current.query.clone(),
        metadata: None,
        duration: current_duration_resolution(current),
        lyrics: None,
        lyrics_status: LyricsStatus::NotFound,
        attempts: vec![ProviderAttempt {
            stage: "lyrics".to_string(),
            provider: "local-import".to_string(),
            status: "not_found".to_string(),
            detail: Some("仅查询本地导入歌词，未调用第三方来源".to_string()),
            elapsed_ms: 0,
        }],
        cached: false,
        generated_at: now_ms(),
    }
}

pub(crate) async fn lyrics_current(
    State(context): State<ServerContext>,
    Query(params): Query<LyricsCurrentQuery>,
) -> Response {
    let snapshot = match current_snapshot(&context, params.candidate_song_id.as_deref()).await {
        Ok(snapshot) => snapshot,
        Err((status, code, message)) => return reject(&context, status, code, message).await,
    };
    let mut lyrics_revision = context.local_lyrics.item_revision(
        snapshot.current.session_id.as_deref(),
        snapshot.current.item_id.as_deref(),
    );
    if snapshot.current.query.title.trim().is_empty() {
        return Json(json!({
            "ok": true,
            "lookup": null,
            "bindingSaved": false,
            "metadataSaved": false,
            "binding": binding_json(&snapshot.current),
            "source": {
                "kind": "none",
                "provider": "",
                "label": "无当前歌曲",
                "authorization": "none",
                "loginSupported": false,
                "qrSupported": false
            },
            "fixture": false,
            "preview": false,
            "song": null,
            "revision": snapshot.revision,
            "libraryRevision": snapshot.library_revision,
            "lyricsRevision": lyrics_revision,
        }))
        .into_response();
    }
    let mut lookup = if params.is_local_only() {
        match context.local_lyrics.find(&snapshot.current) {
            Some(entry) => local_lookup(&snapshot.current, &entry),
            None => local_only_miss_lookup(&snapshot.current),
        }
    } else {
        lookup_for_current(&context, &snapshot.current).await
    };
    if !params.is_local_only() {
        let latest = match current_snapshot(&context, params.candidate_song_id.as_deref()).await {
            Ok(latest) => latest,
            Err(_) => {
                return reject(
                    &context,
                    StatusCode::CONFLICT,
                    "stale_current",
                    "当前曲目或候选绑定在查询期间发生变化，已丢弃旧歌词",
                )
                .await
            }
        };
        if latest.current.session_id != snapshot.current.session_id
            || latest.current.item_id != snapshot.current.item_id
            || latest.current.raw_song_id != snapshot.current.raw_song_id
            || latest.current.bound_song_id != snapshot.current.bound_song_id
        {
            return reject(
                &context,
                StatusCode::CONFLICT,
                "stale_current",
                "当前曲目在查询期间已切换，已丢弃旧歌词",
            )
            .await;
        }
        // A local import may have landed while the provider lookup was in
        // flight. The local user import always wins over a stale provider
        // result, and the response must carry the newest revision so OBS can
        // refresh without waiting for another state change.
        let latest_lyrics_revision = context.local_lyrics.item_revision(
            snapshot.current.session_id.as_deref(),
            snapshot.current.item_id.as_deref(),
        );
        if latest_lyrics_revision != lyrics_revision {
            if let Some(entry) = context.local_lyrics.find(&snapshot.current) {
                lookup = local_lookup(&snapshot.current, &entry);
            }
            lyrics_revision = latest_lyrics_revision;
        }
    }
    Json(current_response(
        &snapshot.current,
        lookup,
        CurrentResponseWriteback::default(),
        snapshot.revision,
        snapshot.library_revision,
        lyrics_revision,
    ))
    .into_response()
}

pub(crate) async fn lyrics_current_resolve(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let body_is_empty = body.iter().all(|byte| byte.is_ascii_whitespace());
    let request: ResolveRequest = if body_is_empty {
        ResolveRequest::default()
    } else {
        match serde_json::from_slice::<ResolveRequest>(&body) {
            Ok(request) => request,
            Err(_) => {
                return reject(
                    &context,
                    StatusCode::BAD_REQUEST,
                    "invalid_json",
                    "request body must be a JSON object",
                )
                .await
            }
        }
    };

    let body_key = match normalize_resolve_key(request.idempotency_key.as_deref()) {
        Ok(key) => key,
        Err(message) => {
            return reject(
                &context,
                StatusCode::BAD_REQUEST,
                "invalid-idempotency-key",
                message,
            )
            .await
        }
    };
    let header_key_raw = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok());
    let header_key = match normalize_resolve_key(header_key_raw) {
        Ok(key) => key,
        Err(message) => {
            return reject(
                &context,
                StatusCode::BAD_REQUEST,
                "invalid-idempotency-key",
                message,
            )
            .await
        }
    };
    let key = match (body_key, header_key) {
        (Some(body_key), Some(header_key)) if body_key != header_key => {
            return reject(
                &context,
                StatusCode::BAD_REQUEST,
                "invalid-idempotency-key",
                "body idempotencyKey and Idempotency-Key header differ",
            )
            .await
        }
        (Some(body_key), _) => Some(body_key),
        (None, header_key) => header_key,
    };

    let legacy = !request.has_explicit_identity();
    if !legacy && key.is_none() {
        return reject(
            &context,
            StatusCode::BAD_REQUEST,
            "idempotency-key-required",
            "explicit resolve requests require idempotencyKey or Idempotency-Key",
        )
        .await;
    }
    if !legacy {
        if trimmed_option(request.session_id.as_deref()).is_none() {
            return reject(
                &context,
                StatusCode::UNPROCESSABLE_ENTITY,
                "session_id_required",
                "explicit resolve requests require the captured sessionId",
            )
            .await;
        }
        if trimmed_option(request.item_id.as_deref()).is_none() {
            return reject(
                &context,
                StatusCode::UNPROCESSABLE_ENTITY,
                "item_id_required",
                "explicit resolve requests require the captured itemId",
            )
            .await;
        }
        if request.expected_revision.is_none() {
            return reject(
                &context,
                StatusCode::UNPROCESSABLE_ENTITY,
                "expected_revision_required",
                "explicit resolve requests require the captured expectedRevision",
            )
            .await;
        }
        if request
            .candidate_song_id
            .as_deref()
            .is_some_and(|candidate| candidate.trim().is_empty())
        {
            return reject(
                &context,
                StatusCode::UNPROCESSABLE_ENTITY,
                "candidate_not_found",
                "candidateSongId must not be empty",
            )
            .await;
        }
    }

    let Some(key) = key else {
        let outcome = execute_resolve(&context, &request, legacy, None).await;
        return crate::json_response(outcome.status, outcome.body);
    };

    let fingerprint = resolve_fingerprint(&request, legacy);
    let key_lock = context.resolve_cache.key_lock(&key);
    let _guard = key_lock.lock().await;
    match context.resolve_cache.lookup(&key, &fingerprint) {
        CachedResolve::Hit(status, body) => crate::json_response(status, body),
        CachedResolve::Conflict => {
            let (revision, library_revision) = current_revisions(&context).await;
            let mut body = error_body(
                "idempotency_conflict",
                Some("idempotency key was reused with a different request".to_string()),
                revision,
                library_revision,
            );
            if let Some(object) = body.as_object_mut() {
                object.insert("idempotencyKey".to_string(), Value::String(key.clone()));
            }
            crate::json_response(StatusCode::CONFLICT, body)
        }
        CachedResolve::Miss => {
            let outcome = execute_resolve(&context, &request, legacy, Some(&key)).await;
            if outcome.status.as_u16() < 500 {
                context
                    .resolve_cache
                    .store(&key, &fingerprint, outcome.status, &outcome.body);
            }
            crate::json_response(outcome.status, outcome.body)
        }
    }
}

pub(crate) async fn lyrics_lookup(
    State(context): State<ServerContext>,
    Query(params): Query<LyricsQuery>,
) -> Response {
    let title = params.title.unwrap_or_default().trim().to_string();
    if title.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": "title is required"})),
        )
            .into_response();
    }
    let artist = params
        .artist
        .map(|artist| artist.trim().to_string())
        .filter(|artist| !artist.is_empty());
    let query = SongQuery {
        title,
        artist,
        duration_ms: params.duration_ms.filter(|duration| *duration > 0),
        duration_source: params.duration_source,
        aliases: Vec::new(),
        ncm_id: params
            .ncm_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty()),
    };
    let lookup = context.lyrics.lookup(&query).await;
    Json(json!({"ok": true, "lookup": lookup})).into_response()
}

pub(crate) async fn lyrics_sources() -> Response {
    Json(json!({
        "ok": true,
        "loginSupported": false,
        "qrSupported": false,
        "authNote": "当前版本没有第三方账号登录或扫码授权能力；不会自动登录、抓取受保护歌词或绕过服务授权。仅提供现有公共只读词库，以及用户主动粘贴/选择的本地 LRC 或文本。",
        "sources": [
            {
                "id": "local-import",
                "label": "本地 LRC / 文本",
                "kind": "user-provided",
                "enabled": true,
                "authorization": "local-user-file",
                "loginSupported": false,
                "qrSupported": false,
                "detail": "由你主动粘贴或选择文件并绑定到当前歌曲；仅保存在本机数据目录，不上传。"
            },
            {
                "id": "amll-ttml-db",
                "label": "AMLL TTML DB",
                "kind": "public-readonly",
                "enabled": true,
                "authorization": "public-readonly",
                "loginSupported": false,
                "qrSupported": false,
                "detail": "现有公开只读词库，仅在查询当前歌曲歌词时使用。"
            },
            {
                "id": "netease-lrc",
                "label": "网易云 LRC 回退",
                "kind": "public-readonly",
                "enabled": true,
                "authorization": "public-readonly",
                "loginSupported": false,
                "qrSupported": false,
                "detail": "现有公开只读回退来源，仅在查询当前歌曲歌词时使用。"
            }
        ]
    }))
    .into_response()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LyricsImportRequest {
    session_id: Option<String>,
    item_id: Option<String>,
    song_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    #[serde(alias = "lrc", alias = "content")]
    text: Option<String>,
    filename: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LyricsPreviewQuery {
    mode: Option<String>,
}

fn sanitized_filename(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() || raw.chars().any(char::is_control) {
        return None;
    }
    let basename = raw.rsplit(['/', '\\']).next()?.trim();
    if basename.is_empty() {
        return None;
    }
    let truncated = basename
        .chars()
        .take(LOCAL_LYRICS_MAX_FILENAME_CHARS)
        .collect::<String>();
    Some(truncated)
}

fn is_lrc_metadata_line(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') {
        return false;
    }
    let Some(end) = trimmed.find(']') else {
        return false;
    };
    let Some((name, value)) = trimmed[1..end].split_once(':') else {
        return false;
    };
    !name.trim().is_empty()
        && !value.trim().is_empty()
        && !value
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.' || character == ':')
}

fn plain_text_document(text: &str) -> Option<LyricsDocument> {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !is_lrc_metadata_line(line))
        .take(LOCAL_LYRICS_MAX_LINES)
        .map(|line| LyricLine {
            start_ms: 0,
            end_ms: 0,
            text: line.to_string(),
            translation: None,
            roman: None,
            words: Vec::new(),
            agent: None,
        })
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return None;
    }
    Some(LyricsDocument {
        provider: "local-import".to_string(),
        source_url: String::new(),
        track_id: String::new(),
        format: "text".to_string(),
        word_synced: false,
        lines,
        metadata: Default::default(),
    })
}

fn imported_document(
    text: &str,
    duration_ms: Option<u64>,
) -> Result<(LyricsDocument, bool), &'static str> {
    if text.trim().is_empty() {
        return Err("empty_lyrics");
    }
    if text.len() > LOCAL_LYRICS_MAX_TEXT_BYTES {
        return Err("lyrics_too_large");
    }
    if text.contains('\0') {
        return Err("lyrics_contain_nul");
    }
    if text.lines().count() > LOCAL_LYRICS_MAX_LINES {
        return Err("too_many_lyric_lines");
    }
    let mut parsed = parse_lrc(text, None, duration_ms);
    if parsed.lines.len() > LOCAL_LYRICS_MAX_LINES {
        return Err("too_many_lyric_lines");
    }
    if !parsed.lines.is_empty() && parsed.has_timed_lines() {
        parsed.provider = "local-import".to_string();
        parsed.source_url.clear();
        parsed.track_id.clear();
        parsed.format = "lrc".to_string();
        parsed.word_synced = false;
        return Ok((parsed, true));
    }
    plain_text_document(text)
        .map(|document| (document, false))
        .ok_or("empty_lyrics")
}

fn validate_import_identity(
    request: &LyricsImportRequest,
    current: &CurrentSongQuery,
) -> Result<(), (StatusCode, &'static str, &'static str)> {
    if current.query.title.trim().is_empty() {
        return Err((
            StatusCode::CONFLICT,
            "no_current_song",
            "没有可绑定歌词的当前歌曲",
        ));
    }
    match trimmed_option(request.session_id.as_deref()) {
        Some(requested) if current.session_id.as_deref() == Some(requested) => {}
        Some(_) => {
            return Err((
                StatusCode::CONFLICT,
                "stale_current",
                "当前场次已切换，请刷新后再导入",
            ))
        }
        None => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                "session_id_required",
                "导入歌词必须携带当前场次的 sessionId",
            ))
        }
    }
    if let Some(item_id) = current.item_id.as_deref() {
        match trimmed_option(request.item_id.as_deref()) {
            Some(requested) if requested == item_id => {}
            Some(_) => {
                return Err((
                    StatusCode::CONFLICT,
                    "stale_current",
                    "当前歌曲已切换，请刷新后再导入",
                ))
            }
            None => {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "item_id_required",
                    "导入歌词必须携带当前曲目的 itemId",
                ))
            }
        }
    }
    if let Some(song_id) = trimmed_option(request.song_id.as_deref()) {
        if current.bound_song_id.as_deref() != Some(song_id) {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                "song_binding_mismatch",
                "songId 与当前绑定曲目不一致",
            ));
        }
    }
    if let Some(title) = trimmed_option(request.title.as_deref()) {
        if crate::normalize_title(title) != crate::normalize_title(&current.query.title) {
            return Err((
                StatusCode::CONFLICT,
                "stale_current",
                "歌名与当前歌曲不一致",
            ));
        }
    }
    if let Some(artist) = trimmed_option(request.artist.as_deref()) {
        let matches = current
            .query
            .artist
            .as_deref()
            .is_some_and(|current_artist| artist_matches(artist, current_artist))
            || current
                .credit_artist
                .as_deref()
                .is_some_and(|current_artist| artist_matches(artist, current_artist));
        if !matches {
            return Err((
                StatusCode::CONFLICT,
                "stale_current",
                "歌手与当前歌曲不一致",
            ));
        }
    }
    Ok(())
}

pub(crate) async fn lyrics_import(State(context): State<ServerContext>, body: Bytes) -> Response {
    let request = match serde_json::from_slice::<LyricsImportRequest>(&body) {
        Ok(request) => request,
        Err(_) => {
            return reject(
                &context,
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "request body must be a JSON object",
            )
            .await
        }
    };
    let now = now_ms();
    let (current, parts_revision, parts_library_revision) = {
        let runtime = context.runtime.lock().await;
        let parts = runtime.view_parts(now);
        let current = build_current_query(&runtime, &parts.state);
        if let Err((status, code, message)) = validate_import_identity(&request, &current) {
            return crate::json_response(
                status,
                error_body(
                    code,
                    Some(message.to_string()),
                    parts.revision,
                    parts.library_revision,
                ),
            );
        }
        (current, parts.revision, parts.library_revision)
    };
    let text = request.text.as_deref().unwrap_or("");
    let (document, timed) = match imported_document(text, current.query.duration_ms) {
        Ok(document) => document,
        Err(code) => {
            let message = match code {
                "empty_lyrics" => "歌词内容为空",
                "lyrics_too_large" => "歌词文件超过 256 KB 上限",
                "lyrics_contain_nul" => "歌词包含无效的空字符",
                "too_many_lyric_lines" => "歌词行数超过上限",
                _ => "无法导入歌词",
            };
            return crate::json_response(
                StatusCode::BAD_REQUEST,
                error_body(
                    code,
                    Some(message.to_string()),
                    parts_revision,
                    parts_library_revision,
                ),
            );
        }
    };
    let filename = sanitized_filename(request.filename.as_deref());
    let entry = LocalLyricsEntry {
        session_id: current.session_id.clone().unwrap_or_default(),
        item_id: current.item_id.clone().unwrap_or_default(),
        song_id: current.bound_song_id.clone(),
        title: current.query.title.clone(),
        artist: current.query.artist.clone(),
        filename: filename.clone(),
        imported_at_ms: now,
        revision: 0,
        document: document.clone(),
    };
    if entry.item_id.is_empty() {
        return crate::json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            error_body(
                "item_id_required",
                Some("当前曲目缺少 itemId，无法安全绑定本地歌词".to_string()),
                parts_revision,
                parts_library_revision,
            ),
        );
    }
    {
        let runtime = context.runtime.lock().await;
        let latest_parts = runtime.view_parts(now_ms());
        let latest = build_current_query(&runtime, &latest_parts.state);
        if latest.session_id != current.session_id
            || latest.item_id != current.item_id
            || latest.raw_song_id != current.raw_song_id
            || latest_parts.revision != parts_revision
        {
            return crate::json_response(
                StatusCode::CONFLICT,
                error_body(
                    "stale_current",
                    Some("当前歌曲已切换或状态已变化，未写入本地歌词".to_string()),
                    latest_parts.revision,
                    latest_parts.library_revision,
                ),
            );
        }
    }
    let store = Arc::clone(&context.local_lyrics);
    let entry_for_save = entry.clone();
    let lyrics_revision =
        match tokio::task::spawn_blocking(move || store.save(entry_for_save)).await {
            Ok(Ok(revision)) => revision,
            Ok(Err(error)) => {
                let status = match error {
                    LocalSaveError::LimitExceeded { .. } => StatusCode::PAYLOAD_TOO_LARGE,
                    LocalSaveError::Unscoped => StatusCode::UNPROCESSABLE_ENTITY,
                    LocalSaveError::Unreadable(_) => StatusCode::SERVICE_UNAVAILABLE,
                    LocalSaveError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
                };
                return crate::json_response(
                    status,
                    error_body(
                        error.code(),
                        Some(error.message()),
                        parts_revision,
                        parts_library_revision,
                    ),
                );
            }
            Err(error) => {
                return crate::json_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    error_body(
                        "local_lyrics_save_failed",
                        Some(format!("本地歌词保存任务失败：{error}")),
                        parts_revision,
                        parts_library_revision,
                    ),
                )
            }
        };
    let (latest_revision, latest_library_revision, current_changed) = {
        let runtime = context.runtime.lock().await;
        let latest_parts = runtime.view_parts(now_ms());
        let latest = build_current_query(&runtime, &latest_parts.state);
        (
            latest_parts.revision,
            latest_parts.library_revision,
            latest.session_id != current.session_id
                || latest.item_id != current.item_id
                || latest.raw_song_id != current.raw_song_id,
        )
    };
    if current_changed {
        return crate::json_response(
            StatusCode::CONFLICT,
            error_body(
                "stale_current",
                Some("当前歌曲已切换，歌词已保存到原曲目，未绑定到当前歌曲".to_string()),
                latest_revision,
                latest_library_revision,
            ),
        );
    }
    {
        let runtime = context.runtime.lock().await;
        runtime.emit_lyrics_update(json!({
            "itemId": current.item_id.clone(),
            "lyricsRevision": lyrics_revision,
            "revision": latest_revision,
            "libraryRevision": latest_library_revision,
        }));
    }
    let duration = current_duration_resolution(&current);
    let (storage_status, storage_detail) = context.local_lyrics.status();
    crate::json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "imported": true,
            "lineCount": document.lines.len(),
            "timed": timed,
            "filename": filename,
            "song": {
                "sessionId": current.session_id,
                "itemId": current.item_id,
                "songId": current.bound_song_id,
                "rawSongId": current.raw_song_id,
                "title": current.query.title,
                "artist": current.query.artist,
                "creditArtist": current.credit_artist,
                "durationMs": current.query.duration_ms,
            },
            "duration": duration,
            "source": {
                "kind": "local-import",
                "provider": "local-import",
                "label": "本地导入（仅本机）",
                "authorization": "local-user-file",
                "loginSupported": false,
                "qrSupported": false
            },
            "revision": latest_revision,
            "libraryRevision": latest_library_revision,
            "lyricsRevision": lyrics_revision,
            "storage": {
                "status": storage_status,
                "detail": storage_detail,
            }
        }),
    )
}

pub(crate) async fn lyrics_preview(Query(params): Query<LyricsPreviewQuery>) -> Response {
    let mode = params.mode.as_deref().unwrap_or("fixture").trim();
    match mode {
        "fixture" => {
            let lines = vec![
                LyricLine {
                    start_ms: 0,
                    end_ms: 4_000,
                    text: "原创测试 · 第一行".to_string(),
                    translation: Some("Synthetic fixture line one".to_string()),
                    roman: None,
                    words: Vec::new(),
                    agent: None,
                },
                LyricLine {
                    start_ms: 4_000,
                    end_ms: 8_000,
                    text: "只用于预览，不是外部歌词".to_string(),
                    translation: None,
                    roman: None,
                    words: Vec::new(),
                    agent: None,
                },
                LyricLine {
                    start_ms: 8_000,
                    end_ms: 12_000,
                    text: "舟粥电台 · 虚构样本".to_string(),
                    translation: None,
                    roman: None,
                    words: Vec::new(),
                    agent: None,
                },
                LyricLine {
                    start_ms: 12_000,
                    end_ms: 16_000,
                    text: "切换预设即可查看真实渲染".to_string(),
                    translation: None,
                    roman: None,
                    words: Vec::new(),
                    agent: None,
                },
            ];
            let document = LyricsDocument {
                provider: "test-fixture".to_string(),
                source_url: String::new(),
                track_id: "preview-fixture".to_string(),
                format: "fixture".to_string(),
                word_synced: false,
                lines,
                metadata: Default::default(),
            };
            let query = SongQuery {
                title: "原创测试歌词".to_string(),
                artist: Some("舟粥电台 · 虚构样本".to_string()),
                duration_ms: Some(16_000),
                duration_source: Some("fixture".to_string()),
                aliases: Vec::new(),
                ncm_id: None,
            };
            let lookup = LyricsLookup {
                query,
                metadata: None,
                duration: DurationResolution::known(16_000, "fixture"),
                lyrics: Some(document),
                lyrics_status: LyricsStatus::Found,
                attempts: vec![ProviderAttempt {
                    stage: "preview".to_string(),
                    provider: "test-fixture".to_string(),
                    status: "ok".to_string(),
                    detail: Some("原创虚构测试歌词，仅用于预览".to_string()),
                    elapsed_ms: 0,
                }],
                cached: false,
                generated_at: now_ms(),
            };
            Json(preview_response(
                "fixture",
                "原创测试歌词",
                Some("舟粥电台 · 虚构样本"),
                Some(16_000),
                lookup,
            ))
            .into_response()
        }
        "empty" => {
            let query = SongQuery {
                title: "无歌词空态预览".to_string(),
                artist: Some("舟粥电台 · 预览".to_string()),
                ..SongQuery::default()
            };
            let lookup = LyricsLookup {
                query,
                metadata: None,
                duration: DurationResolution::unknown(),
                lyrics: None,
                lyrics_status: LyricsStatus::NotFound,
                attempts: vec![ProviderAttempt {
                    stage: "preview".to_string(),
                    provider: "preview-empty".to_string(),
                    status: "not_found".to_string(),
                    detail: Some("无歌词空态预览，不调用第三方来源".to_string()),
                    elapsed_ms: 0,
                }],
                cached: false,
                generated_at: now_ms(),
            };
            Json(preview_response(
                "empty",
                "无歌词空态预览",
                Some("舟粥电台 · 预览"),
                None,
                lookup,
            ))
            .into_response()
        }
        _ => crate::json_response(
            StatusCode::BAD_REQUEST,
            json!({"ok": false, "error": "invalid_preview_mode", "message": "mode must be fixture or empty"}),
        ),
    }
}

fn preview_response(
    mode: &str,
    title: &str,
    artist: Option<&str>,
    duration_ms: Option<u64>,
    lookup: LyricsLookup,
) -> Value {
    let current = CurrentSongQuery {
        query: lookup.query.clone(),
        session_id: None,
        item_id: Some(format!("preview-{mode}")),
        raw_song_id: None,
        credit_artist: None,
        bound_song_id: None,
        binding: "preview",
        inferred: false,
        selected_candidate: None,
        candidates: Vec::new(),
        blocked_lookup: None,
        writeback_block: Some("preview-only"),
    };
    let source = source_json(&current, &lookup);
    json!({
        "ok": true,
        "lookup": lookup,
        "metadataSaved": false,
        "binding": binding_json(&current),
        "source": source,
        "fixture": true,
        "preview": true,
        "previewMode": mode,
        "song": {
            "sessionId": null,
            "itemId": format!("preview-{mode}"),
            "songId": null,
            "rawSongId": null,
            "title": title,
            "artist": artist,
            "durationMs": duration_ms
        },
        "revision": 0,
        "libraryRevision": 0,
        "lyricsRevision": 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zhouzhou_domain::SongLibrary;

    fn song(id: &str, title: &str, artist: Option<&str>) -> Song {
        let mut extra = serde_json::Map::new();
        if let Some(artist) = artist {
            extra.insert("artist".to_string(), Value::String(artist.to_string()));
        }
        Song {
            id: id.to_string(),
            title: title.to_string(),
            tags: Vec::new(),
            extra,
        }
    }

    fn runtime_with_songs(songs: Vec<Song>) -> CoreRuntime {
        CoreRuntime::fresh(
            json!({}),
            SongLibrary {
                songs,
                extra: Default::default(),
            },
            1_000,
        )
    }

    #[test]
    fn title_artist_credit_disambiguates_same_title_candidates() {
        let runtime = runtime_with_songs(vec![
            song("s1", "同名虚构曲", Some("甲歌手")),
            song("s2", "同名虚构曲", Some("乙歌手")),
        ]);
        let state = json!({
            "current": {
                "itemId": "q1",
                "kind": "song",
                "title": "同名虚构曲",
                "credit": {"artist": "乙歌手"}
            }
        });
        let matched = build_current_query(&runtime, &state);
        assert_eq!(matched.binding, "title_artist");
        assert_eq!(matched.raw_song_id, None);
        assert_eq!(matched.bound_song_id.as_deref(), Some("s2"));
        assert_eq!(matched.query.artist.as_deref(), Some("乙歌手"));
        assert_eq!(matched.candidates.len(), 2);
        assert_eq!(matched.selected_candidate.as_deref(), Some("s2"));
        assert_eq!(matched.writeback_block, None);

        let state = json!({
            "current": {
                "itemId": "q1",
                "kind": "song",
                "title": "同名虚构曲",
                "credit": {"artist": "丙歌手"}
            }
        });
        let ambiguous = build_current_query(&runtime, &state);
        assert_eq!(ambiguous.binding, "ambiguous");
        assert_eq!(ambiguous.bound_song_id, None);
        assert_eq!(ambiguous.query.artist.as_deref(), Some("丙歌手"));
        assert_eq!(ambiguous.candidates.len(), 2);
        assert_eq!(ambiguous.blocked_lookup, Some("ambiguous-song-binding"));
        assert_eq!(ambiguous.writeback_block, Some("ambiguous-song-binding"));
    }

    #[test]
    fn unique_title_without_library_artist_keeps_credit_artist_for_query() {
        let runtime = runtime_with_songs(vec![song("s1", "无署名虚构曲", None)]);
        let with_credit = json!({
            "current": {
                "itemId": "q1",
                "kind": "song",
                "title": "无署名虚构曲",
                "credit": {"artist": "乙歌手"}
            }
        });
        let current = build_current_query(&runtime, &with_credit);
        assert_eq!(current.binding, "title_credit_artist");
        assert_eq!(current.bound_song_id.as_deref(), Some("s1"));
        assert_eq!(current.query.artist.as_deref(), Some("乙歌手"));
        assert_eq!(current.writeback_block, None);

        let without_credit = json!({
            "current": {
                "itemId": "q1",
                "kind": "song",
                "title": "无署名虚构曲"
            }
        });
        let current = build_current_query(&runtime, &without_credit);
        assert_eq!(current.binding, "title_only");
        assert_eq!(current.bound_song_id.as_deref(), Some("s1"));
        assert_eq!(current.query.artist, None);
        assert_eq!(
            current.writeback_block,
            Some("artist-required-for-writeback")
        );
    }

    #[test]
    fn explicit_song_id_wins_over_same_title_credit() {
        let runtime = runtime_with_songs(vec![
            song("s1", "同名虚构曲", Some("甲歌手")),
            song("s2", "同名虚构曲", Some("乙歌手")),
        ]);
        let state = json!({
            "current": {
                "itemId": "q1",
                "kind": "song",
                "songId": "s2",
                "title": "同名虚构曲",
                "credit": {"artist": "甲歌手"}
            }
        });
        let current = build_current_query(&runtime, &state);
        assert_eq!(current.binding, "song_id");
        assert_eq!(current.raw_song_id.as_deref(), Some("s2"));
        assert_eq!(current.bound_song_id.as_deref(), Some("s2"));
        assert_eq!(current.query.artist.as_deref(), Some("乙歌手"));
    }

    fn store_entry(item_id: &str, text: &str) -> LocalLyricsEntry {
        LocalLyricsEntry {
            session_id: "sess-1".to_string(),
            item_id: item_id.to_string(),
            song_id: None,
            title: format!("虚构存储曲-{item_id}"),
            artist: Some("虚构歌手".to_string()),
            filename: Some("synthetic.lrc".to_string()),
            imported_at_ms: 1_000,
            revision: 0,
            document: LyricsDocument {
                provider: "local-import".to_string(),
                source_url: String::new(),
                track_id: String::new(),
                format: "lrc".to_string(),
                word_synced: false,
                lines: vec![LyricLine {
                    start_ms: 0,
                    end_ms: 1_000,
                    text: text.to_string(),
                    translation: None,
                    roman: None,
                    words: Vec::new(),
                    agent: None,
                }],
                metadata: Default::default(),
            },
        }
    }

    #[test]
    fn persistence_enforces_serialized_limit_and_preserves_confirmed_entries() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalLyricsStore::new(dir.path());
        let large_text = "虚".repeat(86_000);
        let initial = LocalLyricsFile {
            version: 3,
            revision: 32,
            entries: (0..32)
                .map(|index| {
                    let mut entry = store_entry(&format!("item-{index}"), &large_text);
                    entry.revision = index as u64 + 1;
                    entry
                })
                .collect(),
        };
        let initial_bytes = serde_json::to_vec_pretty(&initial).unwrap();
        assert!(
            initial_bytes.len() as u64 <= LOCAL_LYRICS_MAX_FILE_BYTES,
            "fixture must start below the limit: {} bytes",
            initial_bytes.len()
        );
        store.write_payload(&initial_bytes).unwrap();
        let before = fs::read(store.path()).unwrap();

        let oversized = store.save(store_entry("overflow", &large_text));
        assert!(matches!(
            oversized,
            Err(LocalSaveError::LimitExceeded { bytes })
                if bytes > LOCAL_LYRICS_MAX_FILE_BYTES
        ));
        assert_eq!(
            fs::read(store.path()).unwrap(),
            before,
            "rejected save must leave the confirmed file byte-for-byte intact"
        );
        let load = store.load();
        assert_eq!(load.status, "ok");
        assert_eq!(load.entries.len(), 32);

        let saved_revision = store
            .save(store_entry("new-item", "虚构小条目"))
            .expect("a small save after rejection should succeed");
        assert_eq!(saved_revision, 33);
        let restarted = LocalLyricsStore::new(dir.path());
        let load = restarted.load();
        assert_eq!(load.status, "ok");
        assert_eq!(load.entries.len(), 33);
        assert!(load.entries.iter().any(|entry| entry.item_id == "item-0"));
        let newest = load
            .entries
            .iter()
            .find(|entry| entry.item_id == "new-item")
            .unwrap();
        assert_eq!(newest.revision, 33);
        assert_eq!(
            restarted.item_revision(Some("sess-1"), Some("new-item")),
            33
        );
        assert_eq!(restarted.global_revision(), 33);
    }

    #[test]
    fn persistence_distinguishes_missing_corrupt_backup_and_over_limit() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalLyricsStore::new(dir.path());
        let missing = store.load();
        assert_eq!(missing.status, "empty");
        assert!(missing.entries.is_empty());

        store.save(store_entry("item-1", "虚构第一版")).unwrap();
        let valid = fs::read(store.path()).unwrap();
        fs::copy(store.path(), store.backup_path()).unwrap();

        fs::write(store.path(), b"{not valid json").unwrap();
        let corrupted = store.load();
        assert_eq!(corrupted.status, "backup");
        assert_eq!(corrupted.entries.len(), 1);
        assert!(corrupted
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("invalid JSON")));
        let refused = store.save(store_entry("item-2", "不应覆盖损坏文件"));
        assert!(matches!(refused, Err(LocalSaveError::Unreadable(_))));
        assert_eq!(fs::read(store.path()).unwrap(), b"{not valid json");

        let mut oversized = valid.clone();
        oversized.resize(LOCAL_LYRICS_MAX_FILE_BYTES as usize + 16, b' ');
        fs::write(store.path(), oversized).unwrap();
        let over_limit = store.load();
        assert_eq!(over_limit.status, "backup");
        assert!(over_limit
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("exceeding")));
        let refused = store.save(store_entry("item-3", "不应覆盖超限文件"));
        assert!(matches!(refused, Err(LocalSaveError::Unreadable(_))));

        fs::remove_file(store.path()).unwrap();
        let backup_only = store.load();
        assert_eq!(backup_only.status, "backup");
        assert_eq!(backup_only.entries.len(), 1);
    }

    fn current_query(
        session_id: &str,
        item_id: &str,
        title: &str,
        bound_song_id: Option<&str>,
    ) -> CurrentSongQuery {
        CurrentSongQuery {
            query: SongQuery {
                title: title.to_string(),
                ..SongQuery::default()
            },
            session_id: Some(session_id.to_string()),
            item_id: Some(item_id.to_string()),
            raw_song_id: None,
            credit_artist: None,
            bound_song_id: bound_song_id.map(str::to_string),
            binding: "unbound",
            inferred: false,
            selected_candidate: None,
            candidates: Vec::new(),
            blocked_lookup: None,
            writeback_block: None,
        }
    }

    fn stored_line_text(entry: &LocalLyricsEntry) -> &str {
        entry.document.lines[0].text.as_str()
    }

    #[test]
    fn local_store_scopes_q1_per_session_and_never_attaches_legacy_entries() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalLyricsStore::new(dir.path());
        let legacy = json!({
            "version": 2,
            "revision": 1,
            "entries": [{
                "itemId": "q_1",
                "songId": null,
                "title": "同名虚构曲",
                "artist": "虚构歌手",
                "filename": "legacy.lrc",
                "importedAtMs": 1000,
                "revision": 1,
                "document": {
                    "provider": "local-import",
                    "sourceUrl": "",
                    "trackId": "",
                    "format": "lrc",
                    "wordSynced": false,
                    "lines": [{
                        "startMs": 0,
                        "endMs": 1000,
                        "text": "旧版歌词",
                        "translation": null,
                        "roman": null,
                        "words": [],
                        "agent": null
                    }],
                    "metadata": {}
                }
            }]
        });
        fs::write(store.path(), serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();

        let loaded = store.load();
        assert_eq!(loaded.status, "ok");
        assert_eq!(loaded.entries.len(), 1);
        assert!(loaded.entries[0].session_id.is_empty());
        assert!(store
            .find(&current_query("sess-A", "q_1", "同名虚构曲", None))
            .is_none());
        assert_eq!(
            store.item_revision(Some("sess-A"), Some("q_1")),
            0,
            "legacy entries without a session must not count for a new session"
        );

        let mut a_entry = store_entry("q_1", "A 场次歌词");
        a_entry.session_id = "sess-A".to_string();
        a_entry.title = "同名虚构曲".to_string();
        assert_eq!(store.save(a_entry).unwrap(), 2);
        let found_a = store
            .find(&current_query("sess-A", "q_1", "同名虚构曲", None))
            .expect("session A should find its own q_1");
        assert_eq!(stored_line_text(&found_a), "A 场次歌词");
        assert!(store
            .find(&current_query("sess-B", "q_1", "同名虚构曲", None))
            .is_none());

        let mut b_entry = store_entry("q_1", "B 场次歌词");
        b_entry.session_id = "sess-B".to_string();
        b_entry.title = "同名虚构曲".to_string();
        assert_eq!(store.save(b_entry).unwrap(), 3);

        let restarted = LocalLyricsStore::new(dir.path());
        let found_a = restarted
            .find(&current_query("sess-A", "q_1", "同名虚构曲", None))
            .expect("session A must survive session B and restart");
        let found_b = restarted
            .find(&current_query("sess-B", "q_1", "同名虚构曲", None))
            .expect("session B must find its own q_1");
        assert_eq!(stored_line_text(&found_a), "A 场次歌词");
        assert_eq!(stored_line_text(&found_b), "B 场次歌词");
        assert_eq!(restarted.item_revision(Some("sess-A"), Some("q_1")), 2);
        assert_eq!(restarted.item_revision(Some("sess-B"), Some("q_1")), 3);
        assert_eq!(restarted.item_revision(None, Some("q_1")), 0);

        let after = restarted.load();
        assert_eq!(after.entries.len(), 3);
        let legacy_after = after
            .entries
            .iter()
            .find(|entry| entry.session_id.is_empty())
            .expect("legacy entry must be preserved without auto-attachment");
        assert_eq!(stored_line_text(legacy_after), "旧版歌词");
    }

    #[test]
    fn local_store_does_not_attach_unbound_import_to_explicitly_bound_song() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalLyricsStore::new(dir.path());
        let mut entry = store_entry("q_1", "未绑定导入");
        entry.session_id = "sess-A".to_string();
        entry.title = "同名虚构曲".to_string();
        entry.song_id = None;
        store.save(entry).unwrap();

        assert!(store
            .find(&current_query("sess-A", "q_1", "同名虚构曲", None))
            .is_some());
        assert!(
            store
                .find(&current_query("sess-A", "q_1", "同名虚构曲", Some("lib-A")))
                .is_none(),
            "an import saved without a songId must not silently attach after explicit binding"
        );
    }

    #[test]
    fn local_store_candidate_preview_reads_unbound_import_and_binding_migrates_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalLyricsStore::new(dir.path());
        let mut entry = store_entry("q_1", "候选绑定前原创歌词");
        entry.session_id = "sess-A".to_string();
        entry.title = "同名虚构曲".to_string();
        entry.song_id = None;
        store.save(entry).unwrap();

        let mut preview = current_query("sess-A", "q_1", "同名虚构曲", Some("lib-B"));
        preview.binding = "selected_candidate";
        preview.selected_candidate = Some("lib-B".to_string());
        assert!(store.find(&preview).is_some());
        assert_eq!(
            store.load().entries[0].song_id,
            None,
            "candidate preview must stay read-only"
        );
        assert!(store
            .find(&current_query("sess-A", "q_1", "同名虚构曲", Some("lib-B")))
            .is_none());

        assert!(!store
            .migrate_unbound_to_song("sess-B", "q_1", "同名虚构曲", "lib-B")
            .unwrap());
        assert_eq!(store.load().entries[0].song_id, None);
        assert!(store
            .migrate_unbound_to_song("sess-A", "q_1", "同名虚构曲", "lib-B")
            .unwrap());
        assert!(store
            .find(&current_query("sess-A", "q_1", "同名虚构曲", Some("lib-A")))
            .is_none());
        assert!(store
            .find(&current_query("sess-A", "q_1", "同名虚构曲", Some("lib-B")))
            .is_some());
        assert_eq!(store.load().entries[0].song_id.as_deref(), Some("lib-B"));
        assert_eq!(store.item_revision(Some("sess-A"), Some("q_1")), 2);
        assert!(!store
            .migrate_unbound_to_song("sess-A", "q_1", "同名虚构曲", "lib-A")
            .unwrap());
    }

    #[test]
    fn local_store_rejects_entries_without_session_identity() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalLyricsStore::new(dir.path());
        let mut entry = store_entry("q_1", "无场次");
        entry.session_id.clear();
        assert!(matches!(store.save(entry), Err(LocalSaveError::Unscoped)));
        assert_eq!(store.global_revision(), 0);
    }
}
