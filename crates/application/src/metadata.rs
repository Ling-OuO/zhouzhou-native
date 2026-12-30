use serde_json::{json, Map, Value};

use crate::{normalize_title, CoreRuntime};

#[derive(Debug, Clone, Copy, Default)]
pub struct MetadataResolution<'a> {
    pub title: &'a str,
    pub artist: Option<&'a str>,
    pub duration_ms: Option<u64>,
    pub duration_source: Option<&'a str>,
    pub metadata_provider: Option<&'a str>,
    pub track_id: Option<&'a str>,
}

pub(crate) fn apply_song_metadata_fields(extra: &mut Map<String, Value>, body: &Value) {
    match body.get("durationMs") {
        Some(Value::Null) => {
            extra.remove("durationMs");
        }
        Some(millis) if millis.is_u64() => {
            if let Some(millis) = millis.as_u64().filter(|millis| *millis > 0) {
                extra.insert("durationMs".into(), json!(millis));
                extra.insert("durationSec".into(), json!((millis + 500) / 1000));
                extra.remove("durationFallback");
            }
        }
        _ => {}
    }
    match body.get("durationSec") {
        Some(Value::Null) => {
            extra.remove("durationSec");
            extra.remove("durationMs");
            extra.remove("durationSource");
        }
        Some(seconds) if seconds.is_u64() => {
            let seconds = seconds.as_u64().unwrap_or(0);
            if seconds > 0 {
                extra.insert("durationSec".into(), json!(seconds));
                extra.remove("durationMs");
                extra.remove("durationFallback");
                if !body.get("durationSource").is_some_and(Value::is_string) {
                    extra.insert("durationSource".into(), Value::String("manual".to_string()));
                }
            }
        }
        _ => {}
    }
    if let Some(source) = body
        .get("durationSource")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|source| !source.is_empty())
    {
        extra.insert("durationSource".into(), Value::String(source.to_string()));
    }
    if let Some(aliases) = body.get("aliases").and_then(Value::as_array) {
        if aliases.iter().all(Value::is_string) {
            let names = aliases
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(Value::from)
                .collect();
            extra.insert("aliases".into(), Value::Array(names));
        }
    }
    if let Some(allowed) = body.get("allowBlindbox").and_then(Value::as_bool) {
        extra.insert("allowBlindbox".into(), Value::Bool(allowed));
    }
}

impl CoreRuntime {
    pub fn apply_metadata_resolution(
        &mut self,
        resolution: MetadataResolution<'_>,
        now: i64,
    ) -> Result<bool, String> {
        let MetadataResolution {
            title,
            artist,
            duration_ms,
            duration_source,
            metadata_provider,
            track_id,
        } = resolution;
        let normalized = normalize_title(title);
        if normalized.is_empty() {
            return Ok(false);
        }
        let Some(index) = self.library.songs.iter().position(|song| {
            normalize_title(&song.title) == normalized
                || song
                    .aliases()
                    .any(|alias| normalize_title(alias) == normalized)
        }) else {
            return Ok(false);
        };
        let mut changed = false;
        {
            let song = &mut self.library.songs[index];
            let has_duration = song
                .extra
                .get("durationMs")
                .and_then(Value::as_u64)
                .is_some_and(|millis| millis > 0)
                || song
                    .extra
                    .get("durationSec")
                    .and_then(Value::as_u64)
                    .is_some_and(|seconds| seconds > 0);
            if !has_duration {
                if let Some(millis) = duration_ms.filter(|millis| *millis > 0) {
                    song.extra.insert("durationMs".into(), json!(millis));
                    song.extra
                        .insert("durationSec".into(), json!((millis + 500) / 1000));
                    song.extra.insert(
                        "durationSource".into(),
                        Value::String(
                            duration_source
                                .map(str::trim)
                                .filter(|source| !source.is_empty())
                                .unwrap_or("metadata")
                                .to_string(),
                        ),
                    );
                    changed = true;
                }
            }
            let artist = artist.map(str::trim).filter(|artist| !artist.is_empty());
            if let Some(artist) = artist {
                let existing_artist = song
                    .extra
                    .get("artist")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if existing_artist.is_empty() {
                    song.extra
                        .insert("artist".into(), Value::String(artist.to_string()));
                    changed = true;
                }
            }
            if let Some(provider) = metadata_provider
                .map(str::trim)
                .filter(|provider| !provider.is_empty())
            {
                let existing_provider = song
                    .extra
                    .get("metadataProvider")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if existing_provider.is_empty() {
                    song.extra.insert(
                        "metadataProvider".into(),
                        Value::String(provider.to_string()),
                    );
                    changed = true;
                }
            }
            if let Some(track_id) = track_id
                .map(str::trim)
                .filter(|track_id| !track_id.is_empty())
            {
                let existing_track = song
                    .extra
                    .get("metadataTrackId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if existing_track.is_empty() {
                    song.extra.insert(
                        "metadataTrackId".into(),
                        Value::String(track_id.to_string()),
                    );
                    changed = true;
                }
                if track_id.chars().all(|character| character.is_ascii_digit()) {
                    let existing_ncm = song
                        .extra
                        .get("ncmId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    if existing_ncm.is_empty() {
                        song.extra
                            .insert("ncmId".into(), Value::String(track_id.to_string()));
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return Ok(false);
        }
        self.mark_dirty(true);
        self.persist_library()?;
        self.push(now);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreRuntime;
    use serde_json::json;
    use zhouzhou_domain::{Song, SongLibrary};

    #[test]
    fn manual_metadata_accepts_precise_milliseconds_and_clears_stale_fields() {
        let mut extra = Map::new();
        apply_song_metadata_fields(&mut extra, &json!({"durationMs": 270738}));
        assert_eq!(extra["durationMs"], json!(270_738));
        assert_eq!(extra["durationSec"], json!(271));
        apply_song_metadata_fields(&mut extra, &json!({"durationSec": 200}));
        assert_eq!(extra["durationSec"], json!(200));
        assert!(extra.get("durationMs").is_none());
        assert_eq!(extra["durationSource"], json!("manual"));
        apply_song_metadata_fields(&mut extra, &json!({"durationSec": null}));
        assert!(extra.get("durationSec").is_none());
        assert!(extra.get("durationSource").is_none());
    }

    #[test]
    fn resolved_metadata_fills_only_missing_duration_and_artist() {
        let mut runtime = CoreRuntime::fresh(
            json!({}),
            SongLibrary {
                songs: vec![Song {
                    id: "s1".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: Map::new(),
                }],
                extra: Map::new(),
            },
            1_000,
        );
        let changed = runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    title: "晴天",
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                },
                1_000,
            )
            .unwrap();
        assert!(changed);
        let song = &runtime.library().songs[0];
        assert_eq!(song.duration_ms(), Some(269_000));
        assert_eq!(song.duration_source(), "netease");
        assert_eq!(song.extra["artist"], json!("周杰伦"));
        assert_eq!(song.extra["ncmId"], json!("186016"));
        assert!(!runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    title: "晴天",
                    artist: Some("周杰伦"),
                    duration_ms: Some(123_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("999"),
                },
                2_000,
            )
            .unwrap());
        assert_eq!(runtime.library().songs[0].duration_ms(), Some(269_000));
    }
}
