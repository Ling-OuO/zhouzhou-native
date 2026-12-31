use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zhouzhou_domain::Song;
use zhouzhou_lyrics_provider::{
    DurationResolution, LyricsLookup, LyricsStatus, ProviderAttempt, SongMetadata, SongQuery,
};

use crate::{now_ms, ServerContext};

const PRESETS_CONFIG: &str = include_str!("../../../assets/lyrics-overlay/presets.json");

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

async fn current_query(context: &ServerContext) -> CurrentSongQuery {
    let runtime = context.runtime.lock().await;
    let parts = runtime.view_parts(now_ms());
    let Some(current) = parts.state.get("current").filter(|value| !value.is_null()) else {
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
        }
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

async fn enrich_library(
    context: &ServerContext,
    current: &CurrentSongQuery,
    lookup: &LyricsLookup,
) -> (bool, Option<String>) {
    let Some(metadata) = lookup.metadata.as_ref() else {
        return (false, None);
    };
    let artist = metadata_artist(metadata);
    let duration_ms = lookup.duration.duration_ms;
    let duration_source = lookup.duration.source.as_str();
    let provider = (!metadata.provider.is_empty()).then_some(metadata.provider.as_str());
    let track_id = (!metadata.track_id.is_empty()).then_some(metadata.track_id.as_str());
    let mut runtime = context.runtime.lock().await;
    match runtime.apply_metadata_resolution(
        zhouzhou_application::MetadataResolution {
            song_id: current.bound_song_id.as_deref(),
            title: &current.query.title,
            expected_artist: current.query.artist.as_deref(),
            artist: artist.as_deref(),
            duration_ms,
            duration_source: Some(duration_source),
            metadata_provider: provider,
            track_id,
        },
        now_ms(),
    ) {
        Ok(changed) => (changed, None),
        Err(error) => (false, Some(error)),
    }
}

pub(crate) async fn lyrics_current(State(context): State<ServerContext>) -> Response {
    let current = current_query(&context).await;
    if current.query.title.trim().is_empty() {
        return Json(json!({
            "ok": true,
            "lookup": null,
            "metadataSaved": false,
            "binding": binding_json(&current),
            "song": null,
        }))
        .into_response();
    }
    let lookup = lookup_for_current(&context, &current).await;
    Json(current_response(&current, lookup, false, None)).into_response()
}

pub(crate) async fn lyrics_current_resolve(State(context): State<ServerContext>) -> Response {
    let current = current_query(&context).await;
    if current.query.title.trim().is_empty() {
        return Json(json!({
            "ok": true,
            "lookup": null,
            "metadataSaved": false,
            "binding": binding_json(&current),
            "song": null,
        }))
        .into_response();
    }
    let lookup = lookup_for_current(&context, &current).await;
    let (metadata_saved, metadata_warning) = if let Some(reason) = current.writeback_block {
        (false, Some(reason.to_string()))
    } else {
        enrich_library(&context, &current, &lookup).await
    };
    Json(current_response(
        &current,
        lookup,
        metadata_saved,
        metadata_warning,
    ))
    .into_response()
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
