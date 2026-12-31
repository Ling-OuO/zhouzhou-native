mod cache;
mod lrc;
mod matching;
mod provider;
mod ttml;

pub use lrc::parse_lrc;
pub use matching::{match_score, normalize_artist, normalize_title, split_artists};
pub use provider::{
    AmllSource, LyricsLookup, LyricsProvider, NetEaseEndpoints, ProviderAttempt, ProviderConfig,
    ProviderError, ResolvedLyricsProvider, UnavailableLyricsProvider,
};
pub use ttml::{parse_ttml, TtmlParseError};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongQuery {
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_source: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ncm_id: Option<String>,
}

impl SongQuery {
    pub fn new(title: impl Into<String>, artist: Option<String>) -> Self {
        Self {
            title: title.into(),
            artist: artist.filter(|value| !value.trim().is_empty()),
            ..Self::default()
        }
    }

    pub fn cache_key(&self) -> String {
        let title = normalize_title(&self.title);
        let artist = self
            .artist
            .as_deref()
            .map(normalize_artist)
            .unwrap_or_default();
        let ncm_id = self.ncm_id.as_deref().unwrap_or("").trim();
        format!("{title}|{artist}|{ncm_id}")
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongMetadata {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DurationStatus {
    Known,
    Unknown,
    Fallback,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DurationResolution {
    pub duration_ms: Option<u64>,
    pub source: String,
    pub status: DurationStatus,
    pub fallback: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl DurationResolution {
    pub fn known(duration_ms: u64, source: impl Into<String>) -> Self {
        Self {
            duration_ms: Some(duration_ms),
            source: source.into(),
            status: DurationStatus::Known,
            fallback: false,
            note: None,
        }
    }

    pub fn unknown() -> Self {
        Self {
            duration_ms: None,
            source: "unknown".to_string(),
            status: DurationStatus::Unknown,
            fallback: false,
            note: Some("未找到可验证的歌曲时长，未使用默认 4:00".to_string()),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricWord {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub start_ms: u64,
    #[serde(default)]
    pub end_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    #[serde(default)]
    pub start_ms: u64,
    #[serde(default)]
    pub end_ms: u64,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roman: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<LyricWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsDocument {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub word_synced: bool,
    #[serde(default)]
    pub lines: Vec<LyricLine>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, Vec<String>>,
}

impl LyricsDocument {
    pub fn has_timed_lines(&self) -> bool {
        self.lines.iter().any(|line| line.end_ms > line.start_ms)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsStatus {
    Found,
    NotFound,
    Timeout,
    RateLimited,
    Unauthorized,
    Unavailable,
    Invalid,
}

impl LyricsStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Found => "found",
            Self::NotFound => "not_found",
            Self::Timeout => "timeout",
            Self::RateLimited => "rate_limited",
            Self::Unauthorized => "unauthorized",
            Self::Unavailable => "unavailable",
            Self::Invalid => "invalid",
        }
    }
}
