use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

use serde_json::{json, Value};
use tokio::runtime::Handle;
use tokio::sync::Mutex as AsyncMutex;
use zhouzhou_application::{ActionResponse, CoreRuntime, LibraryResponse, SessionExport};
use zhouzhou_domain::{song_title, SongLibrary, Status};

use crate::config::{ConsoleConfig, ExternalUrlOpener, SystemUrlOpener};
use crate::error::ConsoleError;
use crate::hotkeys::{
    action_for_key, is_supported_key, normalize_key, HotkeyBinding, HotkeyRegistration,
    HotkeyRegistry,
};
use crate::lyrics::{
    parse_lyrics_config, parse_lyrics_import_receipt, parse_lyrics_snapshot, parse_lyrics_sources,
    snapshot_matches_current, snapshot_matches_resolve_target, LyricsCatalogData,
    LyricsImportInput, LyricsImportReceipt, LyricsPanelData, LyricsPreviewMode,
    LyricsResolveRequest, LyricsSnapshot,
};
use crate::model::{
    build_library_items, build_snapshot_from_view, snapshot_sessions, snapshot_statistics,
    ConsoleSnapshot, LibraryItemData, SnapshotView,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionReceipt {
    pub action: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibrarySongInput {
    pub id: String,
    pub title: String,
    pub tags: String,
    pub artist: String,
    pub lyricist: String,
    pub composer: String,
    pub cue: String,
    pub duration: String,
    pub aliases: String,
    pub allow_blindbox: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsInput {
    Switches {
        accept_requests: bool,
        review_enabled: bool,
    },
    Live {
        room_id: String,
        auto_start_on_live: bool,
    },
    Rules {
        auto_approve_enabled: bool,
        auto_approve_level: String,
        auto_approve_fan_club_only: bool,
        queue_max: String,
        per_user_queue_max: String,
        duplicate_policy: String,
        undo_levels: String,
    },
    Keys([String; 8]),
}

impl SettingsInput {
    fn patch(&self) -> Result<(Value, &'static str), ConsoleError> {
        match self {
            Self::Switches {
                accept_requests,
                review_enabled,
            } => Ok((
                json!({
                    "acceptRequests": accept_requests,
                    "reviewEnabled": review_enabled,
                }),
                "点歌与审核开关已更新",
            )),
            Self::Live {
                room_id,
                auto_start_on_live,
            } => Ok((
                json!({
                    "anchor": {"roomId":room_id.trim()}, "autoStartOnLive": auto_start_on_live
                }),
                "直播设置已保存",
            )),
            Self::Rules {
                auto_approve_enabled,
                auto_approve_level,
                auto_approve_fan_club_only,
                queue_max,
                per_user_queue_max,
                duplicate_policy,
                undo_levels,
            } => {
                let policy = match duplicate_policy.as_str() {
                    "allow" | "reject" => duplicate_policy,
                    "notify" | "warn" => "notify",
                    _ => return Err(ConsoleError::invalid_argument("请选择重复点歌的处理方式")),
                };
                Ok((
                    json!({
                        "autoApproveEnabled":auto_approve_enabled,
                        "autoApproveLevel":parse_range("自动通过等级",auto_approve_level,0.,999.,false)?,
                        "autoApproveFanClubOnly":auto_approve_fan_club_only,
                        "queueMax":parse_integer("队列上限",queue_max,0,100_000)?,
                        "perUserQueueMax":parse_integer("每位观众的上限",per_user_queue_max,0,100_000)?,
                        "duplicatePolicy":policy,
                        "undoLevels":parse_integer("可连续撤销次数",undo_levels,1,50)?
                    }),
                    "点歌规则已保存",
                ))
            }
            Self::Keys(values) => {
                let names = [
                    "startNext",
                    "break",
                    "draw",
                    "undo",
                    "resingOrSkip",
                    "approve",
                    "reject",
                    "toggleHidden",
                ];
                let labels = [
                    "开始演唱 / 完成本首",
                    "休息",
                    "揭晓",
                    "撤销",
                    "跳过当前歌曲",
                    "通过",
                    "拒绝",
                    "显示 / 隐藏叠层",
                ];
                let mut hotkeys = serde_json::Map::new();
                let mut assigned = std::collections::HashMap::new();
                for ((name, label), raw) in names.into_iter().zip(labels).zip(values) {
                    let key = normalize_function_key(raw).ok_or_else(|| {
                        ConsoleError::invalid_argument(format!(
                            "请为「{label}」填写 F1 到 F24 之间的按键"
                        ))
                    })?;
                    if let Some(other) = assigned.insert(key.clone(), label) {
                        return Err(ConsoleError::invalid_argument(format!(
                            "{key} 同时分配给了「{other}」和「{label}」，请换一个按键"
                        )));
                    }
                    hotkeys.insert(name.into(), Value::String(key));
                }
                Ok((json!({"hotkeys":hotkeys}), "快捷键已保存"))
            }
        }
    }
}

type ArtworkPicker = fn() -> Result<Option<std::path::PathBuf>, String>;
type LyricsFilePicker = fn() -> Result<Option<std::path::PathBuf>, String>;

fn percent_encode(value: &str) -> String {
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

const LYRICS_CONNECT_TIMEOUT: Duration = Duration::from_millis(800);
const LYRICS_SHORT_TIMEOUT: Duration = Duration::from_secs(4);
const LYRICS_QUERY_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
struct CachedLibrary {
    revision: u64,
    library: Arc<SongLibrary>,
    items: Arc<[LibraryItemData]>,
}

#[derive(Clone)]
pub struct ConsoleBackend {
    frame_dir: Option<std::path::PathBuf>,
    export_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    reconnect_handler: Option<Arc<dyn Fn() -> Result<(), String> + Send + Sync>>,
    picker: Option<ArtworkPicker>,
    lyrics_picker: Option<LyricsFilePicker>,
    lyrics_api_base: Option<String>,
    lyrics_client: reqwest::Client,
    lyrics_catalog_cache: Arc<RwLock<Option<LyricsCatalogData>>>,
    lyrics_short_timeout: Duration,
    lyrics_query_timeout: Duration,
    runtime: Arc<AsyncMutex<CoreRuntime>>,
    runtime_handle: Handle,
    config: Arc<RwLock<ConsoleConfig>>,
    hotkeys: Arc<Mutex<HotkeyRegistry>>,
    url_opener: Arc<dyn ExternalUrlOpener>,
    host_warning: Option<tokio::sync::watch::Receiver<String>>,
    library_cache: Arc<RwLock<Option<CachedLibrary>>>,
}

impl ConsoleBackend {
    pub fn new(runtime: Arc<AsyncMutex<CoreRuntime>>, runtime_handle: Handle) -> Self {
        let lyrics_client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(LYRICS_CONNECT_TIMEOUT)
            .timeout(LYRICS_QUERY_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            runtime,
            runtime_handle,
            config: Arc::new(RwLock::new(ConsoleConfig::default())),
            hotkeys: Arc::new(Mutex::new(HotkeyRegistry::default())),
            url_opener: Arc::new(SystemUrlOpener),
            host_warning: None,
            frame_dir: None,
            export_dir: None,
            data_dir: None,
            reconnect_handler: None,
            picker: None,
            lyrics_picker: None,
            lyrics_api_base: None,
            lyrics_client,
            lyrics_catalog_cache: Arc::new(RwLock::new(None)),
            lyrics_short_timeout: LYRICS_SHORT_TIMEOUT,
            lyrics_query_timeout: LYRICS_QUERY_TIMEOUT,
            library_cache: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_config(self, config: ConsoleConfig) -> Result<Self, ConsoleError> {
        self.set_config(config)?;
        Ok(self)
    }

    pub fn with_hotkeys(self, hotkeys: HotkeyRegistry) -> Self {
        if let Ok(mut target) = self.hotkeys.lock() {
            *target = hotkeys;
        }
        self
    }

    pub fn with_url_opener(self, opener: Arc<dyn ExternalUrlOpener>) -> Self {
        Self {
            url_opener: opener,
            ..self
        }
    }

    pub fn runtime_arc(&self) -> Arc<AsyncMutex<CoreRuntime>> {
        Arc::clone(&self.runtime)
    }

    pub fn runtime_handle(&self) -> Handle {
        self.runtime_handle.clone()
    }

    pub fn config(&self) -> ConsoleConfig {
        self.config
            .read()
            .map(|config| config.clone())
            .unwrap_or_default()
    }

    pub fn set_config(&self, config: ConsoleConfig) -> Result<(), ConsoleError> {
        config.validate()?;
        let mut target = self
            .config
            .write()
            .map_err(|_| ConsoleError::runtime("配置锁已损坏"))?;
        *target = config;
        Ok(())
    }

    pub fn hotkeys(&self) -> HotkeyRegistry {
        self.hotkeys
            .lock()
            .map(|registry| registry.clone())
            .unwrap_or_default()
    }

    pub fn set_hotkey_registration(
        &self,
        key: &str,
        state: HotkeyRegistration,
        detail: impl Into<String>,
    ) -> Result<(), ConsoleError> {
        let mut registry = self
            .hotkeys
            .lock()
            .map_err(|_| ConsoleError::runtime("快捷键状态锁已损坏"))?;
        registry.report(key, state, detail)
    }

    pub fn with_artwork(mut self, dir: std::path::PathBuf, picker: ArtworkPicker) -> Self {
        self.frame_dir = Some(dir);
        self.picker = Some(picker);
        self
    }

    pub fn with_export_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.export_dir = Some(dir.into());
        self
    }

    pub fn with_data_dir(mut self, dir: PathBuf) -> Self {
        self.data_dir = Some(dir);
        self
    }

    pub fn with_lyrics(
        mut self,
        api_base_url: impl Into<String>,
        picker: LyricsFilePicker,
    ) -> Self {
        self.lyrics_api_base = Some(api_base_url.into().trim_end_matches('/').to_string());
        self.lyrics_picker = Some(picker);
        self
    }

    pub fn with_reconnect(
        mut self,
        handler: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    ) -> Self {
        self.reconnect_handler = Some(handler);
        self
    }

    pub(crate) fn frame_directory(&self) -> Option<std::path::PathBuf> {
        self.frame_dir.clone()
    }
    pub(crate) fn select_artwork(&self) -> Result<Option<std::path::PathBuf>, String> {
        (self.picker.ok_or("请通过完整控制台选择图片")?)()
    }

    pub fn pick_lyrics_file(&self) -> Result<Option<std::path::PathBuf>, String> {
        (self.lyrics_picker.ok_or("此控制台不支持选择歌词文件")?)()
    }

    pub fn read_lyrics_file(&self, path: &std::path::Path) -> Result<(String, String), String> {
        crate::lyrics::read_lyrics_text_file(path)
    }

    pub fn lyrics_url(&self) -> String {
        self.config().lyrics_url
    }

    fn lyrics_api_base(&self) -> Result<String, ConsoleError> {
        self.lyrics_api_base
            .as_deref()
            .map(str::trim)
            .filter(|base| !base.is_empty())
            .map(|base| base.trim_end_matches('/').to_string())
            .ok_or_else(|| {
                ConsoleError::new(
                    "lyrics-service-unavailable",
                    "未连接本地歌词服务：此控制台未注入歌词 API 地址",
                )
            })
    }

    fn lyrics_request_timeout_error(timeout: Duration, error: &reqwest::Error) -> ConsoleError {
        let limit = if timeout.as_millis() < 1_000 {
            format!("{}ms", timeout.as_millis())
        } else {
            format!("{}s", timeout.as_secs())
        };
        ConsoleError::new(
            "lyrics-request-timeout",
            format!("本地歌词服务响应超时（{limit} 内未返回）：{error}"),
        )
    }

    fn lyrics_send_error(timeout: Duration, error: &reqwest::Error) -> ConsoleError {
        // A connect timeout (e.g. a closed local port on Windows) is a service
        // reachability failure, not a slow provider response.
        if error.is_connect() {
            return ConsoleError::new(
                "lyrics-service-unavailable",
                format!("未连接本地歌词服务：{error}"),
            );
        }
        if error.is_timeout() {
            return Self::lyrics_request_timeout_error(timeout, error);
        }
        ConsoleError::new(
            "lyrics-service-unavailable",
            format!("本地歌词服务请求失败：{error}"),
        )
    }

    fn lyrics_get_json_with_timeout(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<Value, ConsoleError> {
        let base = self.lyrics_api_base()?;
        let url = format!("{base}{path}");
        let client = self.lyrics_client.clone();
        let response = self
            .runtime_handle
            .block_on(async move { client.get(&url).timeout(timeout).send().await })
            .map_err(|error| Self::lyrics_send_error(timeout, &error))?;
        let status = response.status();
        let bytes_result = self
            .runtime_handle
            .block_on(async move { tokio::time::timeout(timeout, response.bytes()).await });
        let bytes = match bytes_result {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(error)) => {
                return Err(Self::lyrics_send_error(timeout, &error));
            }
            Err(_) => {
                return Err(ConsoleError::new(
                    "lyrics-request-timeout",
                    "本地歌词服务响应体读取超时",
                ));
            }
        };
        let value = serde_json::from_slice::<Value>(&bytes).map_err(|_| {
            ConsoleError::new("lyrics-invalid-response", "本地歌词服务返回了非 JSON 响应")
        })?;
        if !status.is_success() {
            let code = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or_else(|| match status.as_u16() {
                    401 | 403 => "lyrics-unauthorized",
                    429 => "lyrics-rate-limited",
                    408 | 504 => "lyrics-request-timeout",
                    500..=599 => "lyrics-upstream-error",
                    _ => "lyrics-http-error",
                });
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("本地歌词服务返回错误");
            return Err(ConsoleError::new(code, message));
        }
        Ok(value)
    }

    fn lyrics_post_json_with_timeout(
        &self,
        path: &str,
        body: Value,
        timeout: Duration,
    ) -> Result<Value, ConsoleError> {
        let base = self.lyrics_api_base()?;
        let url = format!("{base}{path}");
        let client = self.lyrics_client.clone();
        let response = self
            .runtime_handle
            .block_on(async move { client.post(&url).timeout(timeout).json(&body).send().await })
            .map_err(|error| Self::lyrics_send_error(timeout, &error))?;
        let status = response.status();
        let bytes_result = self
            .runtime_handle
            .block_on(async move { tokio::time::timeout(timeout, response.bytes()).await });
        let bytes = match bytes_result {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(error)) => return Err(Self::lyrics_send_error(timeout, &error)),
            Err(_) => {
                return Err(ConsoleError::new(
                    "lyrics-request-timeout",
                    "本地歌词服务响应体读取超时",
                ))
            }
        };
        let value = serde_json::from_slice::<Value>(&bytes).map_err(|_| {
            ConsoleError::new("lyrics-invalid-response", "本地歌词服务返回了非 JSON 响应")
        })?;
        if !status.is_success() {
            let code = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or_else(|| match status.as_u16() {
                    401 | 403 => "lyrics-unauthorized",
                    429 => "lyrics-rate-limited",
                    408 | 504 => "lyrics-request-timeout",
                    500..=599 => "lyrics-upstream-error",
                    _ => "lyrics-http-error",
                });
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("本地歌词服务返回错误");
            return Err(ConsoleError::new(code, message));
        }
        Ok(value)
    }

    /// Reads only the local lyrics configuration and source descriptions.
    /// Never queries the current song and never triggers a provider.
    pub fn lyrics_catalog(&self) -> Result<LyricsCatalogData, ConsoleError> {
        if let Some(cached) = self
            .lyrics_catalog_cache
            .read()
            .ok()
            .and_then(|cache| cache.clone())
        {
            return Ok(cached);
        }
        let config_value =
            self.lyrics_get_json_with_timeout("/lyrics/config", self.lyrics_short_timeout)?;
        let sources_value =
            self.lyrics_get_json_with_timeout("/lyrics/sources", self.lyrics_short_timeout)?;
        let catalog = LyricsCatalogData {
            presets: parse_lyrics_config(&config_value)?,
            sources: parse_lyrics_sources(&sources_value)?,
        };
        if let Ok(mut cache) = self.lyrics_catalog_cache.write() {
            *cache = Some(catalog.clone());
        }
        Ok(catalog)
    }

    /// `local_only` is honored for the `Current` mode: it hits
    /// `/lyrics/current?localOnly=1`, which only consults local user imports and
    /// never calls the external lyrics provider.
    pub fn lyrics_panel(
        &self,
        mode: LyricsPreviewMode,
        local_only: bool,
        now_ms: i64,
    ) -> Result<LyricsPanelData, ConsoleError> {
        self.lyrics_panel_for_candidate(mode, local_only, None, now_ms)
    }

    pub fn lyrics_panel_for_candidate(
        &self,
        mode: LyricsPreviewMode,
        local_only: bool,
        candidate_song_id: Option<&str>,
        now_ms: i64,
    ) -> Result<LyricsPanelData, ConsoleError> {
        let catalog = self.lyrics_catalog()?;
        let candidate = candidate_song_id
            .map(str::trim)
            .filter(|candidate| !candidate.is_empty());
        let timeout = if mode == LyricsPreviewMode::Current && !local_only {
            self.lyrics_query_timeout
        } else {
            self.lyrics_short_timeout
        };
        let snapshot_value = match mode {
            LyricsPreviewMode::Current if local_only => {
                let mut path = "/lyrics/current?localOnly=1".to_string();
                if let Some(candidate) = candidate {
                    path.push_str("&candidateSongId=");
                    path.push_str(&percent_encode(candidate));
                }
                self.lyrics_get_json_with_timeout(&path, timeout)?
            }
            LyricsPreviewMode::Current => {
                let path = candidate
                    .map(|candidate| {
                        format!(
                            "/lyrics/current?candidateSongId={}",
                            percent_encode(candidate)
                        )
                    })
                    .unwrap_or_else(|| "/lyrics/current".to_string());
                self.lyrics_get_json_with_timeout(&path, timeout)?
            }
            LyricsPreviewMode::Fixture => {
                self.lyrics_get_json_with_timeout("/lyrics/preview?mode=fixture", timeout)?
            }
            LyricsPreviewMode::Empty => {
                self.lyrics_get_json_with_timeout("/lyrics/preview?mode=empty", timeout)?
            }
        };
        let snapshot = parse_lyrics_snapshot(&snapshot_value)?;
        if mode == LyricsPreviewMode::Current {
            let snapshot_at = self.snapshot_at(now_ms)?;
            let current = snapshot_at.current;
            let item_id = current.as_ref().map(|item| item.id.as_str()).unwrap_or("");
            let song_id = current.as_ref().and_then(|item| item.song_id.as_deref());
            let title = current
                .as_ref()
                .map(|item| item.title.as_str())
                .unwrap_or("");
            if !snapshot_matches_current(
                &snapshot,
                &snapshot_at.session_id,
                item_id,
                song_id,
                title,
            ) {
                return Err(ConsoleError::new(
                    "stale_current",
                    "当前曲目已切换，旧歌词已丢弃，请刷新",
                ));
            }
        }
        Ok(LyricsPanelData {
            snapshot,
            presets: catalog.presets,
            sources: catalog.sources,
        })
    }

    pub fn resolve_lyrics_candidate(
        &self,
        request: &LyricsResolveRequest,
        _now_ms: i64,
    ) -> Result<LyricsSnapshot, ConsoleError> {
        let candidate = request.candidate_song_id.trim();
        if candidate.is_empty() {
            return Err(ConsoleError::new(
                "candidate_required",
                "请先选择一个同名候选歌曲",
            ));
        }
        if request.session_id.trim().is_empty() || request.item_id.trim().is_empty() {
            return Err(ConsoleError::new(
                "stale_current",
                "当前歌曲身份不完整，请刷新后重试",
            ));
        }
        let payload = json!({
            "sessionId": request.session_id,
            "itemId": request.item_id,
            "songId": request.song_id,
            "candidateSongId": candidate,
            "title": request.title,
            "artist": request.artist,
            "expectedRevision": request.expected_revision,
            "idempotencyKey": request.idempotency_key,
        });
        let response = self.lyrics_post_json_with_timeout(
            "/lyrics/current/resolve",
            payload,
            self.lyrics_query_timeout,
        )?;
        let snapshot = parse_lyrics_snapshot(&response)?;
        if !snapshot_matches_resolve_target(&snapshot, request) {
            return Err(ConsoleError::new(
                "stale_current",
                "当前歌曲或场次已切换，旧候选绑定结果已丢弃",
            ));
        }
        Ok(snapshot)
    }

    pub fn import_lyrics(
        &self,
        input: LyricsImportInput,
        now_ms: i64,
    ) -> Result<LyricsImportReceipt, ConsoleError> {
        let captured = !input.item_id.trim().is_empty() && !input.session_id.trim().is_empty();
        let (session_id, item_id, song_id, title, artist) = if captured {
            (
                input.session_id.trim().to_string(),
                input.item_id.trim().to_string(),
                input.song_id.clone(),
                input.title.trim().to_string(),
                input.artist.clone(),
            )
        } else {
            let snapshot = self.snapshot_at(now_ms)?;
            let current = snapshot.current.ok_or_else(|| {
                ConsoleError::new("no_current_song", "当前没有歌曲，无法绑定歌词")
            })?;
            (
                if input.session_id.trim().is_empty() {
                    snapshot.session_id
                } else {
                    input.session_id.trim().to_string()
                },
                if input.item_id.trim().is_empty() {
                    current.id
                } else {
                    input.item_id.trim().to_string()
                },
                input.song_id.clone().or(current.song_id),
                if input.title.trim().is_empty() {
                    current.title
                } else {
                    input.title.trim().to_string()
                },
                input.artist.clone().or(current.artist),
            )
        };
        let mut payload = json!({
            "sessionId": session_id,
            "itemId": item_id,
            "title": title,
            "text": input.text,
        });
        if let Some(song_id) = song_id
            .as_deref()
            .map(str::trim)
            .filter(|song_id| !song_id.is_empty())
            .map(str::to_string)
        {
            payload["songId"] = Value::String(song_id);
        }
        if let Some(artist) = artist
            .as_deref()
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
        {
            payload["artist"] = Value::String(artist.to_string());
        }
        if let Some(filename) = input
            .filename
            .as_deref()
            .map(str::trim)
            .filter(|filename| !filename.is_empty())
        {
            payload["filename"] = Value::String(filename.to_string());
        }
        let response = self.lyrics_post_json_with_timeout(
            "/lyrics/import",
            payload,
            self.lyrics_short_timeout,
        )?;
        parse_lyrics_import_receipt(&response)
    }

    pub fn with_host_warning(mut self, warning: tokio::sync::watch::Receiver<String>) -> Self {
        self.host_warning = Some(warning);
        self
    }

    pub fn hotkey_warning(&self) -> Option<String> {
        if let Some(warning) = &self.host_warning {
            let current = warning.borrow();
            return (!current.is_empty()).then(|| current.clone());
        }
        self.hotkeys
            .lock()
            .ok()
            .and_then(|registry| registry.failed_warning())
    }

    pub fn hotkey_pending_notice(&self) -> Option<String> {
        self.hotkeys
            .lock()
            .ok()
            .and_then(|registry| registry.pending_notice())
    }

    pub fn snapshot_at(&self, now_ms: i64) -> Result<ConsoleSnapshot, ConsoleError> {
        let cached_library = self
            .library_cache
            .read()
            .ok()
            .and_then(|cache| cache.clone());
        let (parts, library, stats, last_danmaku, statistics, sessions, library_revision, undo) =
            self.read_runtime(|runtime| {
                let parts = runtime.view_parts(now_ms);
                let library_revision = runtime.library_revision();
                let library = if cached_library
                    .as_ref()
                    .is_some_and(|cache| cache.revision == library_revision)
                {
                    None
                } else {
                    Some(Arc::new(runtime.library().clone()))
                };
                let statistics = runtime.statistics(now_ms).ok();
                let sessions = runtime
                    .managed_sessions(now_ms)
                    .unwrap_or_else(|_| vec![runtime.current_session(now_ms)]);
                (
                    parts,
                    library,
                    runtime.danmaku_stats(),
                    runtime.last_danmaku_at().clone(),
                    statistics,
                    sessions,
                    library_revision,
                    undo_preview(runtime),
                )
            });
        let cached_library = match (library, cached_library) {
            (Some(library), _) => {
                let entry = CachedLibrary {
                    revision: library_revision,
                    items: Arc::from(build_library_items(library.as_ref())),
                    library,
                };
                if let Ok(mut cache) = self.library_cache.write() {
                    if cache
                        .as_ref()
                        .is_none_or(|current| current.revision <= library_revision)
                    {
                        *cache = Some(entry.clone());
                    }
                }
                entry
            }
            (None, Some(cached)) => cached,
            (None, None) => {
                let library = Arc::new(self.read_runtime(|runtime| runtime.library().clone()));
                let entry = CachedLibrary {
                    revision: library_revision,
                    items: Arc::from(build_library_items(library.as_ref())),
                    library,
                };
                if let Ok(mut cache) = self.library_cache.write() {
                    if cache
                        .as_ref()
                        .is_none_or(|current| current.revision <= library_revision)
                    {
                        *cache = Some(entry.clone());
                    }
                }
                entry
            }
        };
        let slices = SnapshotView {
            state: &parts.state,
            timers: &parts.timers,
            last: &parts.last,
            danmaku: &parts.danmaku,
            workflow: &parts.workflow,
            walkman: &parts.walkman,
            revision: parts.revision,
            state_revision: parts.state_revision,
            library_revision: parts.library_revision,
            server_time: parts.server_time,
        };
        let mut snapshot = build_snapshot_from_view(
            &slices,
            cached_library.library.as_ref(),
            Arc::clone(&cached_library.items),
        );
        if let Some(statistics) = statistics {
            snapshot.statistics = snapshot_statistics(&statistics);
        }
        snapshot.sessions = snapshot_sessions(&sessions);
        if let Some((token, label)) = undo {
            snapshot.undo_token = token;
            snapshot.undo_label = label.to_string();
        }
        snapshot.danmaku_accepted = stats
            .get("accepted")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, i64::from(i32::MAX)) as i32;
        snapshot.danmaku_pending = stats
            .get("pending")
            .and_then(Value::as_i64)
            .unwrap_or(i64::from(snapshot.pending_count))
            .clamp(0, i64::from(i32::MAX)) as i32;
        snapshot.danmaku_last_at = last_danmaku.values().copied().max().unwrap_or(0);
        let danmaku_status: &Value = &parts.danmaku;
        snapshot.danmaku_last_message = danmaku_status
            .get("lastMessage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        snapshot.danmaku_recent = danmaku_status
            .get("recentMessages")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .rev()
                    .take(8)
                    .filter_map(|item| item.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if let Some(label) = danmaku_status.get("label").and_then(Value::as_str) {
            snapshot.danmaku_status_label = label.to_string();
        }
        if let Some(detail) = danmaku_status.get("detail").and_then(Value::as_str) {
            snapshot.danmaku_status_detail = detail.to_string();
        }
        Ok(snapshot)
    }

    pub fn start_stream(&self, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        self.perform("startStream", json!({}), now_ms)?;
        Ok(receipt("startStream", "直播已开始"))
    }

    pub fn end_stream(&self, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        self.perform("endStream", json!({}), now_ms)?;
        Ok(receipt("endStream", "直播已结束，可在场次统计中查看记录"))
    }

    pub fn press_hotkey(
        &self,
        key: &str,
        request_id: Option<&str>,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let action = normalize_key(key);
        if action != "F9" && !is_supported_key(&action) {
            return Err(ConsoleError::invalid_argument(format!(
                "不支持的快捷键：{key}（仅支持 F1–F7 和 F9）"
            )));
        }
        let args = match action.as_str() {
            "F6" | "F7" => match request_id.filter(|id| !id.trim().is_empty()) {
                Some(id) => json!({"requestId": id.trim()}),
                None => json!({}),
            },
            _ => json!({}),
        };
        let action_for_run = match action.as_str() {
            "F1" => "consoleNext",
            "F5" => "consoleSkip",
            "F9" => "toggleHidden",
            key => key,
        };
        let response_and_message = self.mutate_runtime(|runtime| {
            let before = runtime.state();
            let response = runtime
                .perform_action(action_for_run, args, now_ms)
                .map_err(|error| format!("{action_for_run}: {error}"))?;
            let message = if response.ok {
                hotkey_success_message(&action, &before)
            } else {
                String::new()
            };
            Ok((response, message))
        })?;
        let (response, message) = response_and_message;
        ensure_action_ok(&response)?;
        Ok(receipt(action, message))
    }

    pub(crate) fn undo_if_current(
        &self,
        expected: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        // New chat messages can change the last undoable event between rendering
        // the button and clicking it. Verify and dispatch under one runtime lock.
        let result = self.mutate_runtime(|runtime| {
            let Some((token, label)) = undo_preview(runtime) else {
                return Ok(None);
            };
            if expected != token {
                return Ok(None);
            }
            let response = runtime.perform_action("F4", json!({}), now_ms)?;
            Ok(Some((response, label)))
        })?;
        let (response, label) = result.ok_or_else(|| {
            ConsoleError::new("undo-changed", "最近操作已变化，请核对撤销按钮后再试")
        })?;
        ensure_action_ok(&response)?;
        Ok(receipt("F4", format!("已{label}")))
    }

    pub fn dispatch_hotkey_at(
        &self,
        key: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        self.press_hotkey(key, None, now_ms)
    }

    pub fn approve_request(
        &self,
        request_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let request_id = required_text(request_id, "点歌请求编号")?;
        self.perform("approve", json!({"requestId": request_id}), now_ms)?;
        Ok(receipt("approve", "已通过点歌并加入队尾"))
    }

    pub fn reject_request(
        &self,
        request_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let request_id = required_text(request_id, "点歌请求编号")?;
        self.perform("reject", json!({"requestId": request_id}), now_ms)?;
        Ok(receipt("reject", "已拒绝该点歌"))
    }

    pub fn add_song(&self, value: &str, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        let value = required_text(value, "歌曲名")?;
        self.perform("addSong", json!({"value": value}), now_ms)?;
        Ok(receipt("addSong", format!("已添加歌曲：{value}")))
    }

    pub(crate) fn queue_library_song(
        &self,
        song_id: &str,
        title: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let song_id = required_text(song_id, "曲目编号")?;
        let title = required_text(title, "歌曲名")?;
        self.perform(
            "addSong",
            json!({"value": title, "songId": song_id}),
            now_ms,
        )?;
        let message = if song_title::length(title) > song_title::LIMIT {
            format!("已取歌名前 {} 字加入队尾", song_title::LIMIT)
        } else {
            format!("《{title}》已加入队尾")
        };
        Ok(receipt("addSong", message))
    }

    pub fn add_blindbox(&self, tag: &str, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        let tag = required_text(tag, "盲盒标签")?;
        self.perform("addBlindbox", json!({"value": tag}), now_ms)?;
        Ok(receipt("addBlindbox", format!("已添加盲盒：{tag}")))
    }

    pub fn clear_queue(&self, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        self.perform("consoleClear", json!({}), now_ms)?;
        Ok(receipt("consoleClear", "已清空点歌队列"))
    }

    // The first waiting row can become the live song between a click and
    // dispatch. Validate the row and destination under the same lock as the edit.
    fn edit_queue_row(
        &self,
        action: &str,
        item_id: &str,
        destination: Option<usize>,
        now_ms: i64,
    ) -> Result<(), ConsoleError> {
        let item_id = required_text(item_id, "队列项目编号")?;
        let response = self.mutate_runtime(|runtime| {
            let state = runtime.state();
            let position = state.queue.iter().position(|item| item.item_id == item_id);
            let first_waiting = usize::from(state.song.started_at.is_some());
            let waiting = position.is_some_and(|index| index >= first_waiting);
            let held = action == "removeItem"
                && state.suspended.iter().any(|item| item.item_id == item_id);
            if !waiting && !held {
                return Ok(None);
            }
            let mut args = json!({"itemId": item_id});
            if let Some(index) = destination {
                if !(first_waiting..state.queue.len()).contains(&index) {
                    return Ok(None);
                }
                args["toIndex"] = json!(index);
            }
            runtime.perform_action(action, args, now_ms).map(Some)
        })?;
        let response = response
            .ok_or_else(|| ConsoleError::new("queue-changed", "队列已变化，请重新选择待唱歌曲"))?;
        ensure_action_ok(&response)
    }

    pub fn remove_queue_item(
        &self,
        item_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        self.edit_queue_row("removeItem", item_id, None, now_ms)?;
        Ok(receipt("removeItem", "已从队列移除"))
    }

    pub fn suspend_queue_item(
        &self,
        item_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        self.edit_queue_row("suspendItem", item_id, None, now_ms)?;
        Ok(receipt("suspendItem", "已挂起，等待恢复"))
    }

    pub fn resume_queue_item(
        &self,
        item_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let item_id = required_text(item_id, "队列项目编号")?;
        self.perform("resumeItem", json!({"itemId": item_id}), now_ms)?;
        Ok(receipt("resumeItem", "已恢复到队列末尾"))
    }

    pub fn move_queue_item(
        &self,
        item_id: &str,
        to_index: i32,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let destination = usize::try_from(to_index)
            .map_err(|_| ConsoleError::invalid_argument("目标位置不能小于 0"))?;
        self.edit_queue_row("moveItem", item_id, Some(destination), now_ms)?;
        Ok(receipt("moveItem", "已调整队列顺序"))
    }

    pub fn rename_queue_item(
        &self,
        item_id: &str,
        title: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let item_id = required_text(item_id, "队列项目编号")?;
        let title = required_text(title, "歌曲名")?;
        self.perform(
            "renameItem",
            json!({"itemId": item_id, "title": title}),
            now_ms,
        )?;
        Ok(receipt("renameItem", "已修改歌曲名"))
    }

    pub fn restore_last_session(&self, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        self.perform("restore", json!({}), now_ms)?;
        Ok(receipt("restore", "已恢复上一场记录"))
    }

    pub fn new_session(&self, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        let session_id = self
            .mutate_runtime(|runtime| runtime.new_session(now_ms))
            .map_err(session_error)?;
        Ok(receipt(
            "newSession",
            format!("已新建直播场次：{session_id}"),
        ))
    }

    pub fn restore_session(
        &self,
        session_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let session_id = required_text(session_id, "场次编号")?;
        let source = session_id.to_string();
        let new_session_id = self
            .mutate_runtime(move |runtime| runtime.restore_session_from(&source, now_ms))
            .map_err(session_error)?;
        Ok(receipt(
            "restoreSession",
            format!("已恢复场次 {session_id}，当前场次：{new_session_id}"),
        ))
    }

    pub fn copy_session(
        &self,
        session_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let session_id = required_text(session_id, "场次编号")?;
        let source = session_id.to_string();
        let new_session_id = self
            .mutate_runtime(move |runtime| runtime.restore_session_from(&source, now_ms))
            .map_err(session_error)?;
        Ok(receipt(
            "copySession",
            format!("已复制场次 {session_id}，当前场次：{new_session_id}"),
        ))
    }

    pub fn delete_session(
        &self,
        session_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let session_id = required_text(session_id, "场次编号")?;
        let target = session_id.to_string();
        self.mutate_runtime(move |runtime| runtime.delete_session(&target, now_ms))
            .map_err(session_error)?;
        Ok(receipt(
            "deleteSession",
            format!("已删除场次：{session_id}"),
        ))
    }

    pub fn export_session(
        &self,
        session_id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let session_id = required_text(session_id, "场次编号")?;
        let export = self
            .read_runtime(|runtime| runtime.export_session(session_id, now_ms))
            .map_err(session_message_error)?;
        let directory = self
            .export_dir
            .clone()
            .ok_or_else(|| ConsoleError::invalid_argument("当前控制台未配置导出目录"))?;
        let path = write_session_export(&directory, &export)?;
        Ok(receipt(
            "exportSession",
            format!("已导出到 {}（同目录附 Markdown 复盘）", path.display()),
        ))
    }

    pub fn dismiss_restore(&self, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        self.perform("dismissRestore", json!({}), now_ms)?;
        Ok(receipt("dismissRestore", "已忽略上一场记录"))
    }

    pub fn toggle_overlay_hidden(&self, now_ms: i64) -> Result<ActionReceipt, ConsoleError> {
        self.perform("toggleHidden", json!({}), now_ms)?;
        Ok(receipt("toggleHidden", "已切换 OBS 叠层显示状态"))
    }

    pub fn save_library_song(
        &self,
        input: &LibrarySongInput,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        if input.id.trim().is_empty() {
            self.add_library_song(input, now_ms)
        } else {
            self.update_library_song(input, now_ms)
        }
    }

    pub fn add_library_song(
        &self,
        input: &LibrarySongInput,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let title = required_text(&input.title, "歌名")?;
        let body = library_body("add", None, title, input)?;
        let count = self.library_op(&body, now_ms, "empty")?;
        Ok(receipt(
            "library.add",
            format!("已添加到曲库，当前共 {count} 首"),
        ))
    }

    pub fn update_library_song(
        &self,
        input: &LibrarySongInput,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let id = required_text(&input.id, "曲目编号")?;
        let title = required_text(&input.title, "歌名")?;
        let body = library_body("update", Some(id), title, input)?;
        let count = self.library_op(&body, now_ms, "not-found")?;
        Ok(receipt(
            "library.update",
            format!("曲目已更新，曲库共 {count} 首"),
        ))
    }

    pub fn delete_library_song(
        &self,
        id: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let id = required_text(id, "曲目编号")?;
        let count = self.library_op(&json!({"op": "delete", "id": id}), now_ms, "not-found")?;
        Ok(receipt(
            "library.delete",
            format!("已从曲库删除，当前共 {count} 首"),
        ))
    }

    pub fn bulk_import_library(
        &self,
        text: &str,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        if text.trim().is_empty() {
            return Err(ConsoleError::invalid_argument("批量导入内容不能为空"));
        }
        let count = self.library_op(&json!({"op": "bulk", "text": text}), now_ms, "empty")?;
        Ok(receipt(
            "library.bulk",
            format!("已批量导入，当前共 {count} 首"),
        ))
    }

    pub fn update_settings(
        &self,
        input: &SettingsInput,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let (patch, message) = input.patch()?;
        self.mutate_runtime(move |runtime| runtime.update_settings(patch, now_ms))?;
        Ok(receipt("updateSettings", message))
    }

    pub fn update_overlay_layout(
        &self,
        layout: Value,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        let object = layout
            .as_object()
            .ok_or_else(|| ConsoleError::invalid_argument("叠层布局必须是对象"))?;
        if object.is_empty() {
            return Err(ConsoleError::invalid_argument("叠层布局不能为空"));
        }
        self.mutate_runtime(move |runtime| {
            runtime.update_settings(json!({"layout":layout}), now_ms)
        })?;
        Ok(receipt(
            "updateOverlayLayout",
            "叠层已保存，已向连接的浏览器源推送布局",
        ))
    }

    pub fn reconnect(&self) -> Result<ActionReceipt, ConsoleError> {
        let handler = self
            .reconnect_handler
            .as_ref()
            .ok_or_else(|| ConsoleError::invalid_argument("当前控制台未配置弹幕重连"))?;
        handler().map_err(ConsoleError::runtime)?;
        Ok(receipt("reconnect", "已请求重新连接弹幕"))
    }

    pub fn open_data_dir(&self) -> Result<ActionReceipt, ConsoleError> {
        let dir = self
            .data_dir
            .as_ref()
            .ok_or_else(|| ConsoleError::invalid_argument("当前控制台未配置数据目录"))?;
        if !dir.is_dir() {
            return Err(ConsoleError::invalid_argument("数据目录不存在或无法访问"));
        }
        #[cfg(target_os = "windows")]
        let opener = "explorer.exe";
        #[cfg(target_os = "macos")]
        let opener = "open";
        #[cfg(all(unix, not(target_os = "macos")))]
        let opener = "xdg-open";
        std::process::Command::new(opener)
            .arg(dir)
            .spawn()
            .map_err(|error| {
                ConsoleError::new("open-dir-failed", format!("无法打开数据目录：{error}"))
            })?;
        Ok(receipt("openDataDir", "已请求打开数据目录"))
    }

    pub fn open_preview(&self) -> Result<ActionReceipt, ConsoleError> {
        let url = self.config().preview_url;
        self.url_opener.open(&url)?;
        Ok(receipt("obs.preview", "已请求打开 OBS 叠层预览"))
    }

    pub fn open_overlay_editor(&self) -> Result<ActionReceipt, ConsoleError> {
        let url = self.config().editor_url;
        self.url_opener.open(&url)?;
        Ok(receipt("obs.editor", "已请求打开叠层布局编辑"))
    }

    fn perform(
        &self,
        name: &str,
        args: Value,
        now_ms: i64,
    ) -> Result<ActionResponse, ConsoleError> {
        let name_owned = name.to_string();
        let name_for_error = name_owned.clone();
        let response = self.mutate_runtime(move |runtime| {
            runtime
                .perform_action(&name_owned, args, now_ms)
                .map_err(|error| format!("{name_for_error}: {error}"))
        })?;
        ensure_action_ok(&response)?;
        Ok(response)
    }

    fn library_op(
        &self,
        body: &Value,
        now_ms: i64,
        missing_error: &str,
    ) -> Result<i64, ConsoleError> {
        let body = body.clone();
        let response = self.mutate_runtime(move |runtime| {
            runtime
                .library_op(&body, now_ms)
                .map_err(|error| format!("library: {error}"))
        })?;
        ensure_library_ok(&response, missing_error)?;
        Ok(response
            .body
            .get("count")
            .and_then(Value::as_i64)
            .unwrap_or(0))
    }

    fn read_runtime<T>(&self, callback: impl FnOnce(&CoreRuntime) -> T) -> T {
        let runtime = Arc::clone(&self.runtime);
        self.runtime_handle.block_on(async move {
            let guard = runtime.lock().await;
            callback(&guard)
        })
    }

    fn mutate_runtime<T>(
        &self,
        callback: impl FnOnce(&mut CoreRuntime) -> Result<T, String>,
    ) -> Result<T, ConsoleError> {
        let runtime = Arc::clone(&self.runtime);
        self.runtime_handle
            .block_on(async move {
                let mut guard = runtime.lock().await;
                callback(&mut guard)
            })
            .map_err(ConsoleError::runtime)
    }
}

pub fn unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

pub fn hotkey_label(key: &str) -> Option<&'static str> {
    match normalize_key(key).as_str() {
        "F1" => Some("开始演唱 / 完成本首"),
        "F5" => Some("跳过当前歌曲"),
        "F9" => Some("显示 / 隐藏叠层"),
        _ => action_for_key(key),
    }
}

pub fn binding_status_rows(registry: &HotkeyRegistry) -> Vec<(HotkeyBinding, bool, bool)> {
    registry
        .bindings()
        .iter()
        .cloned()
        .map(|binding| {
            let registered = binding.is_registered();
            let failed = binding.is_failed();
            (binding, registered, failed)
        })
        .collect()
}

fn receipt(action: impl Into<String>, message: impl Into<String>) -> ActionReceipt {
    ActionReceipt {
        action: action.into(),
        message: message.into(),
    }
}

fn ensure_action_ok(response: &ActionResponse) -> Result<(), ConsoleError> {
    if response.ok {
        Ok(())
    } else {
        Err(response_error(&response.body, "action-failed"))
    }
}

fn ensure_library_ok(response: &LibraryResponse, missing_error: &str) -> Result<(), ConsoleError> {
    if response.ok {
        Ok(())
    } else {
        Err(response_error(&response.body, missing_error))
    }
}

fn response_error(body: &Value, fallback: &str) -> ConsoleError {
    let code = body
        .get("error")
        .and_then(Value::as_str)
        .filter(|code| !code.trim().is_empty())
        .unwrap_or(fallback);
    let mut error = ConsoleError::from_code(code);
    if let Some(index) = body.get("songIndex").and_then(Value::as_u64) {
        error.message = format!("第 {index} 首的{}", error.message);
    }
    error
}

fn session_error(error: ConsoleError) -> ConsoleError {
    let detail = error.detail.clone().unwrap_or_default();
    if detail.contains("不能") || detail.contains("不存在") || detail.contains("没有可恢复")
    {
        ConsoleError::invalid_argument(detail)
    } else {
        error
    }
}

fn session_message_error(message: String) -> ConsoleError {
    if message.contains("不能") || message.contains("不存在") || message.contains("没有可恢复")
    {
        ConsoleError::invalid_argument(message)
    } else {
        ConsoleError::runtime(message)
    }
}

fn safe_session_filename(session_id: &str) -> String {
    let mut sanitized = String::new();
    for character in session_id.trim().chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
            sanitized.push(character);
        } else if !sanitized.ends_with('_') {
            sanitized.push('_');
        }
    }
    let trimmed = sanitized.trim_matches(|character| character == '.' || character == '_');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

fn write_session_export(directory: &Path, export: &SessionExport) -> Result<PathBuf, ConsoleError> {
    fs::create_dir_all(directory)
        .map_err(|error| ConsoleError::runtime(format!("创建导出目录失败：{error}")))?;
    let stem = safe_session_filename(&export.session.session_id);
    let json_path = directory.join(format!("{stem}.json"));
    let markdown_path = directory.join(format!("{stem}.md"));
    let document = serde_json::to_string_pretty(export)
        .map_err(|error| ConsoleError::runtime(format!("序列化场次导出失败：{error}")))?;
    fs::write(&json_path, document)
        .map_err(|error| ConsoleError::runtime(format!("写入场次导出失败：{error}")))?;
    fs::write(&markdown_path, export.recap.as_bytes())
        .map_err(|error| ConsoleError::runtime(format!("写入复盘文件失败：{error}")))?;
    Ok(json_path)
}

fn undo_preview(runtime: &CoreRuntime) -> Option<(String, &'static str)> {
    let event = runtime.undo_target()?;
    let label = match event.kind.as_str() {
        "request_in" | "request_auto" => "撤销点歌",
        "request_approve" => "撤销通过",
        "request_reject" => "撤销拒绝",
        "queue_add" => "撤销加歌",
        "queue_remove" => "撤销移除",
        "queue_clear" => "撤销清空",
        "queue_move" => "撤销调序",
        "queue_rename" => "撤销改名",
        "queue_suspend" => "撤销挂起",
        "queue_resume" => "撤销恢复",
        "song_start" => "撤销开唱",
        "song_finish" => "撤销完成",
        "song_skip" => "撤销跳过",
        "song_resing" => "撤销重唱",
        "blindbox_draw" => "撤销揭晓",
        "settings_update" => "撤销设置",
        _ => "撤销",
    };
    Some((format!("{}:{}", runtime.session_id(), event.seq), label))
}

fn hotkey_success_message(action: &str, before: &zhouzhou_domain::State) -> String {
    match action {
        "F1" if before.status == Status::Singing => "当前歌曲已完成",
        "F1" => "已开始演唱当前歌曲",
        "F2" if before.status == Status::Break => "休息结束，继续直播",
        "F2" => "已进入休息",
        "F3" => "盲盒已揭晓",
        "F4" => "已撤销最近操作",
        "F5" => "已跳过当前歌曲",
        "F9" if before.hidden => "已显示 OBS 叠层",
        "F9" => "已隐藏 OBS 叠层",
        "F6" => "已通过点歌并加入队尾",
        "F7" => "已拒绝该点歌",
        _ => "操作已完成",
    }
    .to_string()
}

fn required_text<'a>(value: &'a str, label: &str) -> Result<&'a str, ConsoleError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ConsoleError::invalid_argument(format!("{label}不能为空")));
    }
    Ok(trimmed)
}

pub(crate) fn parse_range(
    label: &str,
    raw: &str,
    min: f64,
    max: f64,
    integer: bool,
) -> Result<f64, ConsoleError> {
    let value = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| ConsoleError::invalid_argument(format!("{label}必须是数字")))?;
    if !value.is_finite() || value < min || value > max || (integer && value.fract() != 0.0) {
        return Err(ConsoleError::invalid_argument(format!(
            "{label}必须在 {min} 到 {max} 之间{}",
            if integer { "且为整数" } else { "" }
        )));
    }
    Ok(value)
}

pub(crate) fn parse_integer(
    label: &str,
    raw: &str,
    min: u64,
    max: u64,
) -> Result<u64, ConsoleError> {
    let trimmed = raw.trim();
    let value = trimmed
        .parse::<u64>()
        .map_err(|_| ConsoleError::invalid_argument(format!("{label}必须是非负整数")))?;
    if value < min || value > max {
        return Err(ConsoleError::invalid_argument(format!(
            "{label}必须在 {min} 到 {max} 之间"
        )));
    }
    Ok(value)
}

fn normalize_function_key(raw: &str) -> Option<String> {
    let upper = raw.trim().to_ascii_uppercase();
    let number = upper.strip_prefix('F')?.parse::<u8>().ok()?;
    (1..=24).contains(&number).then(|| format!("F{number}"))
}

fn parse_duration(raw: &str) -> Result<Option<u64>, ConsoleError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let invalid = || ConsoleError::invalid_argument("时长请填写 mm:ss 或非负整数秒数");
    let number = |part: &str| {
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid());
        }
        part.parse::<u64>().map_err(|_| invalid())
    };
    let Some((minutes, seconds)) = raw.split_once(':') else {
        return number(raw).map(Some);
    };
    let remainder = number(seconds)?;
    if seconds.len() != 2 || remainder >= 60 {
        return Err(invalid());
    }
    let total = number(minutes)?
        .checked_mul(60)
        .and_then(|value| value.checked_add(remainder))
        .ok_or_else(invalid)?;
    Ok(Some(total))
}

fn library_body(
    op: &str,
    id: Option<&str>,
    title: &str,
    input: &LibrarySongInput,
) -> Result<Value, ConsoleError> {
    let aliases: Vec<_> = input
        .aliases
        .split([',', '，'])
        .map(str::trim)
        .filter(|alias| !alias.is_empty())
        .collect();
    let mut body = json!({
        "op": op,
        "title": title.trim(),
        "durationSec": parse_duration(&input.duration)?,
        "aliases": aliases,
        "allowBlindbox": input.allow_blindbox,
        "tags": parse_tags(&input.tags),
        "artist": input.artist.trim(),
        "lyricist": input.lyricist.trim(),
        "composer": input.composer.trim(),
        "cue": input.cue.trim()
    });
    if let Some(id) = id {
        if let Some(object) = body.as_object_mut() {
            object.insert("id".to_string(), Value::String(id.to_string()));
        }
    }
    Ok(body)
}

pub fn parse_tags(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for tag in raw.split([',', '，', '、', ';', '；', '/']) {
        let tag = tag.trim();
        if !tag.is_empty() && !tags.iter().any(|existing| existing == tag) {
            tags.push(tag.to_string());
        }
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;
    use zhouzhou_application::SystemRandom;
    use zhouzhou_domain::{DanmakuInput, StoredEvent};

    fn test_backend() -> (tokio::runtime::Runtime, ConsoleBackend) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let core = CoreRuntime::fresh(json!({}), zhouzhou_domain::SongLibrary::default(), 1_000);
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone());
        (runtime, backend)
    }

    #[test]
    fn pages_only_write_their_own_fields() {
        let (patch, _) = SettingsInput::Live {
            room_id: " 123 ".into(),
            auto_start_on_live: true,
        }
        .patch()
        .unwrap();
        assert_eq!(
            patch,
            json!({"anchor":{"roomId":"123"},"autoStartOnLive":true})
        );
        let (patch, _) = SettingsInput::Rules {
            auto_approve_enabled: true,
            auto_approve_level: "5".into(),
            auto_approve_fan_club_only: true,
            queue_max: "20".into(),
            per_user_queue_max: "2".into(),
            duplicate_policy: "notify".into(),
            undo_levels: "4".into(),
        }
        .patch()
        .unwrap();
        assert_eq!(patch["duplicatePolicy"], "notify");
        assert!(patch.get("anchor").is_none() && patch.get("hotkeys").is_none());
        let mut keys = [" f24 ", "F2", "F3", "F4", "F5", "F6", "F7", "F9"].map(str::to_owned);
        let (patch, _) = SettingsInput::Keys(keys.clone()).patch().unwrap();
        assert_eq!(patch["hotkeys"]["startNext"], "F24");
        assert_eq!(patch.as_object().unwrap().len(), 1);
        for invalid in ["f2", "F0", "F25", ""] {
            keys[0] = invalid.into();
            assert!(SettingsInput::Keys(keys.clone()).patch().is_err());
        }
    }

    #[test]
    fn tag_parser_accepts_common_separators_and_deduplicates() {
        assert_eq!(
            parse_tags("流行, 古风，流行、周杰伦/经典"),
            vec!["流行", "古风", "周杰伦", "经典"]
        );
        assert!(parse_tags(" ,， ").is_empty());
    }

    #[test]
    fn snapshot_populates_statistics_from_runtime() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let now = 1_800_000_000_000i64;
        let core = CoreRuntime::fresh(json!({}), zhouzhou_domain::SongLibrary::default(), now);
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone());
        let snapshot = backend.snapshot_at(now).unwrap();
        assert_eq!(snapshot.statistics.generated_at, now);
        assert!(!snapshot.statistics.week_label.is_empty());
        assert!(snapshot.statistics.week_start_ms > 0);
        assert!(snapshot.statistics.week_end_ms > snapshot.statistics.week_start_ms);
        assert!(snapshot.statistics.week_label.contains('–'));
    }

    #[test]
    fn snapshot_exposes_event_derived_workflow_states() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let events = vec![
            StoredEvent {
                seq: 1,
                t: 1_000,
                kind: "session_new".into(),
                p: json!({"sessionId":"s1"}),
            },
            StoredEvent {
                seq: 2,
                t: 2_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"q1","kind":"song","value":"跳过"}),
            },
            StoredEvent {
                seq: 3,
                t: 3_000,
                kind: "song_skip".into(),
                p: json!({"itemId":"q1"}),
            },
            StoredEvent {
                seq: 4,
                t: 4_000,
                kind: "request_in".into(),
                p: json!({"requestId":"r1","kind":"song","value":"待处理"}),
            },
            StoredEvent {
                seq: 5,
                t: 5_000,
                kind: "request_approve".into(),
                p: json!({"requestId":"r1"}),
            },
            StoredEvent {
                seq: 6,
                t: 6_000,
                kind: "request_in".into(),
                p: json!({"requestId":"r2","kind":"song","value":"失败"}),
            },
            StoredEvent {
                seq: 7,
                t: 7_000,
                kind: "request_reject".into(),
                p: json!({"requestId":"r2"}),
            },
        ];
        let core = CoreRuntime::from_parts(
            json!({}),
            json!({}),
            zhouzhou_domain::SongLibrary::default(),
            events,
            "s1".into(),
            None,
            Box::new(SystemRandom),
            None,
        );
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone());
        let snapshot = backend.snapshot_at(10_000).unwrap();
        assert_eq!(snapshot.workflow.pending_count, 0);
        assert_eq!(snapshot.workflow.accepted_count, 1);
        assert_eq!(snapshot.workflow.failed_count, 1);
        assert_eq!(snapshot.workflow.skipped_count, 1);
        assert_eq!(snapshot.workflow.items.len(), 3);
        assert_eq!(
            snapshot
                .workflow
                .items
                .iter()
                .find(|item| item.item_id == "q1")
                .unwrap()
                .status_key,
            "skipped"
        );
        drop(runtime);
    }

    #[test]
    fn queue_center_tracks_enqueue_play_pause_resume_finish_skip_and_failure() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let now = 1_800_000_000_000i64;
        let library: SongLibrary = serde_json::from_value(json!({
            "songs": [
                {"id": "song-1", "title": "晴天", "durationSec": 269},
                {"id": "song-2", "title": "夜曲", "durationSec": 226}
            ]
        }))
        .unwrap();
        let core = CoreRuntime::fresh(
            json!({
                "anchor": {"roomId": "728800"},
                "acceptRequests": true,
                "reviewEnabled": true,
                "autoApproveEnabled": false
            }),
            library,
            now,
        );
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone());

        backend.start_stream(now).unwrap();
        backend.add_song("晴天", now + 1).unwrap();
        let queued = backend.snapshot_at(now + 2).unwrap();
        assert_eq!(queued.status_label, "直播中");
        assert_eq!(queued.queue.len(), 1);
        assert!(!queued.queue[0].is_current);
        assert_eq!(queued.queue[0].status_key, "queued");
        assert_eq!(queued.queue[0].status_label, "已入队");
        assert_eq!(queued.queue[0].duration_text, "04:29");
        assert_eq!(queued.workflow.playing_count, 0);
        let first_id = queued.queue[0].id.clone();
        let first_workflow = queued
            .workflow
            .items
            .iter()
            .find(|item| item.item_id == first_id)
            .unwrap();
        assert_eq!(first_workflow.status_key, "accepted");
        assert_eq!(first_workflow.status_label, "已入队");

        backend.press_hotkey("F1", None, now + 3).unwrap();
        let singing = backend.snapshot_at(now + 4).unwrap();
        assert!(singing.is_singing);
        assert_eq!(singing.status_label, "播放中");
        assert!(singing.queue[0].is_current);
        assert_eq!(singing.queue[0].status_label, "播放中");
        assert_eq!(singing.workflow.playing_count, 1);

        backend.press_hotkey("F2", None, now + 5).unwrap();
        let paused = backend.snapshot_at(now + 6).unwrap();
        assert!(paused.is_break);
        assert!(paused.paused_song);
        assert_eq!(paused.status_key, "break");
        assert_eq!(paused.status_label, "已暂停");
        assert!(paused.queue[0].is_current);
        assert_eq!(paused.queue[0].status_key, "paused");
        assert_eq!(paused.queue[0].status_label, "已暂停");
        assert_eq!(paused.workflow.playing_count, 0);
        let paused_workflow = paused
            .workflow
            .items
            .iter()
            .find(|item| item.item_id == first_id)
            .unwrap();
        assert_eq!(paused_workflow.status_key, "accepted");
        assert_eq!(paused_workflow.status_label, "已暂停");

        backend.press_hotkey("F2", None, now + 7).unwrap();
        let resumed = backend.snapshot_at(now + 8).unwrap();
        assert!(resumed.is_singing);
        assert!(resumed.queue[0].is_current);
        assert_eq!(resumed.queue[0].status_label, "播放中");
        assert_eq!(resumed.workflow.playing_count, 1);

        backend.press_hotkey("F1", None, now + 9).unwrap();
        let finished = backend.snapshot_at(now + 10).unwrap();
        assert_eq!(finished.status_label, "直播中");
        assert_eq!(finished.sung_count, 1);
        assert_eq!(finished.sung[0].title, "晴天");
        assert!(finished.queue.is_empty());
        assert_eq!(finished.workflow.playing_count, 0);
        let finished_workflow = finished
            .workflow
            .items
            .iter()
            .find(|item| item.item_id == first_id)
            .unwrap();
        assert_eq!(finished_workflow.status_key, "completed");
        assert_eq!(finished_workflow.status_label, "已完成");

        backend.add_song("夜曲", now + 11).unwrap();
        backend.press_hotkey("F5", None, now + 12).unwrap();
        let skipped = backend.snapshot_at(now + 13).unwrap();
        assert!(skipped.queue.is_empty());
        assert_eq!(skipped.sung_count, 1);
        let skipped_workflow = skipped
            .workflow
            .items
            .iter()
            .find(|item| item.title == "夜曲")
            .unwrap();
        assert_eq!(skipped_workflow.status_key, "skipped");
        assert_eq!(skipped_workflow.status_label, "已跳过");

        let ingest = runtime.block_on(async {
            backend.runtime.lock().await.ingest_danmaku(
                "dyhub",
                &DanmakuInput {
                    nick: Some("小舟".into()),
                    badge: None,
                    text: "排队 晴天".into(),
                    ts: Some(now + 14),
                    source: "dyhub".into(),
                    room_id: Some(json!("728800")),
                },
                now + 14,
            )
        });
        assert!(ingest.is_ok());
        let pending = backend.snapshot_at(now + 15).unwrap();
        assert_eq!(pending.pending_count, 1);
        let request_id = pending.pending[0].request_id.clone();
        backend.reject_request(&request_id, now + 16).unwrap();
        let rejected = backend.snapshot_at(now + 17).unwrap();
        assert_eq!(rejected.pending_count, 0);
        let rejected_workflow = rejected
            .workflow
            .items
            .iter()
            .find(|item| item.request_id == request_id)
            .unwrap();
        assert_eq!(rejected_workflow.status_key, "failed");
        assert_eq!(rejected_workflow.status_label, "失败");
        assert!(rejected_workflow.reason.contains("拒绝"));
        assert_eq!(rejected.workflow.playing_count, 0);
    }

    #[test]
    fn rename_queue_item_updates_title_and_rejects_invalid_input() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let now = 1_800_000_000_000i64;
        let core = CoreRuntime::fresh(json!({}), zhouzhou_domain::SongLibrary::default(), now);
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone());
        backend.add_song("晴天", now).unwrap();
        let item_id = backend.snapshot_at(now).unwrap().queue[0].id.clone();

        backend
            .rename_queue_item(&item_id, "  晴天（现场）  ", now + 100)
            .unwrap();
        let snapshot = backend.snapshot_at(now + 200).unwrap();
        assert_eq!(snapshot.queue[0].title, "晴天（现场）");

        assert!(backend
            .rename_queue_item(&item_id, "   ", now + 300)
            .is_err());
        assert!(backend
            .rename_queue_item("missing", "新名字", now + 400)
            .is_err());
    }

    #[test]
    fn snapshot_reuses_cached_library_and_tracks_runtime_revisions() {
        let (runtime, backend) = test_backend();
        let now = 1_800_000_000_000i64;
        backend
            .add_library_song(
                &LibrarySongInput {
                    title: "晴天".into(),
                    ..Default::default()
                },
                now,
            )
            .unwrap();
        let first = backend.snapshot_at(now + 100).unwrap();
        let (revision, library_revision) = runtime.block_on(async {
            let runtime_arc = backend.runtime_arc();
            let guard = runtime_arc.lock().await;
            (guard.revision(), guard.library_revision())
        });
        assert_eq!(first.revision, revision);
        assert_eq!(first.library_revision, library_revision);
        assert!(first.revision > 0);
        assert!(first.library_revision > 0);
        assert_eq!(first.library.len(), 1);

        backend.add_song("队列歌曲", now + 200).unwrap();
        let second = backend.snapshot_at(now + 300).unwrap();
        assert!(second.revision > first.revision);
        assert_eq!(second.library_revision, first.library_revision);
        assert!(Arc::ptr_eq(&first.library, &second.library));

        backend
            .add_library_song(
                &LibrarySongInput {
                    title: "夜曲".into(),
                    ..Default::default()
                },
                now + 400,
            )
            .unwrap();
        let third = backend.snapshot_at(now + 500).unwrap();
        assert!(third.library_revision > second.library_revision);
        assert!(!Arc::ptr_eq(&second.library, &third.library));
        assert_eq!(third.library.len(), 2);
        drop(runtime);
    }

    #[test]
    fn snapshot_reuses_empty_library_cache_before_first_mutation() {
        let (runtime, backend) = test_backend();
        let now = 1_800_000_000_000i64;
        let first = backend.snapshot_at(now).unwrap();
        let second = backend.snapshot_at(now + 100).unwrap();
        assert_eq!(first.library_revision, 0);
        assert_eq!(second.library_revision, 0);
        assert!(first.library.is_empty());
        assert!(Arc::ptr_eq(&first.library, &second.library));
        drop(runtime);
    }

    #[test]
    fn export_session_writes_json_and_markdown_and_blocks_current_delete() {
        let (runtime, backend) = test_backend();
        let now = 1_800_000_000_000i64;
        backend.add_song("晴天", now).unwrap();
        backend.dispatch_hotkey_at("F1", now + 1_000).unwrap();
        backend.dispatch_hotkey_at("F1", now + 3_000).unwrap();
        let session_id = backend.snapshot_at(now + 3_000).unwrap().session_id;
        assert!(backend.delete_session(&session_id, now + 4_000).is_err());

        let directory = std::env::temp_dir().join(format!(
            "zhouzhou-native-export-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&directory);
        let backend = backend.with_export_dir(&directory);
        let receipt = backend.export_session(&session_id, now + 5_000).unwrap();
        assert!(receipt.message.contains("已导出到"));
        let stem = safe_session_filename(&session_id);
        let json_path = directory.join(format!("{stem}.json"));
        let markdown_path = directory.join(format!("{stem}.md"));
        assert!(json_path.is_file());
        assert!(markdown_path.is_file());
        let document: Value =
            serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
        assert_eq!(document["session"]["sessionId"], session_id);
        assert_eq!(document["version"], 1);
        assert!(document["events"].as_array().unwrap().len() >= 4);
        assert!(fs::read_to_string(&markdown_path).unwrap().contains("晴天"));
        let _ = fs::remove_dir_all(&directory);
        drop(runtime);
    }

    #[test]
    fn export_filename_strips_path_traversal_characters() {
        assert_eq!(safe_session_filename("../../evil id"), "evil_id");
        assert_eq!(safe_session_filename("..\\..\\x"), "x");
        assert_eq!(safe_session_filename("  "), "session");
        assert_eq!(
            safe_session_filename("2026-12-29_190000"),
            "2026-12-29_190000"
        );
    }
}

#[cfg(test)]
mod lyrics_http_tests {
    use super::*;
    use crate::lyrics::{LyricsImportInput, LyricsPreviewMode};
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Mutex as StdMutex,
        },
        thread::JoinHandle,
        time::Duration,
    };
    use zhouzhou_application::CoreRuntime;
    use zhouzhou_domain::SongLibrary;

    #[derive(Clone, Debug)]
    struct RecordedRequest {
        method: String,
        path: String,
        body: String,
    }

    #[derive(Default)]
    struct ServerState {
        requests: Vec<RecordedRequest>,
        session_id: String,
        current: Option<(String, Option<String>, String)>,
        query_delay: Duration,
        config_delay: Duration,
    }

    struct TestLyricsServer {
        base_url: String,
        state: Arc<StdMutex<ServerState>>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl TestLyricsServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let state = Arc::new(StdMutex::new(ServerState::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let shared_state = Arc::clone(&state);
            let stopping = Arc::clone(&stop);
            let handle = std::thread::spawn(move || {
                while !stopping.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            if let Some(request) = read_request(&mut stream) {
                                let (status, body) = {
                                    let guard = shared_state.lock().unwrap();
                                    respond(&request, &guard)
                                };
                                let delay = {
                                    let guard = shared_state.lock().unwrap();
                                    if request.path.starts_with("/lyrics/current") {
                                        guard.query_delay
                                    } else if request.path == "/lyrics/config" {
                                        guard.config_delay
                                    } else {
                                        Duration::ZERO
                                    }
                                };
                                if !delay.is_zero() {
                                    std::thread::sleep(delay);
                                }
                                let _ = write_response(&mut stream, status, &body);
                                shared_state.lock().unwrap().requests.push(request);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base_url: format!("http://{address}"),
                state,
                stop,
                handle: Some(handle),
            }
        }

        fn set_current(&self, item_id: String, song_id: Option<String>, title: String) {
            self.state.lock().unwrap().current = Some((item_id, song_id, title));
        }

        fn set_session(&self, session_id: String) {
            self.state.lock().unwrap().session_id = session_id;
        }

        fn set_query_delay(&self, delay: Duration) {
            self.state.lock().unwrap().query_delay = delay;
        }

        fn paths(&self) -> Vec<String> {
            self.state
                .lock()
                .unwrap()
                .requests
                .iter()
                .map(|request| request.path.clone())
                .collect()
        }

        fn request(&self, method: &str, path: &str) -> Option<RecordedRequest> {
            self.state
                .lock()
                .unwrap()
                .requests
                .iter()
                .find(|request| request.method == method && request.path == path)
                .cloned()
        }
    }

    impl Drop for TestLyricsServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(self.base_url.trim_start_matches("http://"));
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                return None;
            }
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                break position + 4;
            }
            if buffer.len() > 128 * 1024 {
                return None;
            }
        };
        let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
        let mut request_line = head.split("\r\n").next()?.split_whitespace();
        let method = request_line.next()?.to_string();
        let path = request_line.next()?.to_string();
        let content_length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let mut body = buffer[header_end..].to_vec();
        while body.len() < content_length {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read]);
        }
        body.truncate(content_length);
        Some(RecordedRequest {
            method,
            path,
            body: String::from_utf8_lossy(&body).to_string(),
        })
    }

    fn write_response(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
        let reason = if status == 200 { "OK" } else { "Error" };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes())?;
        stream.flush()
    }

    fn current_response(state: &ServerState) -> String {
        let (item_id, song_id, title) = state.current.clone().unwrap_or_default();
        json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "bindingSaved": false,
            "metadataSaved": false,
            "song": {"sessionId": state.session_id, "itemId": item_id, "songId": song_id, "rawSongId": song_id, "title": title, "artist": "虚构歌手", "durationMs": 185000},
            "binding": {"status": "song_id", "sessionId": state.session_id, "rawSongId": song_id, "songId": song_id},
            "lyricsRevision": 1,
            "source": {"kind": "local-import", "provider": "local-import", "label": "本地导入（仅本机）", "authorization": "local-user-file"},
            "lookup": {
                "duration": {"durationMs": 185000, "source": "library", "status": "known"},
                "lyricsStatus": "found",
                "lyrics": {"provider": "local-import", "lines": [
                    {"startMs": 0, "endMs": 4000, "text": "原创测试 · 第一行"},
                    {"startMs": 4000, "endMs": 8000, "text": "只用于本地导入与预览"}
                ]}
            }
        })
        .to_string()
    }

    fn candidate_response(
        state: &ServerState,
        candidate: &str,
        item_id: &str,
        title: &str,
        raw_song_id: Option<&str>,
        resolved: bool,
    ) -> String {
        let (current_item_id, _, current_title) = state.current.clone().unwrap_or_default();
        let item_id = if item_id.is_empty() {
            current_item_id
        } else {
            item_id.to_string()
        };
        let title = if title.is_empty() {
            current_title
        } else {
            title.to_string()
        };
        json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "bindingSaved": resolved,
            "metadataSaved": resolved,
            "song": {"sessionId": state.session_id, "itemId": item_id, "songId": candidate, "rawSongId": raw_song_id, "title": title, "artist": "乙歌手", "durationMs": 200000},
            "binding": {
                "status": "selected_candidate",
                "sessionId": state.session_id,
                "rawSongId": raw_song_id,
                "songId": candidate,
                "inferred": true,
                "selectedCandidateSongId": candidate,
                "candidates": [
                    {"songId": "s1", "title": title, "artist": "甲歌手", "selected": false},
                    {"songId": candidate, "title": title, "artist": "乙歌手", "selected": true}
                ]
            },
            "lyricsRevision": 1,
            "source": {"kind": "provider", "provider": "amll-ttml-db", "label": "AMLL TTML DB（公共只读）", "authorization": "public-readonly"},
            "lookup": {
                "duration": {"durationMs": 200000, "source": "netease", "status": "known"},
                "lyricsStatus": "found",
                "lyrics": {"provider": "amll-ttml-db", "lines": [{"startMs": 0, "endMs": 4000, "text": "虚构候选歌词"}]}
            }
        })
        .to_string()
    }

    fn respond(request: &RecordedRequest, state: &ServerState) -> (u16, String) {
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/lyrics/config") => (
                200,
                json!({
                    "version": 1,
                    "defaultPreset": "amll_like",
                    "presets": [
                        {"id": "amll_like", "label": "AMLL 聚焦", "description": "A", "variables": {"--ly-accent": "#8ec5ff"}},
                        {"id": "ktv_glow", "label": "KTV 扫光", "description": "B", "variables": {"--ly-accent": "#39e6ff"}}
                    ]
                })
                .to_string(),
            ),
            ("GET", "/lyrics/sources") => (
                200,
                json!({
                    "ok": true,
                    "loginSupported": false,
                    "qrSupported": false,
                    "authNote": "没有第三方账号登录或扫码授权能力",
                    "sources": [
                        {"id": "local-import", "label": "本地 LRC / 文本", "detail": "仅保存在本机", "kind": "user-provided", "authorization": "local-user-file", "loginSupported": false, "qrSupported": false, "enabled": true}
                    ]
                })
                .to_string(),
            ),
            ("GET", "/lyrics/preview?mode=fixture") => (
                200,
                json!({
                    "ok": true,
                    "fixture": true,
                    "preview": true,
                    "previewMode": "fixture",
                    "song": {"itemId": "preview-fixture", "title": "原创测试歌词", "artist": "虚构", "durationMs": 16000},
                    "source": {"kind": "fixture", "provider": "test-fixture", "label": "原创测试歌词（仅预览）", "authorization": "fixture-only"},
                    "lookup": {
                        "duration": {"durationMs": 16000, "source": "fixture", "status": "known"},
                        "lyricsStatus": "found",
                        "lyrics": {"provider": "test-fixture", "lines": [{"startMs": 0, "endMs": 4000, "text": "原创测试 · 第一行"}]}
                    }
                })
                .to_string(),
            ),
            ("GET", "/lyrics/preview?mode=empty") => (
                200,
                json!({
                    "ok": true,
                    "fixture": true,
                    "preview": true,
                    "previewMode": "empty",
                    "song": {"itemId": "preview-empty", "title": "无歌词空态预览", "artist": "预览", "durationMs": null},
                    "source": {"kind": "empty", "provider": "", "label": "无歌词空态（仅预览）", "authorization": "fixture-only"},
                    "lookup": {"duration": {"durationMs": null, "source": "unknown", "status": "unknown"}, "lyricsStatus": "not_found", "lyrics": null}
                })
                .to_string(),
            ),
            ("GET", "/lyrics/current?localOnly=1") | ("GET", "/lyrics/current") => {
                (200, current_response(state))
            }
            ("GET", path) if path.starts_with("/lyrics/current?candidateSongId=") => {
                let candidate = path
                    .split("candidateSongId=")
                    .nth(1)
                    .unwrap_or("s2");
                let (item_id, song_id, title) = state.current.clone().unwrap_or_default();
                (
                    200,
                    candidate_response(
                        state,
                        candidate,
                        &item_id,
                        &title,
                        song_id.as_deref(),
                        false,
                    ),
                )
            }
            ("POST", "/lyrics/current/resolve") => {
                let body: Value = serde_json::from_str(&request.body).unwrap_or_else(|_| json!({}));
                let candidate = body
                    .get("candidateSongId")
                    .and_then(Value::as_str)
                    .unwrap_or("s2");
                (200, candidate_response(
                    state,
                    candidate,
                    body.get("itemId").and_then(Value::as_str).unwrap_or(""),
                    body.get("title").and_then(Value::as_str).unwrap_or(""),
                    body.get("songId").and_then(Value::as_str),
                    true,
                ))
            }
            ("POST", "/lyrics/import") => (
                200,
                json!({
                    "ok": true,
                    "imported": true,
                    "lineCount": 2,
                    "timed": true,
                    "filename": "测试.lrc",
                    "lyricsRevision": 2,
                    "source": {"kind": "local-import", "provider": "local-import", "label": "本地导入（仅本机）", "authorization": "local-user-file", "loginSupported": false, "qrSupported": false}
                })
                .to_string(),
            ),
            _ => (
                404,
                json!({"ok": false, "error": "not_found", "message": "unknown path"}).to_string(),
            ),
        }
    }

    fn fake_picker() -> Result<Option<std::path::PathBuf>, String> {
        Ok(None)
    }

    fn singing_backend(
        server: &TestLyricsServer,
    ) -> (tokio::runtime::Runtime, ConsoleBackend, i64) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let now = 1_800_000_000_000i64;
        let library: SongLibrary = serde_json::from_value(json!({
            "songs": [{"id": "song-1", "title": "虚构曲", "durationSec": 185}]
        }))
        .unwrap();
        let core = CoreRuntime::fresh(json!({"acceptRequests": true}), library, now);
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone())
                .with_lyrics(server.base_url.clone(), fake_picker);
        backend.start_stream(now).unwrap();
        backend.add_song("虚构曲", now + 1).unwrap();
        backend.press_hotkey("F1", None, now + 2).unwrap();
        let session_id = backend.snapshot_at(now + 3).unwrap().session_id;
        server.set_session(session_id);
        (runtime, backend, now)
    }

    #[test]
    fn backend_calls_real_local_lyrics_http_endpoints_with_identity() {
        let server = TestLyricsServer::start();
        let (_runtime, backend, now) = singing_backend(&server);
        let current = backend.snapshot_at(now + 3).unwrap().current.unwrap();
        assert_eq!(current.song_id.as_deref(), Some("song-1"));
        assert_eq!(current.title, "虚构曲");
        server.set_current(
            current.id.clone(),
            current.song_id.clone(),
            current.title.clone(),
        );

        let catalog = backend.lyrics_catalog().unwrap();
        assert_eq!(catalog.presets.default_preset, "amll_like");
        assert_eq!(catalog.presets.presets.len(), 2);
        assert!(!catalog.sources.login_supported);
        assert!(!catalog.sources.qr_supported);
        assert_eq!(catalog.sources.sources.len(), 1);
        assert!(server.paths().contains(&"/lyrics/config".to_string()));
        assert!(server.paths().contains(&"/lyrics/sources".to_string()));

        let fixture = backend
            .lyrics_panel(LyricsPreviewMode::Fixture, false, now + 4)
            .unwrap();
        assert!(fixture.snapshot.fixture);
        assert_eq!(fixture.snapshot.lines.len(), 1);
        assert!(server
            .paths()
            .contains(&"/lyrics/preview?mode=fixture".to_string()));

        let empty = backend
            .lyrics_panel(LyricsPreviewMode::Empty, false, now + 5)
            .unwrap();
        assert!(empty.snapshot.is_empty_preview());
        assert!(empty.snapshot.lines.is_empty());
        assert!(server
            .paths()
            .contains(&"/lyrics/preview?mode=empty".to_string()));

        let local = backend
            .lyrics_panel(LyricsPreviewMode::Current, true, now + 6)
            .unwrap();
        assert_eq!(local.snapshot.source.kind, "local-import");
        assert_eq!(local.snapshot.lines.len(), 2);
        assert!(server
            .paths()
            .contains(&"/lyrics/current?localOnly=1".to_string()));

        let full = backend
            .lyrics_panel(LyricsPreviewMode::Current, false, now + 7)
            .unwrap();
        assert_eq!(full.snapshot.source.kind, "local-import");
        assert!(server.paths().contains(&"/lyrics/current".to_string()));

        let receipt = backend
            .import_lyrics(
                LyricsImportInput {
                    session_id: String::new(),
                    item_id: String::new(),
                    song_id: None,
                    title: String::new(),
                    artist: None,
                    text: "[00:00.00]原创测试".into(),
                    filename: Some("测试.lrc".into()),
                },
                now + 8,
            )
            .unwrap();
        assert_eq!(receipt.line_count, 2);
        let import_request = server.request("POST", "/lyrics/import").unwrap();
        let body: Value = serde_json::from_str(&import_request.body).unwrap();
        assert_eq!(body["itemId"], current.id);
        assert_eq!(
            body["sessionId"],
            backend.snapshot_at(now + 8).unwrap().session_id
        );
        assert_eq!(body["songId"], "song-1");
        assert_eq!(body["title"], "虚构曲");
        assert_eq!(body["filename"], "测试.lrc");
        assert_eq!(body["text"], "[00:00.00]原创测试");
    }

    #[test]
    fn backend_reports_unavailable_service_and_rejects_stale_current_identity() {
        let closed = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap()
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let core = CoreRuntime::fresh(json!({}), SongLibrary::default(), 1_000);
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone())
                .with_lyrics(format!("http://{closed}"), fake_picker);
        let error = backend.lyrics_catalog().unwrap_err();
        assert_eq!(error.code, "lyrics-service-unavailable");
        let panel_error = backend
            .lyrics_panel(LyricsPreviewMode::Fixture, false, 1_100)
            .unwrap_err();
        assert_eq!(panel_error.code, "lyrics-service-unavailable");

        let server = TestLyricsServer::start();
        let (_singing_runtime, singing, now) = singing_backend(&server);
        server.set_current(
            "other-item".into(),
            Some("other-song".into()),
            "另一首".into(),
        );
        let stale = singing
            .lyrics_panel(LyricsPreviewMode::Current, true, now + 10)
            .unwrap_err();
        assert_eq!(stale.code, "stale_current");
    }

    #[test]
    fn backend_caches_catalog_and_uses_separate_query_timeout() {
        let server = TestLyricsServer::start();
        let (_runtime, mut backend, now) = singing_backend(&server);
        let current = backend.snapshot_at(now + 3).unwrap().current.unwrap();
        server.set_current(
            current.id.clone(),
            current.song_id.clone(),
            current.title.clone(),
        );
        backend.lyrics_catalog().unwrap();
        backend
            .lyrics_panel(LyricsPreviewMode::Fixture, false, now + 4)
            .unwrap();
        backend
            .lyrics_panel(LyricsPreviewMode::Current, true, now + 5)
            .unwrap();
        let config_calls = server
            .paths()
            .iter()
            .filter(|path| path.as_str() == "/lyrics/config")
            .count();
        assert_eq!(
            config_calls, 1,
            "static catalog should be fetched once and reused by panels"
        );

        server.set_query_delay(Duration::from_millis(350));
        backend.lyrics_query_timeout = Duration::from_millis(120);
        let timeout = backend
            .lyrics_panel(LyricsPreviewMode::Current, false, now + 6)
            .unwrap_err();
        assert_eq!(timeout.code, "lyrics-request-timeout");
        assert!(timeout.message.contains("超时"), "{}", timeout.message);
        assert!(
            !timeout.message.contains("未连接本地歌词服务"),
            "slow provider query must not be misreported as an unreachable local service"
        );
    }

    #[test]
    fn backend_waits_for_six_second_provider_response() {
        let server = TestLyricsServer::start();
        let (_runtime, backend, now) = singing_backend(&server);
        let current = backend.snapshot_at(now + 3).unwrap().current.unwrap();
        server.set_current(
            current.id.clone(),
            current.song_id.clone(),
            current.title.clone(),
        );
        server.set_query_delay(Duration::from_secs(6));
        let started = std::time::Instant::now();
        let panel = backend
            .lyrics_panel(LyricsPreviewMode::Current, false, now + 4)
            .expect("a 6s provider response must fit inside the query operation budget");
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_secs(6),
            "mock server should have delayed the response; elapsed {elapsed:?}"
        );
        assert_eq!(panel.snapshot.source.kind, "local-import");
    }

    #[test]
    fn backend_candidate_panel_is_read_only_and_resolve_is_explicit() {
        let server = TestLyricsServer::start();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let now = 1_800_000_000_000i64;
        let library: SongLibrary = serde_json::from_value(json!({
            "songs": [
                {"id": "s1", "title": "同名虚构曲", "artist": "甲歌手"},
                {"id": "s2", "title": "同名虚构曲", "artist": "乙歌手"}
            ]
        }))
        .unwrap();
        let core = CoreRuntime::fresh(json!({"acceptRequests": true}), library, now);
        let backend =
            ConsoleBackend::new(Arc::new(AsyncMutex::new(core)), runtime.handle().clone())
                .with_lyrics(server.base_url.clone(), fake_picker);
        backend.start_stream(now).unwrap();
        backend.add_song("同名虚构曲", now + 1).unwrap();
        backend.press_hotkey("F1", None, now + 2).unwrap();
        let snapshot = backend.snapshot_at(now + 3).unwrap();
        let session_id = snapshot.session_id.clone();
        server.set_session(session_id.clone());
        let current = snapshot.current.unwrap();
        assert_eq!(
            current.song_id, None,
            "ambiguous queue item has no stable songId"
        );
        server.set_current(current.id.clone(), None, current.title.clone());

        let panel = backend
            .lyrics_panel_for_candidate(LyricsPreviewMode::Current, false, Some("s2"), now + 4)
            .unwrap();
        assert_eq!(panel.snapshot.binding_status, "selected_candidate");
        assert_eq!(
            panel.snapshot.song.as_ref().unwrap().song_id.as_deref(),
            Some("s2")
        );
        assert!(!panel.snapshot.metadata_saved);
        let panel_request = server
            .state
            .lock()
            .unwrap()
            .requests
            .iter()
            .find(|request| request.path == "/lyrics/current?candidateSongId=s2")
            .cloned()
            .expect("candidate GET should carry candidateSongId");
        assert_eq!(panel_request.method, "GET");

        let resolve_request = LyricsResolveRequest {
            session_id: session_id.clone(),
            item_id: current.id.clone(),
            song_id: current.song_id.clone(),
            title: current.title.clone(),
            artist: current.artist.clone(),
            expected_revision: snapshot.revision,
            candidate_song_id: "s2".into(),
            idempotency_key: "candidate-fixture-s2".into(),
        };
        let resolved = backend
            .resolve_lyrics_candidate(&resolve_request, now + 5)
            .unwrap();
        assert!(resolved.metadata_saved);
        assert!(resolved.binding_saved);
        assert_eq!(resolved.binding_status, "selected_candidate");
        let resolve_request = server
            .request("POST", "/lyrics/current/resolve")
            .expect("explicit candidate resolve should POST");
        let body: Value = serde_json::from_str(&resolve_request.body).unwrap();
        assert_eq!(body["candidateSongId"], "s2");
        assert_eq!(body["itemId"], current.id);
        assert_eq!(body["sessionId"], session_id);
        assert_eq!(body["songId"], Value::Null);
        assert_eq!(body["title"], "同名虚构曲");
        assert_eq!(body["expectedRevision"], json!(snapshot.revision));
        assert_eq!(body["idempotencyKey"], "candidate-fixture-s2");
    }
}
