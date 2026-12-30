use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zhouzhou_lyrics_provider::{LyricsLookup, SongMetadata, SongQuery};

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

async fn current_query(context: &ServerContext) -> (SongQuery, Option<String>) {
    let runtime = context.runtime.lock().await;
    let parts = runtime.view_parts(now_ms());
    let Some(current) = parts.state.get("current").filter(|value| !value.is_null()) else {
        return (SongQuery::default(), None);
    };
    if current.get("kind").and_then(Value::as_str) != Some("song") {
        return (SongQuery::default(), None);
    }
    let title = current
        .get("title")
        .and_then(Value::as_str)
        .or_else(|| current.get("value").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    if title.is_empty() {
        return (SongQuery::default(), None);
    }
    let song_id = current.get("songId").and_then(Value::as_str).unwrap_or("");
    let song = runtime.library().songs.iter().find(|song| {
        (!song_id.is_empty() && song.id == song_id)
            || song.title == title
            || song.aliases().any(|alias| alias == title)
    });
    let artist = song
        .and_then(|song| song.extra.get("artist"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|artist| !artist.is_empty())
        .map(str::to_string)
        .or_else(|| {
            current
                .pointer("/credit/artist")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|artist| !artist.is_empty())
                .map(str::to_string)
        });
    let duration_ms = song.and_then(|song| song.duration_ms());
    let duration_source = duration_ms.map(|_| {
        song.map(|song| song.duration_source().to_string())
            .filter(|source| source != "unknown")
            .unwrap_or_else(|| "library".to_string())
    });
    let ncm_id = song.and_then(|song| song.ncm_id()).map(str::to_string);
    let aliases = song
        .map(|song| song.aliases().map(str::to_string).collect())
        .unwrap_or_default();
    let item_id = current
        .get("itemId")
        .and_then(Value::as_str)
        .map(str::to_string);
    (
        SongQuery {
            title,
            artist,
            duration_ms,
            duration_source,
            aliases,
            ncm_id,
        },
        item_id,
    )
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
    query: &SongQuery,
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
            title: &query.title,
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
    let (query, item_id) = current_query(&context).await;
    if query.title.trim().is_empty() {
        return Json(json!({
            "ok": true,
            "lookup": null,
            "song": null
        }))
        .into_response();
    }
    let lookup = context.lyrics.lookup(&query).await;
    let (metadata_saved, metadata_warning) = enrich_library(&context, &query, &lookup).await;
    let mut body = json!({
        "ok": true,
        "lookup": lookup,
        "metadataSaved": metadata_saved,
        "song": {
            "itemId": item_id,
            "title": query.title,
            "artist": query.artist,
        }
    });
    if let Some(warning) = metadata_warning {
        if let Some(object) = body.as_object_mut() {
            object.insert("metadataWarning".to_string(), Value::String(warning));
        }
    }
    Json(body).into_response()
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
