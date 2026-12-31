use std::{
    collections::HashMap,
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
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex as AsyncMutex;
use zhouzhou_application::CoreRuntime;
use zhouzhou_domain::Song;
use zhouzhou_lyrics_provider::{
    DurationResolution, LyricsLookup, LyricsStatus, ProviderAttempt, SongMetadata, SongQuery,
};

use crate::{now_ms, ServerContext};

const PRESETS_CONFIG: &str = include_str!("../../../assets/lyrics-overlay/presets.json");
const RESOLVE_IDEMPOTENCY_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_IDEMPOTENCY_KEY_CHARS: usize = 128;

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
    context.lyrics.lookup(&current.query).await
}

fn current_response(
    current: &CurrentSongQuery,
    lookup: LyricsLookup,
    metadata_saved: bool,
    metadata_warning: Option<String>,
    revision: u64,
    library_revision: u64,
) -> Value {
    let mut body = json!({
        "ok": true,
        "lookup": lookup,
        "metadataSaved": metadata_saved,
        "binding": binding_json(current),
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

pub(crate) async fn lyrics_current(State(context): State<ServerContext>) -> Response {
    let snapshot = current_snapshot(&context).await;
    if snapshot.current.query.title.trim().is_empty() {
        return Json(json!({
            "ok": true,
            "lookup": null,
            "metadataSaved": false,
            "binding": binding_json(&snapshot.current),
            "song": null,
            "revision": snapshot.revision,
            "libraryRevision": snapshot.library_revision,
        }))
        .into_response();
    }
    let lookup = lookup_for_current(&context, &snapshot.current).await;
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
