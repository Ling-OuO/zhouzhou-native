use serde_json::{json, Map, Value};
use zhouzhou_domain::Song;

use crate::{normalize_title, CoreRuntime};

#[derive(Debug, Clone, Copy, Default)]
pub struct MetadataResolution<'a> {
    pub song_id: Option<&'a str>,
    pub item_id: Option<&'a str>,
    pub expected_revision: Option<u64>,
    pub title: &'a str,
    pub expected_artist: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub duration_ms: Option<u64>,
    pub duration_source: Option<&'a str>,
    pub metadata_provider: Option<&'a str>,
    pub track_id: Option<&'a str>,
}

fn normalize_artist(value: &str) -> String {
    const IGNORED: &[char] = &[
        '·', '・', '•', ',', '，', '.', '。', '!', '！', '?', '？', '\'', '"', '“', '”', '‘', '’',
        '(', ')', '（', '）', '[', ']', '【', '】', '-', '—', '_', '~', '～', ':', '：', ';', '；',
        '/', '\\', '|',
    ];
    value
        .chars()
        .map(|character| {
            if ('\u{FF01}'..='\u{FF5E}').contains(&character) {
                char::from_u32(character as u32 - 0xFEE0).unwrap_or(character)
            } else {
                character
            }
        })
        .flat_map(char::to_lowercase)
        .filter(|character| !character.is_whitespace() && !IGNORED.contains(character))
        .collect()
}

fn artist_tokens(value: &str) -> Vec<String> {
    let mut normalized = value.to_string();
    for (from, to) in [
        ("feat.", "&"),
        ("Feat.", "&"),
        ("FEAT.", "&"),
        ("featuring", "&"),
        ("Featuring", "&"),
        ("ft.", "&"),
        ("FT.", "&"),
        ("×", "&"),
    ] {
        normalized = normalized.replace(from, to);
    }
    normalized
        .split(['&', ',', '，', '/', '、', ';', '；', '|'])
        .map(normalize_artist)
        .filter(|token| !token.is_empty())
        .collect()
}

fn artist_matches(expected: &str, candidate: &str) -> bool {
    let expected_normalized = normalize_artist(expected);
    let candidate_normalized = normalize_artist(candidate);
    if expected_normalized.is_empty() || candidate_normalized.is_empty() {
        return false;
    }
    if expected_normalized == candidate_normalized {
        return true;
    }
    let candidate_tokens = artist_tokens(candidate);
    artist_tokens(expected)
        .iter()
        .any(|token| candidate_tokens.iter().any(|other| token == other))
}

fn title_matches(song: &Song, normalized: &str) -> bool {
    normalize_title(&song.title) == normalized
        || song
            .aliases()
            .any(|alias| normalize_title(alias) == normalized)
}

fn song_artist(song: &Song) -> &str {
    song.extra
        .get("artist")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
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
    pub fn library_song_candidates_by_title(&self, title: &str) -> Vec<&Song> {
        let normalized = normalize_title(title);
        if normalized.is_empty() {
            return Vec::new();
        }
        self.library
            .songs
            .iter()
            .filter(|song| title_matches(song, &normalized))
            .collect()
    }

    pub fn library_song_candidates(
        &self,
        song_id: Option<&str>,
        title: &str,
        expected_artist: Option<&str>,
    ) -> Vec<&Song> {
        if let Some(song_id) = song_id {
            let song_id = song_id.trim();
            if song_id.is_empty() {
                return Vec::new();
            }
            return self
                .library
                .songs
                .iter()
                .filter(|song| song.id == song_id)
                .collect();
        }
        self.matching_song_indices(title, expected_artist)
            .into_iter()
            .filter_map(|index| self.library.songs.get(index))
            .collect()
    }

    fn title_candidate_indices(&self, normalized: &str) -> Vec<usize> {
        self.library
            .songs
            .iter()
            .enumerate()
            .filter(|(_, song)| title_matches(song, normalized))
            .map(|(index, _)| index)
            .collect()
    }

    fn matching_song_indices(&self, title: &str, expected_artist: Option<&str>) -> Vec<usize> {
        let normalized = normalize_title(title);
        if normalized.is_empty() {
            return Vec::new();
        }
        let Some(expected_artist) = expected_artist
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
        else {
            return Vec::new();
        };
        let title_indices = self.title_candidate_indices(&normalized);
        title_indices
            .into_iter()
            .filter(|&index| {
                let candidate_artist = song_artist(&self.library.songs[index]);
                !candidate_artist.is_empty() && artist_matches(expected_artist, candidate_artist)
            })
            .collect()
    }

    fn metadata_target_index(&self, resolution: &MetadataResolution<'_>) -> Option<usize> {
        if let Some(song_id) = resolution.song_id {
            let song_id = song_id.trim();
            if song_id.is_empty() {
                return None;
            }
            let mut matches = self
                .library
                .songs
                .iter()
                .enumerate()
                .filter(|(_, song)| song.id == song_id);
            let first = matches.next()?;
            return matches.next().is_none().then_some(first.0);
        }
        let mut matches = self
            .matching_song_indices(resolution.title, resolution.expected_artist)
            .into_iter();
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    pub fn apply_metadata_resolution(
        &mut self,
        resolution: MetadataResolution<'_>,
        now: i64,
    ) -> Result<bool, String> {
        if let Some(expected_revision) = resolution.expected_revision {
            if expected_revision != self.revision {
                return Err("stale-revision".to_string());
            }
        }
        if let Some(item_id) = resolution.item_id {
            let state = self.state_arc();
            let matches = state
                .current
                .as_ref()
                .is_some_and(|current| current.item_id == item_id);
            if !matches {
                return Err("stale-item".to_string());
            }
        }
        let Some(index) = self.metadata_target_index(&resolution) else {
            return Ok(false);
        };
        let MetadataResolution {
            artist,
            duration_ms,
            duration_source,
            metadata_provider,
            track_id,
            ..
        } = resolution;
        let mut next = self.library.clone();
        let mut changed = false;
        {
            let song = &mut next.songs[index];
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
        if let Some(persistence) = self.persistence.as_mut() {
            persistence
                .save_library(&next)
                .map_err(|error| format!("persistence-failed: {error}"))?;
        }
        self.library = next;
        self.mark_dirty(true);
        self.push(now);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoreRuntime, LastSession, RuntimePersistence};
    use serde_json::json;
    use zhouzhou_domain::{Song, SongLibrary, StoredEvent};

    fn song(id: &str, title: &str, artist: Option<&str>) -> Song {
        let mut extra = Map::new();
        if let Some(artist) = artist {
            extra.insert("artist".to_string(), json!(artist));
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
                extra: Map::new(),
            },
            1_000,
        )
    }

    struct FailingLibraryPersistence {
        message: String,
    }

    impl RuntimePersistence for FailingLibraryPersistence {
        fn append_events(
            &mut self,
            _session_id: &str,
            _events: &[StoredEvent],
        ) -> Result<(), String> {
            Ok(())
        }

        fn replace_session(
            &mut self,
            _session_id: &str,
            _events: &[StoredEvent],
        ) -> Result<(), String> {
            Ok(())
        }

        fn set_last(&mut self, _last: Option<&LastSession>) -> Result<(), String> {
            Ok(())
        }

        fn dismiss_last(&mut self, _session_id: &str) -> Result<(), String> {
            Ok(())
        }

        fn save_settings(&mut self, _settings: &Value) -> Result<(), String> {
            Ok(())
        }

        fn save_library(&mut self, _library: &SongLibrary) -> Result<(), String> {
            Err(self.message.clone())
        }
    }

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
        let mut runtime = runtime_with_songs(vec![song("s1", "晴天", None)]);
        let changed = runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: Some("s1"),
                    title: "晴天",
                    expected_artist: Some("周杰伦"),
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                    ..MetadataResolution::default()
                },
                1_000,
            )
            .unwrap();
        assert!(changed);
        assert_eq!(runtime.revision(), 1);
        let song = &runtime.library().songs[0];
        assert_eq!(song.duration_ms(), Some(269_000));
        assert_eq!(song.duration_source(), "netease");
        assert_eq!(song.extra["artist"], json!("周杰伦"));
        assert_eq!(song.extra["ncmId"], json!("186016"));
        assert!(!runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: Some("s1"),
                    title: "晴天",
                    expected_artist: Some("周杰伦"),
                    artist: Some("周杰伦"),
                    duration_ms: Some(123_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("999"),
                    ..MetadataResolution::default()
                },
                2_000,
            )
            .unwrap());
        assert_eq!(runtime.library().songs[0].duration_ms(), Some(269_000));
        assert_eq!(runtime.revision(), 1);
    }

    #[test]
    fn ambiguous_same_title_requires_unique_artist_match_and_supports_stable_song_id() {
        let mut runtime = runtime_with_songs(vec![
            song("s1", "晴天", Some("周杰伦")),
            song("s2", "晴天", Some("RyaVocal")),
        ]);

        assert!(!runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: None,
                    title: "晴天",
                    expected_artist: None,
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                    ..MetadataResolution::default()
                },
                1_000,
            )
            .unwrap());
        assert!(runtime
            .library()
            .songs
            .iter()
            .all(|song| song.duration_ms().is_none()));

        assert!(runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: None,
                    title: "晴天",
                    expected_artist: Some("周杰伦"),
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                    ..MetadataResolution::default()
                },
                2_000,
            )
            .unwrap());
        assert_eq!(runtime.library().songs[0].duration_ms(), Some(269_000));
        assert!(runtime.library().songs[1].duration_ms().is_none());

        assert!(runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: Some("s2"),
                    title: "晴天",
                    expected_artist: None,
                    artist: Some("RyaVocal"),
                    duration_ms: Some(180_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("999"),
                    ..MetadataResolution::default()
                },
                3_000,
            )
            .unwrap());
        assert_eq!(runtime.library().songs[1].duration_ms(), Some(180_000));
        assert_eq!(runtime.library().songs[0].duration_ms(), Some(269_000));
    }

    #[test]
    fn duplicate_same_title_and_artist_is_refused() {
        let mut runtime = runtime_with_songs(vec![
            song("s1", "晴天", Some("周杰伦")),
            song("s2", "晴天", Some("周杰伦")),
        ]);
        assert!(!runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: None,
                    title: "晴天",
                    expected_artist: Some("周杰伦"),
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                    ..MetadataResolution::default()
                },
                1_000,
            )
            .unwrap());
        assert!(runtime
            .library()
            .songs
            .iter()
            .all(|song| song.duration_ms().is_none()));
    }

    #[test]
    fn blank_artist_is_not_a_wildcard_among_duplicate_titles() {
        let mut runtime = runtime_with_songs(vec![
            song("s1", "晴天", None),
            song("s2", "晴天", Some("RyaVocal")),
        ]);

        assert!(!runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: None,
                    title: "晴天",
                    expected_artist: Some("周杰伦"),
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                    ..MetadataResolution::default()
                },
                1_000,
            )
            .unwrap());
        assert!(runtime
            .library()
            .songs
            .iter()
            .all(|song| song.duration_ms().is_none()));
        assert!(runtime
            .library_song_candidates(None, "晴天", Some("周杰伦"))
            .is_empty());
        assert_eq!(
            runtime
                .library_song_candidates(None, "晴天", Some("RyaVocal"))
                .iter()
                .map(|song| song.id.as_str())
                .collect::<Vec<_>>(),
            vec!["s2"]
        );
    }

    #[test]
    fn single_title_with_blank_artist_is_not_written_back() {
        let mut runtime = runtime_with_songs(vec![song("s1", "晴天", None)]);
        let library_before = runtime.library().clone();
        let revision_before = runtime.revision();

        let changed = runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: None,
                    title: "晴天",
                    expected_artist: Some("周杰伦"),
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                    ..MetadataResolution::default()
                },
                1_000,
            )
            .unwrap();

        assert!(!changed);
        assert_eq!(runtime.library(), &library_before);
        assert_eq!(runtime.revision(), revision_before);
        assert!(runtime
            .library_song_candidates(None, "晴天", Some("周杰伦"))
            .is_empty());
    }

    #[test]
    fn song_id_not_found_does_not_fall_back_to_title() {
        let mut runtime = runtime_with_songs(vec![song("s1", "晴天", Some("周杰伦"))]);
        let library_before = runtime.library().clone();
        let revision_before = runtime.revision();

        for song_id in ["missing", "   "] {
            let changed = runtime
                .apply_metadata_resolution(
                    MetadataResolution {
                        song_id: Some(song_id),
                        title: "晴天",
                        expected_artist: Some("周杰伦"),
                        artist: Some("周杰伦"),
                        duration_ms: Some(269_000),
                        duration_source: Some("netease"),
                        metadata_provider: Some("netease"),
                        track_id: Some("186016"),
                        ..MetadataResolution::default()
                    },
                    1_000,
                )
                .unwrap();

            assert!(!changed);
            assert_eq!(runtime.library(), &library_before);
            assert_eq!(runtime.revision(), revision_before);
            assert!(runtime
                .library_song_candidates(Some(song_id), "晴天", Some("周杰伦"))
                .is_empty());
        }
    }

    #[test]
    fn stale_revision_is_rejected_without_mutation() {
        let mut runtime = runtime_with_songs(vec![song("s1", "晴天", Some("周杰伦"))]);
        let library_before = runtime.library().clone();
        let revision_before = runtime.revision();
        let library_revision_before = runtime.library_revision();
        let mut notifications = runtime.subscribe();

        let result = runtime.apply_metadata_resolution(
            MetadataResolution {
                song_id: Some("s1"),
                title: "晴天",
                expected_artist: Some("周杰伦"),
                artist: Some("周杰伦"),
                duration_ms: Some(269_000),
                duration_source: Some("netease"),
                metadata_provider: Some("netease"),
                track_id: Some("186016"),
                expected_revision: Some(revision_before + 1),
                ..MetadataResolution::default()
            },
            2_000,
        );

        assert_eq!(result, Err("stale-revision".to_string()));
        assert_eq!(runtime.library(), &library_before);
        assert_eq!(runtime.revision(), revision_before);
        assert_eq!(runtime.library_revision(), library_revision_before);
        assert!(notifications.try_recv().is_err());
    }

    #[test]
    fn stale_item_id_is_rejected() {
        let mut runtime = runtime_with_songs(vec![song("s1", "晴天", Some("周杰伦"))]);
        runtime
            .perform_action("addSong", json!({"value": "晴天"}), 1_500)
            .unwrap();
        let current_item_id = runtime
            .state()
            .current
            .expect("current item after addSong")
            .item_id;
        let library_before = runtime.library().clone();
        let revision_before = runtime.revision();

        let result = runtime.apply_metadata_resolution(
            MetadataResolution {
                song_id: Some("s1"),
                item_id: Some("q_missing"),
                title: "晴天",
                expected_artist: Some("周杰伦"),
                artist: Some("周杰伦"),
                duration_ms: Some(269_000),
                duration_source: Some("netease"),
                metadata_provider: Some("netease"),
                track_id: Some("186016"),
                ..MetadataResolution::default()
            },
            2_000,
        );

        assert_eq!(result, Err("stale-item".to_string()));
        assert_eq!(runtime.library(), &library_before);
        assert_eq!(runtime.revision(), revision_before);

        let changed = runtime
            .apply_metadata_resolution(
                MetadataResolution {
                    song_id: Some("s1"),
                    item_id: Some(&current_item_id),
                    expected_revision: Some(revision_before),
                    title: "晴天",
                    expected_artist: Some("周杰伦"),
                    artist: Some("周杰伦"),
                    duration_ms: Some(269_000),
                    duration_source: Some("netease"),
                    metadata_provider: Some("netease"),
                    track_id: Some("186016"),
                },
                2_500,
            )
            .unwrap();

        assert!(changed);
        assert_eq!(runtime.library().songs[0].duration_ms(), Some(269_000));
        assert_eq!(runtime.revision(), revision_before + 1);
    }

    #[test]
    fn persistence_failure_leaves_library_and_revision_unchanged() {
        let mut runtime = runtime_with_songs(vec![song("s1", "晴天", Some("周杰伦"))]);
        runtime.set_persistence(Box::new(FailingLibraryPersistence {
            message: "disk full".to_string(),
        }));
        let library_before = runtime.library().clone();
        let revision_before = runtime.revision();
        let library_revision_before = runtime.library_revision();
        let mut notifications = runtime.subscribe();

        let result = runtime.apply_metadata_resolution(
            MetadataResolution {
                song_id: Some("s1"),
                title: "晴天",
                expected_artist: Some("周杰伦"),
                artist: Some("周杰伦"),
                duration_ms: Some(269_000),
                duration_source: Some("netease"),
                metadata_provider: Some("netease"),
                track_id: Some("186016"),
                ..MetadataResolution::default()
            },
            2_000,
        );

        assert_eq!(result, Err("persistence-failed: disk full".to_string()));
        assert_eq!(runtime.library(), &library_before);
        assert_eq!(runtime.revision(), revision_before);
        assert_eq!(runtime.library_revision(), library_revision_before);
        assert!(notifications.try_recv().is_err());
    }
}
