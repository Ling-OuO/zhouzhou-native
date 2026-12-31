use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use reqwest::header::{HeaderMap, ACCEPT, REFERER, RETRY_AFTER};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::cache::{CacheKind, TimedCache};
use crate::lrc::parse_lrc;
use crate::matching::match_score;
use crate::ttml::parse_ttml;
use crate::{DurationResolution, LyricsDocument, LyricsStatus, SongMetadata, SongQuery};

const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmllSource {
    pub name: String,
    pub template: String,
}

impl AmllSource {
    pub fn new(name: impl Into<String>, template: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            template: template.into(),
        }
    }

    fn url(&self, id: &str) -> String {
        self.template.replace("{id}", id)
    }
}

#[derive(Clone, Debug)]
pub struct NetEaseEndpoints {
    pub search: String,
    pub detail: String,
    pub lyric: String,
}

impl Default for NetEaseEndpoints {
    fn default() -> Self {
        Self {
            search: "https://music.163.com/api/search/get/web".to_string(),
            detail: "https://music.163.com/api/song/detail/".to_string(),
            lyric: "https://music.163.com/api/song/lyric".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProviderConfig {
    pub request_timeout: Duration,
    pub lookup_budget: Duration,
    pub retry_max_attempts: usize,
    pub retry_base_delay: Duration,
    pub retry_max_delay: Duration,
    pub retry_jitter: Duration,
    pub cache_ttl: Duration,
    pub miss_cache_ttl: Duration,
    pub failure_cache_ttl: Duration,
    pub cache_capacity: usize,
    pub netease_min_interval: Duration,
    pub amll_min_interval: Duration,
    pub max_response_bytes: usize,
    pub user_agent: String,
    pub netease: NetEaseEndpoints,
    pub amll_search: Option<String>,
    pub amll_raw_template: String,
    pub amll_sources: Vec<AmllSource>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(4),
            lookup_budget: Duration::from_secs(9),
            retry_max_attempts: 3,
            retry_base_delay: Duration::from_millis(200),
            retry_max_delay: Duration::from_secs(2),
            retry_jitter: Duration::from_millis(100),
            cache_ttl: Duration::from_secs(6 * 60 * 60),
            miss_cache_ttl: Duration::from_secs(30 * 60),
            failure_cache_ttl: Duration::from_secs(5),
            cache_capacity: 256,
            netease_min_interval: Duration::from_millis(250),
            amll_min_interval: Duration::from_millis(200),
            max_response_bytes: 2 * 1024 * 1024,
            user_agent: DEFAULT_USER_AGENT.to_string(),
            netease: NetEaseEndpoints::default(),
            amll_search: Some("https://api.amllhub.bikonoo.com/api/v1/search".to_string()),
            amll_raw_template:
                "https://api.amllhub.bikonoo.com/api/v1/lyrics/raw-lyrics/{file}".to_string(),
            amll_sources: vec![
                AmllSource::new(
                    "github-raw",
                    "https://raw.githubusercontent.com/amll-dev/amll-ttml-db/refs/heads/main/ncm-lyrics/{id}.ttml",
                ),
                AmllSource::new(
                    "amll-hub",
                    "https://api.amllhub.bikonoo.com/api/v1/lyrics/ncm-lyrics/{id}.ttml",
                ),
                AmllSource::new(
                    "stevexmh",
                    "https://amll-ttml-db.stevexmh.net/ncm/{id}",
                ),
                AmllSource::new(
                    "dimeta",
                    "https://amll.mirror.dimeta.top/api/db/ncm-lyrics/{id}.ttml",
                ),
                AmllSource::new(
                    "gdba",
                    "https://amll-ttml-db.gbclstudio.cn/ncm-lyrics/{id}.ttml",
                ),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderError {
    Timeout,
    RateLimited,
    NotFound,
    Http(u16),
    Unavailable(String),
    Invalid(String),
}

impl ProviderError {
    fn status(&self) -> LyricsStatus {
        match self {
            Self::Timeout => LyricsStatus::Timeout,
            Self::RateLimited => LyricsStatus::RateLimited,
            Self::NotFound => LyricsStatus::NotFound,
            Self::Http(408) => LyricsStatus::Timeout,
            Self::Http(429) => LyricsStatus::RateLimited,
            Self::Http(401 | 403) => LyricsStatus::Unauthorized,
            Self::Http(_) => LyricsStatus::Unavailable,
            Self::Unavailable(_) => LyricsStatus::Unavailable,
            Self::Invalid(_) => LyricsStatus::Invalid,
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::Timeout => "请求超时".to_string(),
            Self::RateLimited => "请求被限流".to_string(),
            Self::NotFound => "未收录".to_string(),
            Self::Http(401) => "需要授权（HTTP 401，当前不支持登录或扫码）".to_string(),
            Self::Http(403) => "来源拒绝访问（HTTP 403，当前不支持登录或扫码）".to_string(),
            Self::Http(code) => format!("HTTP {code}"),
            Self::Unavailable(message) | Self::Invalid(message) => message.clone(),
        }
    }

    fn is_retryable(&self) -> bool {
        match self {
            Self::Timeout | Self::RateLimited | Self::Unavailable(_) => true,
            Self::Http(code) => {
                *code == 408 || *code == 425 || *code == 429 || (500..=599).contains(code)
            }
            Self::NotFound | Self::Invalid(_) => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAttempt {
    pub stage: String,
    pub provider: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsLookup {
    pub query: SongQuery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<SongMetadata>,
    pub duration: DurationResolution,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lyrics: Option<LyricsDocument>,
    pub lyrics_status: LyricsStatus,
    #[serde(default)]
    pub attempts: Vec<ProviderAttempt>,
    pub cached: bool,
    pub generated_at: i64,
}

#[async_trait]
pub trait LyricsProvider: Send + Sync {
    async fn lookup(&self, query: &SongQuery) -> LyricsLookup;
}

pub struct UnavailableLyricsProvider {
    reason: String,
}

impl UnavailableLyricsProvider {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

#[async_trait]
impl LyricsProvider for UnavailableLyricsProvider {
    async fn lookup(&self, query: &SongQuery) -> LyricsLookup {
        let duration = local_duration(query, None);
        LyricsLookup {
            query: query.clone(),
            metadata: None,
            duration,
            lyrics: None,
            lyrics_status: LyricsStatus::Unavailable,
            attempts: vec![ProviderAttempt {
                stage: "provider".to_string(),
                provider: "unavailable".to_string(),
                status: LyricsStatus::Unavailable.as_str().to_string(),
                detail: Some(self.reason.clone()),
                elapsed_ms: 0,
            }],
            cached: false,
            generated_at: now_ms(),
        }
    }
}

struct RateLimiter {
    next: Mutex<Instant>,
    min_interval: Duration,
}

impl RateLimiter {
    fn new(min_interval: Duration) -> Self {
        Self {
            next: Mutex::new(Instant::now()),
            min_interval,
        }
    }

    async fn wait(&self) {
        if self.min_interval.is_zero() {
            return;
        }
        let mut next = self.next.lock().await;
        let now = Instant::now();
        if *next > now {
            tokio::time::sleep(*next - now).await;
        }
        *next = Instant::now() + self.min_interval;
    }
}

#[derive(Clone)]
struct CachedCore {
    metadata: Option<SongMetadata>,
    lyrics: Option<LyricsDocument>,
    lyrics_status: LyricsStatus,
    attempts: Vec<ProviderAttempt>,
}

struct AmllHit {
    metadata: SongMetadata,
    raw_lyric_file: Option<String>,
}

struct FetchOptions<'a> {
    url: &'a str,
    limiter: &'a RateLimiter,
    accept_json: bool,
    referer: Option<&'a str>,
    deadline: Instant,
    stage: &'a str,
    provider: &'a str,
}

struct FetchFailure {
    error: ProviderError,
    retry_after: Option<Duration>,
}

pub struct ResolvedLyricsProvider {
    config: ProviderConfig,
    client: reqwest::Client,
    cache: TimedCache<CachedCore>,
    netease_limiter: RateLimiter,
    amll_limiter: RateLimiter,
    inflight: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl ResolvedLyricsProvider {
    pub fn new(config: ProviderConfig) -> Result<Self, ProviderError> {
        let client = reqwest::Client::builder()
            .user_agent(config.user_agent.as_str())
            .redirect(reqwest::redirect::Policy::limited(3))
            .build()
            .map_err(|error| ProviderError::Unavailable(error.to_string()))?;
        let cache = TimedCache::new(
            config.cache_capacity,
            config.cache_ttl,
            config.miss_cache_ttl,
            config.failure_cache_ttl,
        );
        let netease_limiter = RateLimiter::new(config.netease_min_interval);
        let amll_limiter = RateLimiter::new(config.amll_min_interval);
        Ok(Self {
            config,
            client,
            cache,
            netease_limiter,
            amll_limiter,
            inflight: Mutex::new(HashMap::new()),
        })
    }

    pub fn from_default_config() -> Result<Self, ProviderError> {
        Self::new(ProviderConfig::default())
    }

    fn build_lookup(&self, query: &SongQuery, core: CachedCore, cached: bool) -> LyricsLookup {
        let duration = local_duration(query, core.metadata.as_ref());
        LyricsLookup {
            query: query.clone(),
            metadata: core.metadata,
            duration,
            lyrics: core.lyrics,
            lyrics_status: core.lyrics_status,
            attempts: core.attempts,
            cached,
            generated_at: now_ms(),
        }
    }

    async fn lookup_uncached(&self, query: &SongQuery, deadline: Instant) -> CachedCore {
        let mut attempts = Vec::new();
        let mut metadata: Option<SongMetadata> = None;
        let mut track_id = query
            .ncm_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let mut raw_lyric_file: Option<String> = None;

        if let Some(id) = track_id.clone() {
            match self
                .fetch_netease_detail(&id, deadline, &mut attempts)
                .await
            {
                Ok(found) => {
                    attempts.push(attempt(
                        "metadata",
                        "netease-detail",
                        "ok",
                        Some(format!("{} · {}", found.title, found.track_id)),
                        0,
                    ));
                    metadata = Some(found);
                }
                Err(error) => {
                    attempts.push(attempt(
                        "metadata",
                        "netease-detail",
                        error.status().as_str(),
                        Some(error.detail()),
                        0,
                    ));
                }
            }
        } else {
            let search = self.search_netease(query, deadline, &mut attempts).await;
            match search {
                Ok(Some(found)) => {
                    track_id = Some(found.track_id.clone());
                    attempts.push(attempt(
                        "metadata",
                        "netease-search",
                        "ok",
                        Some(format!("{} · {}", found.title, found.track_id)),
                        0,
                    ));
                    metadata = Some(found);
                }
                Ok(None) => {
                    attempts.push(attempt(
                        "metadata",
                        "netease-search",
                        "not_found",
                        Some("未找到可信的网易云歌曲匹配".to_string()),
                        0,
                    ));
                }
                Err(error) => {
                    attempts.push(attempt(
                        "metadata",
                        "netease-search",
                        error.status().as_str(),
                        Some(error.detail()),
                        0,
                    ));
                }
            }
        }

        if metadata.is_none() && track_id.is_none() && self.config.amll_search.is_some() {
            match self.search_amll(query, deadline, &mut attempts).await {
                Ok(Some(hit)) => {
                    attempts.push(attempt(
                        "metadata",
                        "amll-hub-search",
                        "ok",
                        Some(format!(
                            "{} · {}",
                            hit.metadata.title, hit.metadata.track_id
                        )),
                        0,
                    ));
                    track_id = Some(hit.metadata.track_id.clone());
                    raw_lyric_file = hit.raw_lyric_file;
                    metadata = Some(hit.metadata);
                }
                Ok(None) => attempts.push(attempt(
                    "metadata",
                    "amll-hub-search",
                    "not_found",
                    Some("AMLL 词库未找到可信匹配".to_string()),
                    0,
                )),
                Err(error) => attempts.push(attempt(
                    "metadata",
                    "amll-hub-search",
                    error.status().as_str(),
                    Some(error.detail()),
                    0,
                )),
            }
        }

        let mut lyrics = None;
        if let Some(file) = raw_lyric_file.as_deref() {
            if let Some(document) = self
                .fetch_amll_raw(file, track_id.as_deref(), deadline, &mut attempts)
                .await
            {
                fill_metadata_from_document(&mut metadata, &document, track_id.as_deref());
                lyrics = Some(document);
            }
        }

        if lyrics.is_none() {
            if let Some(id) = track_id.as_deref() {
                if let Some(document) = self.fetch_amll_ttml(id, deadline, &mut attempts).await {
                    fill_metadata_from_document(&mut metadata, &document, Some(id));
                    lyrics = Some(document);
                }
            }
        }

        if lyrics.is_none() {
            if let Some(id) = track_id.as_deref() {
                match self.fetch_netease_lyric(id, deadline, &mut attempts).await {
                    Ok(document) if !document.lines.is_empty() => {
                        attempts.push(attempt(
                            "lyrics",
                            "netease-lrc",
                            "ok",
                            Some(format!("{} 行歌词", document.lines.len())),
                            0,
                        ));
                        lyrics = Some(document);
                    }
                    Ok(_) => {
                        attempts.push(attempt(
                            "lyrics",
                            "netease-lrc",
                            "not_found",
                            Some("纯音乐或暂无歌词".to_string()),
                            0,
                        ));
                    }
                    Err(error) => {
                        attempts.push(attempt(
                            "lyrics",
                            "netease-lrc",
                            error.status().as_str(),
                            Some(error.detail()),
                            0,
                        ));
                    }
                }
            }
        }

        let lyrics_status = if lyrics.is_some() {
            LyricsStatus::Found
        } else {
            summarize_lyrics_status(&attempts)
        };
        CachedCore {
            metadata,
            lyrics,
            lyrics_status,
            attempts,
        }
    }

    async fn search_netease(
        &self,
        query: &SongQuery,
        deadline: Instant,
        attempts: &mut Vec<ProviderAttempt>,
    ) -> Result<Option<SongMetadata>, ProviderError> {
        let title = query.title.trim();
        if title.is_empty() {
            return Ok(None);
        }
        let artist = query
            .artist
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let mut search_terms = Vec::with_capacity(2);
        if let Some(artist) = artist {
            search_terms.push(format!("{title} {artist}"));
        }
        search_terms.push(title.to_string());
        let mut best: Option<(i32, SongMetadata)> = None;
        let mut last_error: Option<ProviderError> = None;
        for term in search_terms {
            let url = format!(
                "{}?s={}&type=1&limit=100&offset=0",
                self.config.netease.search,
                url_encode(&term)
            );
            match self
                .get_bytes(
                    FetchOptions {
                        url: &url,
                        limiter: &self.netease_limiter,
                        accept_json: true,
                        referer: Some("https://music.163.com/"),
                        deadline,
                        stage: "metadata",
                        provider: "netease-search",
                    },
                    attempts,
                )
                .await
            {
                Ok(bytes) => {
                    let value: Value = serde_json::from_slice(&bytes)
                        .map_err(|error| ProviderError::Invalid(error.to_string()))?;
                    if let Some(candidate) = pick_netease_candidate(query, &value) {
                        let score = match_score(
                            query,
                            &candidate.title,
                            &candidate.artists,
                            candidate.duration_ms,
                        )
                        .unwrap_or(0);
                        if best
                            .as_ref()
                            .is_none_or(|(best_score, _)| score > *best_score)
                        {
                            best = Some((score, candidate));
                        }
                        if score >= 140 {
                            break;
                        }
                    }
                }
                Err(error) => last_error = Some(error),
            }
        }
        if let Some((_, metadata)) = best {
            return Ok(Some(metadata));
        }
        if let Some(error) = last_error {
            return Err(error);
        }
        Ok(None)
    }

    async fn fetch_netease_detail(
        &self,
        id: &str,
        deadline: Instant,
        attempts: &mut Vec<ProviderAttempt>,
    ) -> Result<SongMetadata, ProviderError> {
        let url = format!(
            "{}?id={}&ids=%5B{}%5D",
            self.config.netease.detail,
            url_encode(id),
            url_encode(id)
        );
        let bytes = self
            .get_bytes(
                FetchOptions {
                    url: &url,
                    limiter: &self.netease_limiter,
                    accept_json: true,
                    referer: Some("https://music.163.com/"),
                    deadline,
                    stage: "metadata",
                    provider: "netease-detail",
                },
                attempts,
            )
            .await?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| ProviderError::Invalid(error.to_string()))?;
        let song = value
            .get("songs")
            .and_then(Value::as_array)
            .and_then(|songs| songs.first())
            .ok_or(ProviderError::NotFound)?;
        parse_netease_song(song, Some(id)).ok_or(ProviderError::NotFound)
    }

    async fn fetch_netease_lyric(
        &self,
        id: &str,
        deadline: Instant,
        attempts: &mut Vec<ProviderAttempt>,
    ) -> Result<LyricsDocument, ProviderError> {
        let url = format!(
            "{}?id={}&lv=1&kv=1&tv=-1",
            self.config.netease.lyric,
            url_encode(id)
        );
        let bytes = self
            .get_bytes(
                FetchOptions {
                    url: &url,
                    limiter: &self.netease_limiter,
                    accept_json: true,
                    referer: Some("https://music.163.com/"),
                    deadline,
                    stage: "lyrics",
                    provider: "netease-lrc",
                },
                attempts,
            )
            .await?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| ProviderError::Invalid(error.to_string()))?;
        let lrc = value
            .pointer("/lrc/lyric")
            .and_then(Value::as_str)
            .unwrap_or("");
        let translation = value
            .pointer("/tlyric/lyric")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty());
        if lrc.trim().is_empty() {
            return Err(ProviderError::NotFound);
        }
        let mut document = parse_lrc(lrc, translation, None);
        document.source_url = url;
        document.track_id = id.to_string();
        if document.lines.is_empty() {
            return Err(ProviderError::NotFound);
        }
        Ok(document)
    }

    async fn search_amll(
        &self,
        query: &SongQuery,
        deadline: Instant,
        attempts: &mut Vec<ProviderAttempt>,
    ) -> Result<Option<AmllHit>, ProviderError> {
        let Some(base) = self.config.amll_search.as_deref() else {
            return Ok(None);
        };
        let title = query.title.trim();
        if title.is_empty() {
            return Ok(None);
        }
        let term = match query.artist.as_deref().map(str::trim) {
            Some(artist) if !artist.is_empty() => format!("{title} {artist}"),
            _ => title.to_string(),
        };
        let url = format!("{}?q={}&field=all&limit=20", base, url_encode(&term));
        let bytes = self
            .get_bytes(
                FetchOptions {
                    url: &url,
                    limiter: &self.amll_limiter,
                    accept_json: true,
                    referer: None,
                    deadline,
                    stage: "metadata",
                    provider: "amll-hub-search",
                },
                attempts,
            )
            .await?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| ProviderError::Invalid(error.to_string()))?;
        Ok(pick_amll_hit(query, &value))
    }

    async fn fetch_amll_raw(
        &self,
        file: &str,
        track_id: Option<&str>,
        deadline: Instant,
        attempts: &mut Vec<ProviderAttempt>,
    ) -> Option<LyricsDocument> {
        let template = self.config.amll_raw_template.trim();
        if template.is_empty() || file.trim().is_empty() {
            return None;
        }
        let url = template.replace("{file}", &url_encode(file));
        let started = Instant::now();
        match self
            .get_bytes(
                FetchOptions {
                    url: &url,
                    limiter: &self.amll_limiter,
                    accept_json: false,
                    referer: None,
                    deadline,
                    stage: "lyrics",
                    provider: "amll-ttml-db/raw",
                },
                attempts,
            )
            .await
        {
            Ok(bytes) => {
                let xml = String::from_utf8_lossy(&bytes);
                match parse_ttml(&xml) {
                    Ok(mut document) => {
                        document.source_url = url;
                        document.track_id =
                            track_id.map(str::to_string).unwrap_or(document.track_id);
                        attempts.push(attempt(
                            "lyrics",
                            "amll-ttml-db/raw",
                            "ok",
                            Some(format!("{} 行 TTML", document.lines.len())),
                            elapsed_ms(started),
                        ));
                        return Some(document);
                    }
                    Err(error) => attempts.push(attempt(
                        "lyrics",
                        "amll-ttml-db/raw",
                        "invalid",
                        Some(error.message),
                        elapsed_ms(started),
                    )),
                }
            }
            Err(error) => attempts.push(attempt(
                "lyrics",
                "amll-ttml-db/raw",
                error.status().as_str(),
                Some(error.detail()),
                elapsed_ms(started),
            )),
        }
        None
    }

    async fn fetch_amll_ttml(
        &self,
        id: &str,
        deadline: Instant,
        attempts: &mut Vec<ProviderAttempt>,
    ) -> Option<LyricsDocument> {
        for source in &self.config.amll_sources {
            if Instant::now() >= deadline {
                attempts.push(attempt(
                    "lyrics",
                    &format!("amll-ttml-db/{}", source.name),
                    "timeout",
                    Some("歌词查询总预算已用完".to_string()),
                    0,
                ));
                break;
            }
            let url = source.url(&url_encode(id));
            let provider = format!("amll-ttml-db/{}", source.name);
            let started = Instant::now();
            match self
                .get_bytes(
                    FetchOptions {
                        url: &url,
                        limiter: &self.amll_limiter,
                        accept_json: false,
                        referer: None,
                        deadline,
                        stage: "lyrics",
                        provider: &provider,
                    },
                    attempts,
                )
                .await
            {
                Ok(bytes) => {
                    let xml = String::from_utf8_lossy(&bytes);
                    match parse_ttml(&xml) {
                        Ok(mut document) => {
                            document.source_url = url;
                            document.track_id = id.to_string();
                            attempts.push(attempt(
                                "lyrics",
                                &provider,
                                "ok",
                                Some(format!("{} 行 TTML", document.lines.len())),
                                elapsed_ms(started),
                            ));
                            return Some(document);
                        }
                        Err(error) => attempts.push(attempt(
                            "lyrics",
                            &provider,
                            "invalid",
                            Some(error.message),
                            elapsed_ms(started),
                        )),
                    }
                }
                Err(error) => attempts.push(attempt(
                    "lyrics",
                    &provider,
                    error.status().as_str(),
                    Some(error.detail()),
                    elapsed_ms(started),
                )),
            }
        }
        None
    }

    async fn get_bytes(
        &self,
        options: FetchOptions<'_>,
        attempts: &mut Vec<ProviderAttempt>,
    ) -> Result<Vec<u8>, ProviderError> {
        let FetchOptions {
            url,
            limiter,
            accept_json,
            referer,
            deadline,
            stage,
            provider,
        } = options;
        let max_attempts = self.config.retry_max_attempts.max(1);
        let mut attempt_number = 1usize;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout);
            }
            if tokio::time::timeout(remaining, limiter.wait())
                .await
                .is_err()
            {
                return Err(ProviderError::Timeout);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout);
            }
            let timeout = self.config.request_timeout.min(remaining);
            let started = Instant::now();
            match self
                .get_bytes_once(url, accept_json, referer, timeout)
                .await
            {
                Ok(bytes) => return Ok(bytes),
                Err(failure) => {
                    let error = failure.error;
                    let delay = if let Some(retry_after) = failure.retry_after {
                        retry_after.min(
                            self.config
                                .retry_max_delay
                                .max(self.config.retry_base_delay),
                        )
                    } else {
                        retry_delay_with_jitter(
                            self.config.retry_base_delay,
                            self.config.retry_max_delay,
                            attempt_number,
                            self.config.retry_jitter,
                            retry_seed(url, attempt_number),
                        )
                    };
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if error.is_retryable() && attempt_number < max_attempts && remaining > delay {
                        attempts.push(attempt(
                            stage,
                            provider,
                            error.status().as_str(),
                            Some(format!(
                                "第 {}/{} 次尝试失败，{}ms 后重试: {}",
                                attempt_number,
                                max_attempts,
                                delay.as_millis(),
                                error.detail()
                            )),
                            elapsed_ms(started),
                        ));
                        tokio::time::sleep(delay).await;
                        attempt_number += 1;
                        continue;
                    }
                    return Err(error);
                }
            }
        }
    }

    async fn get_bytes_once(
        &self,
        url: &str,
        accept_json: bool,
        referer: Option<&str>,
        timeout: Duration,
    ) -> Result<Vec<u8>, FetchFailure> {
        let mut request = self.client.get(url).timeout(timeout).header(
            ACCEPT,
            if accept_json {
                "application/json"
            } else {
                "*/*"
            },
        );
        if let Some(referer) = referer {
            request = request.header(REFERER, referer);
        }
        let response = request.send().await.map_err(|error| FetchFailure {
            error: map_reqwest_error(error),
            retry_after: None,
        })?;
        let status = response.status();
        let retry_after = parse_retry_after(response.headers());
        if status == StatusCode::NOT_FOUND {
            return Err(FetchFailure {
                error: ProviderError::NotFound,
                retry_after: None,
            });
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(FetchFailure {
                error: ProviderError::RateLimited,
                retry_after,
            });
        }
        if status == StatusCode::REQUEST_TIMEOUT {
            return Err(FetchFailure {
                error: ProviderError::Timeout,
                retry_after,
            });
        }
        if !status.is_success() {
            return Err(FetchFailure {
                error: ProviderError::Http(status.as_u16()),
                retry_after,
            });
        }
        if response
            .content_length()
            .is_some_and(|length| length > self.config.max_response_bytes as u64)
        {
            return Err(FetchFailure {
                error: ProviderError::Invalid("响应体超过大小限制".to_string()),
                retry_after: None,
            });
        }
        let bytes = response.bytes().await.map_err(|error| FetchFailure {
            error: map_reqwest_error(error),
            retry_after: None,
        })?;
        if bytes.len() > self.config.max_response_bytes {
            return Err(FetchFailure {
                error: ProviderError::Invalid("响应体超过大小限制".to_string()),
                retry_after: None,
            });
        }
        Ok(bytes.to_vec())
    }
}

#[async_trait]
impl LyricsProvider for ResolvedLyricsProvider {
    async fn lookup(&self, query: &SongQuery) -> LyricsLookup {
        if query.title.trim().is_empty() {
            return self.build_lookup(
                query,
                CachedCore {
                    metadata: None,
                    lyrics: None,
                    lyrics_status: LyricsStatus::NotFound,
                    attempts: vec![attempt(
                        "query",
                        "normalizer",
                        "not_found",
                        Some("歌名为空，无法查询歌词".to_string()),
                        0,
                    )],
                },
                false,
            );
        }
        let key = query.cache_key();
        if let Some(core) = self.cache.get(&key).await {
            return self.build_lookup(query, core, true);
        }
        let deadline = Instant::now() + self.config.lookup_budget;
        let slot = {
            let mut inflight = self.inflight.lock().await;
            Arc::clone(
                inflight
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(Mutex::new(()))),
            )
        };
        let guard = match tokio::time::timeout_at(deadline, slot.lock()).await {
            Ok(guard) => guard,
            Err(_) => {
                return self.build_lookup(
                    query,
                    CachedCore {
                        metadata: None,
                        lyrics: None,
                        lyrics_status: LyricsStatus::Timeout,
                        attempts: vec![attempt(
                            "lookup",
                            "singleflight",
                            "timeout",
                            Some("等待同一歌曲的查询超过总时限".to_string()),
                            0,
                        )],
                    },
                    false,
                )
            }
        };
        let result =
            if let Some(core) = self.cache.get(&key).await {
                self.build_lookup(query, core, true)
            } else {
                let core =
                    match tokio::time::timeout_at(deadline, self.lookup_uncached(query, deadline))
                        .await
                    {
                        Ok(core) => core,
                        Err(_) => CachedCore {
                            metadata: None,
                            lyrics: None,
                            lyrics_status: LyricsStatus::Timeout,
                            attempts: vec![attempt(
                                "lookup",
                                "budget",
                                "timeout",
                                Some("歌词查询超过总时限".to_string()),
                                0,
                            )],
                        },
                    };
                let kind = cache_kind(core.lyrics_status);
                self.cache.insert(key.clone(), core.clone(), kind).await;
                self.build_lookup(query, core, false)
            };
        drop(guard);
        let mut inflight = self.inflight.lock().await;
        if inflight
            .get(&key)
            .is_some_and(|existing| Arc::ptr_eq(existing, &slot))
        {
            inflight.remove(&key);
        }
        result
    }
}

fn local_duration(query: &SongQuery, metadata: Option<&SongMetadata>) -> DurationResolution {
    if let Some(duration_ms) = query.duration_ms.filter(|duration| *duration > 0) {
        return DurationResolution::known(
            duration_ms,
            query
                .duration_source
                .clone()
                .unwrap_or_else(|| "library".to_string()),
        );
    }
    if let Some(duration_ms) = metadata
        .and_then(|metadata| metadata.duration_ms)
        .filter(|duration| *duration > 0)
    {
        let source = metadata
            .map(|metadata| metadata.provider.clone())
            .filter(|provider| !provider.is_empty())
            .unwrap_or_else(|| "metadata".to_string());
        return DurationResolution::known(duration_ms, source);
    }
    DurationResolution::unknown()
}

fn fill_metadata_from_document(
    metadata: &mut Option<SongMetadata>,
    document: &LyricsDocument,
    track_id: Option<&str>,
) {
    let first = |key: &str| {
        document
            .metadata
            .get(key)
            .and_then(|values| values.first())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let entry = metadata.get_or_insert_with(|| SongMetadata {
        provider: "amll-ttml-db".to_string(),
        track_id: track_id.unwrap_or("").to_string(),
        title: String::new(),
        artists: Vec::new(),
        album: None,
        duration_ms: None,
    });
    if entry.provider.is_empty() {
        entry.provider = "amll-ttml-db".to_string();
    }
    if entry.track_id.is_empty() {
        entry.track_id = track_id
            .map(str::to_string)
            .or_else(|| first("ncmMusicId"))
            .unwrap_or_default();
    }
    if entry.title.is_empty() {
        if let Some(title) = first("musicName") {
            entry.title = title;
        }
    }
    if entry.artists.is_empty() {
        if let Some(artists) = first("artists") {
            entry.artists = vec![artists];
        }
    }
    if entry.album.is_none() {
        entry.album = first("album");
    }
}

fn pick_netease_candidate(query: &SongQuery, value: &Value) -> Option<SongMetadata> {
    let songs = value.pointer("/result/songs")?.as_array()?;
    let mut best: Option<(i32, SongMetadata)> = None;
    for song in songs {
        let Some(metadata) = parse_netease_song(song, None) else {
            continue;
        };
        let Some(score) = match_score(
            query,
            &metadata.title,
            &metadata.artists,
            metadata.duration_ms,
        ) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score > *best_score)
        {
            best = Some((score, metadata));
        }
    }
    best.map(|(_, metadata)| metadata)
}

fn parse_netease_song(song: &Value, fallback_id: Option<&str>) -> Option<SongMetadata> {
    let id = value_as_string(song.get("id")?).or_else(|| fallback_id.map(str::to_string))?;
    let title = song.get("name")?.as_str()?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let artists = song
        .get("artists")
        .and_then(Value::as_array)
        .map(|artists| {
            artists
                .iter()
                .filter_map(|artist| artist.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let album = song
        .pointer("/album/name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let duration_ms = song
        .get("duration")
        .and_then(value_as_u64)
        .filter(|duration| *duration > 0);
    Some(SongMetadata {
        provider: "netease".to_string(),
        track_id: id,
        title,
        artists,
        album,
        duration_ms,
    })
}

fn pick_amll_hit(query: &SongQuery, value: &Value) -> Option<AmllHit> {
    let hits = value.pointer("/data/hits")?.as_array()?;
    let mut best: Option<(i32, AmllHit)> = None;
    for hit in hits {
        let titles = string_array(hit.get("musicNames"));
        let artists = string_array(hit.get("artists"));
        let albums = string_array(hit.get("albums"));
        if titles.is_empty() {
            continue;
        }
        let mut matched_score = None;
        for title in &titles {
            if let Some(score) = match_score(query, title, &artists, None) {
                if matched_score.is_none_or(|best_score| score > best_score) {
                    matched_score = Some(score);
                }
            }
        }
        let Some(score) = matched_score else {
            continue;
        };
        let ncm_id = hit
            .pointer("/platformIds/ncm")
            .and_then(Value::as_array)
            .and_then(|ids| ids.first())
            .and_then(value_as_string);
        let hit_id = hit.get("id").and_then(value_as_string);
        let track_id = ncm_id.or(hit_id).unwrap_or_default();
        if track_id.is_empty() {
            continue;
        }
        let raw_lyric_file = hit
            .get("rawLyricFile")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|file| !file.is_empty())
            .map(str::to_string);
        let metadata = SongMetadata {
            provider: "amll-ttml-db".to_string(),
            track_id,
            title: titles[0].clone(),
            artists,
            album: albums.first().cloned(),
            duration_ms: None,
        };
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score > *best_score)
        {
            best = Some((
                score,
                AmllHit {
                    metadata,
                    raw_lyric_file,
                },
            ));
        }
    }
    best.map(|(_, hit)| hit)
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn value_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn value_as_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn summarize_lyrics_status(attempts: &[ProviderAttempt]) -> LyricsStatus {
    let statuses: Vec<&str> = attempts
        .iter()
        .map(|attempt| attempt.status.as_str())
        .filter(|status| *status != "ok")
        .collect();
    if statuses.is_empty() {
        return LyricsStatus::NotFound;
    }
    // A recoverable failure from any source must keep the aggregate in the
    // short-lived failure cache; a corrupt payload from another source must
    // not turn the whole lookup into a 30-minute negative cache entry.
    if statuses.contains(&"timeout") {
        return LyricsStatus::Timeout;
    }
    if statuses.contains(&"rate_limited") {
        return LyricsStatus::RateLimited;
    }
    if statuses.contains(&"unauthorized") {
        return LyricsStatus::Unauthorized;
    }
    if statuses.contains(&"unavailable") {
        return LyricsStatus::Unavailable;
    }
    if statuses.contains(&"invalid") {
        return LyricsStatus::Invalid;
    }
    if statuses.iter().all(|status| *status == "not_found") {
        return LyricsStatus::NotFound;
    }
    LyricsStatus::NotFound
}

fn cache_kind(status: LyricsStatus) -> CacheKind {
    match status {
        LyricsStatus::Found => CacheKind::Hit,
        LyricsStatus::NotFound | LyricsStatus::Invalid => CacheKind::Negative,
        LyricsStatus::Timeout
        | LyricsStatus::RateLimited
        | LyricsStatus::Unauthorized
        | LyricsStatus::Unavailable => CacheKind::Failure,
    }
}

fn attempt(
    stage: &str,
    provider: &str,
    status: &str,
    detail: Option<String>,
    elapsed_ms: u64,
) -> ProviderAttempt {
    ProviderAttempt {
        stage: stage.to_string(),
        provider: provider.to_string(),
        status: status.to_string(),
        detail,
        elapsed_ms,
    }
}

fn retry_delay(base: Duration, max: Duration, failed_attempt: usize) -> Duration {
    if base.is_zero() {
        return Duration::ZERO;
    }
    let exponent = failed_attempt.saturating_sub(1).min(30) as u32;
    let multiplier = 1u64 << exponent;
    let base_ms = base.as_millis().min(u64::MAX as u128) as u64;
    let max_ms = max.as_millis().min(u64::MAX as u128) as u64;
    let cap_ms = max_ms.max(base_ms);
    Duration::from_millis(base_ms.saturating_mul(multiplier).min(cap_ms))
}

fn retry_delay_with_jitter(
    base: Duration,
    max: Duration,
    failed_attempt: usize,
    jitter: Duration,
    seed: u64,
) -> Duration {
    let delay = retry_delay(base, max, failed_attempt);
    if jitter.is_zero() {
        return delay;
    }
    let base_ms = base.as_millis().min(u64::MAX as u128) as u64;
    let cap_ms = (max.as_millis().min(u64::MAX as u128) as u64).max(base_ms);
    let delay_ms = delay.as_millis().min(u64::MAX as u128) as u64;
    let jitter_ms = jitter.as_millis().min(u64::MAX as u128) as u64;
    let extra_ms = seed % jitter_ms.saturating_add(1);
    Duration::from_millis(delay_ms.saturating_add(extra_ms).min(cap_ms))
}

fn retry_seed(url: &str, failed_attempt: usize) -> u64 {
    let url_hash = url.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let time_bits = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::from(duration.subsec_nanos()))
        .unwrap_or(0);
    url_hash ^ (failed_attempt as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ time_bits
}

fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    let seconds = value.parse::<u64>().ok()?;
    Some(Duration::from_secs(seconds))
}

fn map_reqwest_error(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout
    } else if error.is_redirect() {
        ProviderError::Invalid("重定向次数过多".to_string())
    } else {
        ProviderError::Unavailable(error.to_string())
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn url_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        let character = byte as char;
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '~') {
            encoded.push(character);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_grows_exponentially_and_caps() {
        let base = Duration::from_millis(100);
        let max = Duration::from_millis(250);
        assert_eq!(retry_delay(base, max, 1), Duration::from_millis(100));
        assert_eq!(retry_delay(base, max, 2), Duration::from_millis(200));
        assert_eq!(retry_delay(base, max, 3), Duration::from_millis(250));
        assert_eq!(retry_delay(base, max, 10), Duration::from_millis(250));
        assert_eq!(retry_delay(Duration::ZERO, max, 1), Duration::ZERO);
    }

    #[test]
    fn retry_jitter_stays_bounded_and_retry_after_is_capped_by_caller() {
        let base = Duration::from_millis(100);
        let max = Duration::from_millis(250);
        let jitter = Duration::from_millis(50);
        assert_eq!(
            retry_delay_with_jitter(base, max, 1, Duration::ZERO, 99),
            Duration::from_millis(100)
        );
        let jittered = retry_delay_with_jitter(base, max, 2, jitter, 100);
        assert!(jittered >= Duration::from_millis(200));
        assert!(jittered <= max);
        let capped = retry_delay_with_jitter(base, max, 10, jitter, 100);
        assert_eq!(capped, max);

        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, reqwest::header::HeaderValue::from_static("3"));
        assert_eq!(parse_retry_after(&headers), Some(Duration::from_secs(3)));
        headers.insert(
            RETRY_AFTER,
            reqwest::header::HeaderValue::from_static("not-a-number"),
        );
        assert_eq!(parse_retry_after(&headers), None);
    }

    #[test]
    fn retryable_errors_are_limited_to_transient_failures() {
        assert!(ProviderError::Timeout.is_retryable());
        assert!(ProviderError::RateLimited.is_retryable());
        assert!(ProviderError::Unavailable("network".to_string()).is_retryable());
        assert!(ProviderError::Http(503).is_retryable());
        assert!(ProviderError::Http(429).is_retryable());
        assert!(ProviderError::Http(425).is_retryable());
        assert!(!ProviderError::NotFound.is_retryable());
        assert!(!ProviderError::Invalid("bad payload".to_string()).is_retryable());
        assert!(!ProviderError::Http(400).is_retryable());
        assert!(!ProviderError::Http(422).is_retryable());
    }

    #[test]
    fn mixed_status_summary_keeps_recoverable_failures_in_short_cache() {
        let attempts = |statuses: &[&str]| {
            statuses
                .iter()
                .map(|status| ProviderAttempt {
                    stage: "lyrics".to_string(),
                    provider: "mock".to_string(),
                    status: (*status).to_string(),
                    detail: None,
                    elapsed_ms: 0,
                })
                .collect::<Vec<_>>()
        };
        for (failure, expected) in [
            ("timeout", LyricsStatus::Timeout),
            ("rate_limited", LyricsStatus::RateLimited),
            ("unauthorized", LyricsStatus::Unauthorized),
            ("unavailable", LyricsStatus::Unavailable),
        ] {
            let mixed = summarize_lyrics_status(&attempts(&["invalid", failure]));
            assert_eq!(mixed, expected, "invalid + {failure} must preserve failure");
            assert_eq!(cache_kind(mixed), CacheKind::Failure);
            let reversed = summarize_lyrics_status(&attempts(&[failure, "invalid"]));
            assert_eq!(
                reversed, expected,
                "{failure} + invalid must preserve failure"
            );
            assert_eq!(cache_kind(reversed), CacheKind::Failure);
        }
        let invalid_only = summarize_lyrics_status(&attempts(&["invalid", "not_found"]));
        assert_eq!(invalid_only, LyricsStatus::Invalid);
        assert_eq!(cache_kind(invalid_only), CacheKind::Negative);
        let not_found_only = summarize_lyrics_status(&attempts(&["not_found"]));
        assert_eq!(not_found_only, LyricsStatus::NotFound);
        assert_eq!(cache_kind(not_found_only), CacheKind::Negative);
    }
}
