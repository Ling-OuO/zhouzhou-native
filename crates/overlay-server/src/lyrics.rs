use std::{
    collections::HashMap,
    fs,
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
    entries: Vec<LocalLyricsEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalLyricsEntry {
    item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    song_id: Option<String>,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filename: Option<String>,
    imported_at_ms: i64,
    document: LyricsDocument,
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

    fn read_path(path: &Path) -> Option<LocalLyricsFile> {
        let metadata = fs::metadata(path).ok()?;
        if metadata.len() > LOCAL_LYRICS_MAX_FILE_BYTES {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        let mut parsed = serde_json::from_slice::<LocalLyricsFile>(&bytes).ok()?;
        if parsed.entries.len() > LOCAL_LYRICS_MAX_ENTRIES {
            parsed.entries.truncate(LOCAL_LYRICS_MAX_ENTRIES);
        }
        Some(parsed)
    }

    fn read(&self) -> Vec<LocalLyricsEntry> {
        Self::read_path(&self.path())
            .or_else(|| Self::read_path(&self.backup_path()))
            .map(|file| file.entries)
            .unwrap_or_default()
    }

    fn write(&self, entries: &[LocalLyricsEntry]) -> Result<(), String> {
        fs::create_dir_all(&self.directory).map_err(|error| error.to_string())?;
        let payload = serde_json::to_vec_pretty(&LocalLyricsFile {
            version: 1,
            entries: entries.to_vec(),
        })
        .map_err(|error| error.to_string())?;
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
        let item_id = current.item_id.as_deref()?;
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.read().into_iter().find(|entry| {
            entry.item_id == item_id
                && crate::normalize_title(&entry.title)
                    == crate::normalize_title(&current.query.title)
                && match (&current.bound_song_id, &entry.song_id) {
                    (Some(current_song), Some(saved_song)) => current_song == saved_song,
                    (None, Some(_)) => false,
                    (_, None) => true,
                }
        })
    }

    fn save(&self, entry: LocalLyricsEntry) -> Result<(), String> {
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut entries = self.read();
        entries.retain(|existing| existing.item_id != entry.item_id);
        entries.push(entry);
        if entries.len() > LOCAL_LYRICS_MAX_ENTRIES {
            let excess = entries.len() - LOCAL_LYRICS_MAX_ENTRIES;
            entries.drain(0..excess);
        }
        self.write(&entries)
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
    item_id: Option<String>,
    song_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    expected_revision: Option<u64>,
    idempotency_key: Option<String>,
}

impl ResolveRequest {
    fn has_explicit_identity(&self) -> bool {
        self.item_id.is_some()
            || self.song_id.is_some()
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
    item_id: Option<String>,
    bound_song_id: Option<String>,
    binding: &'static str,
    blocked_lookup: Option<&'static str>,
    writeback_block: Option<&'static str>,
}

impl CurrentSongQuery {
    fn empty() -> Self {
        Self {
            query: SongQuery::default(),
            item_id: None,
            bound_song_id: None,
            binding: "none",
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

fn bound_query(song: &Song, title: String) -> SongQuery {
    let (duration_ms, duration_source) = duration_fields(song);
    SongQuery {
        title,
        artist: song_artist(song),
        duration_ms,
        duration_source,
        aliases: song.aliases().map(str::to_string).collect(),
        ncm_id: song.ncm_id().map(str::to_string),
    }
}

fn build_current_query(runtime: &CoreRuntime, state: &Value) -> CurrentSongQuery {
    let Some(current) = state.get("current").filter(|value| !value.is_null()) else {
        return CurrentSongQuery::empty();
    };
    if current.get("kind").and_then(Value::as_str) != Some("song") {
        return CurrentSongQuery::empty();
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
            let query = bound_query(song, title);
            return CurrentSongQuery {
                query,
                item_id,
                bound_song_id: Some(song.id.clone()),
                binding: "song_id",
                blocked_lookup: None,
                writeback_block: None,
            };
        }
        return CurrentSongQuery {
            query: SongQuery {
                title: current_title,
                ..SongQuery::default()
            },
            item_id,
            bound_song_id: None,
            binding: "song_id_not_found",
            blocked_lookup: Some("song-id-not-found"),
            writeback_block: Some("song-id-not-found"),
        };
    }

    if current_title.is_empty() {
        return CurrentSongQuery::empty();
    }

    let title_candidates = runtime.library_song_candidates_by_title(&current_title);
    if title_candidates.len() > 1 {
        return CurrentSongQuery {
            query: SongQuery {
                title: current_title,
                ..SongQuery::default()
            },
            item_id,
            bound_song_id: None,
            binding: "ambiguous",
            blocked_lookup: Some("ambiguous-song-binding"),
            writeback_block: Some("ambiguous-song-binding"),
        };
    }

    if let Some(song) = title_candidates.first().copied() {
        if song_artist(song).is_some() {
            return CurrentSongQuery {
                query: bound_query(song, current_title),
                item_id,
                bound_song_id: Some(song.id.clone()),
                binding: "title_artist",
                blocked_lookup: None,
                writeback_block: None,
            };
        }
        return CurrentSongQuery {
            query: SongQuery {
                title: current_title,
                ..SongQuery::default()
            },
            item_id,
            bound_song_id: None,
            binding: "unbound",
            blocked_lookup: None,
            writeback_block: Some("artist-required-for-writeback"),
        };
    }

    CurrentSongQuery {
        query: SongQuery {
            title: current_title,
            artist: credit_artist,
            ..SongQuery::default()
        },
        item_id,
        bound_song_id: None,
        binding: "unbound",
        blocked_lookup: None,
        writeback_block: None,
    }
}

struct CurrentSnapshot {
    current: CurrentSongQuery,
    revision: u64,
    library_revision: u64,
}

async fn current_snapshot(context: &ServerContext) -> CurrentSnapshot {
    let runtime = context.runtime.lock().await;
    let parts = runtime.view_parts(now_ms());
    CurrentSnapshot {
        current: build_current_query(&runtime, &parts.state),
        revision: parts.revision,
        library_revision: parts.library_revision,
    }
}

fn binding_json(current: &CurrentSongQuery) -> Value {
    json!({
        "status": current.binding,
        "songId": current.bound_song_id.clone(),
        "writebackBlockedReason": current.writeback_block,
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
    if let Some(reason) = current.blocked_lookup {
        return unbound_lookup(&current.query, reason);
    }
    if let Some(entry) = context.local_lyrics.find(current) {
        return local_lookup(current, &entry);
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
    if lookup.lyrics_status == LyricsStatus::Unavailable {
        return json!({
            "kind": "unavailable",
            "provider": "",
            "label": "歌词来源不可用",
            "authorization": "none",
            "loginSupported": false,
            "qrSupported": false
        });
    }
    json!({
        "kind": "none",
        "provider": "",
        "label": current
            .blocked_lookup
            .map(|_| "未查询（当前曲目绑定不明确）")
            .unwrap_or("未找到歌词"),
        "authorization": "none",
        "loginSupported": false,
        "qrSupported": false
    })
}

fn current_response(
    current: &CurrentSongQuery,
    lookup: LyricsLookup,
    metadata_saved: bool,
    metadata_warning: Option<String>,
    revision: u64,
    library_revision: u64,
) -> Value {
    let source = source_json(current, &lookup);
    let mut body = json!({
        "ok": true,
        "lookup": lookup,
        "metadataSaved": metadata_saved,
        "binding": binding_json(current),
        "source": source,
        "fixture": false,
        "preview": false,
        "song": {
            "itemId": current.item_id.clone(),
            "songId": current.bound_song_id.clone(),
            "title": current.query.title.clone(),
            "artist": current.query.artist.clone(),
            "durationMs": current.query.duration_ms,
        },
        "revision": revision,
        "libraryRevision": library_revision,
    });
    if let Some(warning) = metadata_warning {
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
            .is_some_and(|current| normalized_artist(current) == normalized_artist(artist));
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
        trimmed_option(request.item_id.as_deref()),
        trimmed_option(request.song_id.as_deref()),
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
    let snapshot = current_snapshot(context).await;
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
    if snapshot.current.query.title.trim().is_empty() {
        let mut body = json!({
            "ok": true,
            "lookup": null,
            "metadataSaved": false,
            "binding": binding_json(&snapshot.current),
            "song": null,
            "revision": snapshot.revision,
            "libraryRevision": snapshot.library_revision,
        });
        attach_resolve_meta(&mut body, key, legacy);
        return ResolveOutcome::new(StatusCode::OK, body);
    }

    let lookup = lookup_for_current(context, &snapshot.current).await;
    let writeback = lookup_writeback(&lookup);
    let now = now_ms();
    let mut runtime = context.runtime.lock().await;
    let parts = runtime.view_parts(now);
    let latest = build_current_query(&runtime, &parts.state);
    if latest.item_id != snapshot.current.item_id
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

    let mut failure: Option<(StatusCode, &'static str, String)> = None;
    let (metadata_saved, metadata_warning) = if let Some(reason) = latest.writeback_block {
        (false, Some(reason.to_string()))
    } else if !writeback.has_metadata {
        (false, None)
    } else {
        let transaction = runtime.library_tx_snapshot();
        match runtime.apply_metadata_resolution(
            zhouzhou_application::MetadataResolution {
                song_id: snapshot.current.bound_song_id.as_deref(),
                item_id: snapshot.current.item_id.as_deref(),
                expected_revision: Some(snapshot.revision),
                title: &snapshot.current.query.title,
                expected_artist: snapshot.current.query.artist.as_deref(),
                artist: writeback.artist.as_deref(),
                duration_ms: writeback.duration_ms,
                duration_source: Some(writeback.duration_source.as_str()),
                metadata_provider: writeback.metadata_provider.as_deref(),
                track_id: writeback.track_id.as_deref(),
            },
            now,
        ) {
            Ok(changed) => (changed, None),
            Err(error) => {
                runtime.library_tx_restore(transaction);
                failure = Some(match error.as_str() {
                    "stale-revision" => (StatusCode::CONFLICT, "stale_revision", error),
                    "stale-item" => (StatusCode::CONFLICT, "stale_current", error),
                    _ => (StatusCode::SERVICE_UNAVAILABLE, "persistence_failed", error),
                });
                (false, None)
            }
        }
    };
    let revision = runtime.revision();
    let library_revision = runtime.library_revision();
    drop(runtime);

    if let Some((status, code, message)) = failure {
        return ResolveOutcome::new(
            status,
            error_body(code, Some(message), revision, library_revision),
        );
    }
    let mut body = current_response(
        &snapshot.current,
        lookup,
        metadata_saved,
        metadata_warning,
        revision,
        library_revision,
    );
    attach_resolve_meta(&mut body, key, legacy);
    ResolveOutcome::new(StatusCode::OK, body)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LyricsCurrentQuery {
    local_only: Option<String>,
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
    let snapshot = current_snapshot(&context).await;
    if snapshot.current.query.title.trim().is_empty() {
        return Json(json!({
            "ok": true,
            "lookup": null,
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
        }))
        .into_response();
    }
    let lookup = if params.is_local_only() {
        match context.local_lyrics.find(&snapshot.current) {
            Some(entry) => local_lookup(&snapshot.current, &entry),
            None => local_only_miss_lookup(&snapshot.current),
        }
    } else {
        lookup_for_current(&context, &snapshot.current).await
    };
    Json(current_response(
        &snapshot.current,
        lookup,
        false,
        None,
        snapshot.revision,
        snapshot.library_revision,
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
            .is_some_and(|current_artist| {
                normalized_artist(current_artist) == normalized_artist(artist)
            });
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
                    parts.revision,
                    parts.library_revision,
                ),
            );
        }
    };
    let filename = sanitized_filename(request.filename.as_deref());
    let entry = LocalLyricsEntry {
        item_id: current.item_id.clone().unwrap_or_default(),
        song_id: current.bound_song_id.clone(),
        title: current.query.title.clone(),
        artist: current.query.artist.clone(),
        filename: filename.clone(),
        imported_at_ms: now,
        document: document.clone(),
    };
    if entry.item_id.is_empty() {
        return crate::json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            error_body(
                "item_id_required",
                Some("当前曲目缺少 itemId，无法安全绑定本地歌词".to_string()),
                parts.revision,
                parts.library_revision,
            ),
        );
    }
    if let Err(error) = context.local_lyrics.save(entry) {
        return crate::json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            error_body(
                "local_lyrics_save_failed",
                Some(format!("本地歌词保存失败：{error}")),
                parts.revision,
                parts.library_revision,
            ),
        );
    }
    let duration = current_duration_resolution(&current);
    crate::json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "imported": true,
            "lineCount": document.lines.len(),
            "timed": timed,
            "filename": filename,
            "song": {
                "itemId": current.item_id,
                "songId": current.bound_song_id,
                "title": current.query.title,
                "artist": current.query.artist,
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
            "revision": parts.revision,
            "libraryRevision": parts.library_revision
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
        item_id: Some(format!("preview-{mode}")),
        bound_song_id: None,
        binding: "preview",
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
            "itemId": format!("preview-{mode}"),
            "songId": null,
            "title": title,
            "artist": artist,
            "durationMs": duration_ms
        },
        "revision": 0,
        "libraryRevision": 0
    })
}
