use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};

use serde_json::Value;

use crate::error::ConsoleError;

pub const MAX_LYRICS_FILE_BYTES: u64 = 256 * 1024;
pub const FIXTURE_IMPORT_TEXT: &str = "[ti:原创虚构测试歌词]\n[00:00.00]原创测试 · 第一行\n[00:04.00]只用于本地导入与预览\n[00:08.00]舟粥电台 · 虚构样本\n[00:12.00]不会访问任何外部来源\n";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LyricsPreviewMode {
    Current,
    #[default]
    Fixture,
    Empty,
}

impl LyricsPreviewMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Fixture => "fixture",
            Self::Empty => "empty",
        }
    }

    pub fn from_key(value: &str) -> Self {
        match value.trim() {
            "current" => Self::Current,
            "empty" => Self::Empty,
            _ => Self::Fixture,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricLineData {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub translation: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsSongInfo {
    pub session_id: String,
    pub item_id: String,
    pub song_id: Option<String>,
    pub raw_song_id: Option<String>,
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsCandidateData {
    pub song_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<u64>,
    pub selected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsAttemptData {
    pub stage: String,
    pub provider: String,
    pub status: String,
    pub detail: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsSourceMeta {
    pub kind: String,
    pub provider: String,
    pub label: String,
    pub authorization: String,
    pub login_supported: bool,
    pub qr_supported: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsSnapshot {
    pub fixture: bool,
    pub preview: bool,
    pub preview_mode: String,
    pub song: Option<LyricsSongInfo>,
    pub status: String,
    pub status_label: String,
    pub source: LyricsSourceMeta,
    pub duration_ms: Option<u64>,
    pub duration_source: String,
    pub duration_status: String,
    pub lines: Vec<LyricLineData>,
    pub has_timed_lines: bool,
    pub revision: u64,
    pub library_revision: u64,
    pub lyrics_revision: u64,
    pub binding_status: String,
    pub binding_inferred: bool,
    pub binding_writeback_blocked: Option<String>,
    pub candidates: Vec<LyricsCandidateData>,
    pub attempts: Vec<LyricsAttemptData>,
    pub attempt_summary: String,
    pub binding_saved: bool,
    pub metadata_saved: bool,
    pub metadata_warning: Option<String>,
}

impl LyricsSnapshot {
    pub fn duration_label(&self) -> String {
        match self.duration_ms {
            Some(duration_ms) if duration_ms > 0 => format!(
                "{}（{}）",
                crate::model::format_duration(duration_ms as i64),
                duration_source_label(&self.duration_source)
            ),
            _ => "时长未知（未使用 4:00 默认值）".to_string(),
        }
    }

    pub fn is_empty_preview(&self) -> bool {
        self.preview && self.source.kind == "empty"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsPresetData {
    pub id: String,
    pub label: String,
    pub description: String,
    pub accent_hex: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsConfigData {
    pub default_preset: String,
    pub presets: Vec<LyricsPresetData>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsSourceOption {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub kind: String,
    pub authorization: String,
    pub login_supported: bool,
    pub qr_supported: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsSourcesData {
    pub login_supported: bool,
    pub qr_supported: bool,
    pub auth_note: String,
    pub sources: Vec<LyricsSourceOption>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsPanelData {
    pub snapshot: LyricsSnapshot,
    pub presets: LyricsConfigData,
    pub sources: LyricsSourcesData,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsCatalogData {
    pub presets: LyricsConfigData,
    pub sources: LyricsSourcesData,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsImportInput {
    pub session_id: String,
    pub item_id: String,
    pub song_id: Option<String>,
    pub title: String,
    pub artist: Option<String>,
    pub text: String,
    pub filename: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsImportReceipt {
    pub line_count: usize,
    pub timed: bool,
    pub filename: Option<String>,
    pub lyrics_revision: u64,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsResolveRequest {
    pub session_id: String,
    pub item_id: String,
    pub song_id: Option<String>,
    pub title: String,
    pub artist: Option<String>,
    pub expected_revision: u64,
    pub candidate_song_id: String,
    pub idempotency_key: String,
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn optional_text(value: &Value, key: &str) -> Option<String> {
    let text = text_field(value, key);
    (!text.is_empty()).then_some(text)
}

pub fn duration_source_label(source: &str) -> &'static str {
    match source.trim() {
        "library" => "曲库真实时长",
        "netease" => "网易云曲目信息",
        "amll-ttml-db" | "amll-ttml" => "AMLL 曲目信息",
        "audio-clock" => "播放器时钟",
        "fixture" => "自制时长 fixture",
        "local-import" => "本地导入",
        _ => "真实时长",
    }
}

pub fn status_label(status: &str, fixture: bool, empty_preview: bool) -> &'static str {
    if fixture {
        return if empty_preview {
            "无歌词空态（仅预览）"
        } else {
            "原创测试歌词（仅预览）"
        };
    }
    match status {
        "found" => "已找到歌词",
        "not_found" => "未找到歌词",
        "timeout" => "查询超时（暂时失败，可重试）",
        "rate_limited" => "来源限流（暂时失败，可重试）",
        "unauthorized" => "来源需要授权（当前不支持登录/扫码）",
        "unavailable" => "来源暂时不可用（可重试）",
        "invalid" => "歌词格式无效",
        "no_current" => "当前没有歌曲",
        _ => "等待歌词",
    }
}

fn contextual_status_label(
    status: &str,
    fixture: bool,
    empty_preview: bool,
    source_kind: &str,
    binding_status: &str,
    attempts: &[LyricsAttemptData],
) -> String {
    if fixture {
        return status_label(status, true, empty_preview).to_string();
    }
    match source_kind {
        "local-miss" => return "本地未导入（未请求第三方来源）".to_string(),
        "ambiguous" => return "同名歌曲待选择（未查询来源）".to_string(),
        "binding-invalid" => return "歌曲绑定失效（未查询来源）".to_string(),
        "timeout" => return "查询超时（暂时失败，可重试）".to_string(),
        "rate-limited" => return "来源限流（暂时失败，可重试）".to_string(),
        "unauthorized" => return "来源需要授权（当前不支持登录/扫码）".to_string(),
        "unavailable" => return "来源暂时不可用（可重试）".to_string(),
        "not-found" => return "来源未收录（已查询）".to_string(),
        _ => {}
    }
    if status == "not_found" {
        if binding_status == "ambiguous" {
            return "同名歌曲待选择（未查询来源）".to_string();
        }
        if binding_status == "song_id_not_found" {
            return "歌曲绑定失效（未查询来源）".to_string();
        }
        if attempts.iter().any(|attempt| {
            attempt.provider == "local-import"
                && attempt
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("仅查询本地导入"))
        }) {
            return "本地未导入（未请求第三方来源）".to_string();
        }
        return "来源未收录（已查询）".to_string();
    }
    status_label(status, fixture, empty_preview).to_string()
}

fn parse_source(value: &Value, lookup: Option<&Value>) -> LyricsSourceMeta {
    let source = value.get("source").filter(|source| source.is_object());
    let document_provider = lookup
        .and_then(|lookup| lookup.pointer("/lyrics/provider"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let kind = source
        .map(|source| text_field(source, "kind"))
        .filter(|kind| !kind.is_empty())
        .unwrap_or_else(|| {
            if !document_provider.is_empty() {
                if document_provider == "local-import" {
                    "local-import".to_string()
                } else {
                    "provider".to_string()
                }
            } else {
                "none".to_string()
            }
        });
    let provider = source
        .map(|source| text_field(source, "provider"))
        .filter(|provider| !provider.is_empty())
        .unwrap_or(document_provider);
    let label = source
        .map(|source| text_field(source, "label"))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| match kind.as_str() {
            "local-import" => "本地导入（仅本机）".to_string(),
            "fixture" => "原创测试歌词（仅预览）".to_string(),
            "empty" => "无歌词空态（仅预览）".to_string(),
            "provider" if !provider.is_empty() => provider.clone(),
            "unavailable" => "歌词来源不可用".to_string(),
            _ => "未找到歌词".to_string(),
        });
    let authorization = source
        .map(|source| text_field(source, "authorization"))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "none".to_string());
    LyricsSourceMeta {
        kind,
        provider,
        label,
        authorization,
        login_supported: source
            .and_then(|source| source.get("loginSupported"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        qr_supported: source
            .and_then(|source| source.get("qrSupported"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

pub fn parse_lyrics_snapshot(value: &Value) -> Result<LyricsSnapshot, ConsoleError> {
    if !value.is_object() {
        return Err(ConsoleError::new(
            "lyrics-invalid-response",
            "歌词服务返回了无法识别的响应",
        ));
    }
    let lookup = value.get("lookup").filter(|lookup| lookup.is_object());
    let song_value = value.get("song").filter(|song| song.is_object());
    let mut song = song_value.map(|song| LyricsSongInfo {
        session_id: text_field(song, "sessionId"),
        item_id: text_field(song, "itemId"),
        song_id: optional_text(song, "songId"),
        raw_song_id: optional_text(song, "rawSongId"),
        title: text_field(song, "title"),
        artist: optional_text(song, "artist"),
        duration_ms: song
            .get("durationMs")
            .and_then(Value::as_u64)
            .filter(|duration| *duration > 0),
    });
    let source = parse_source(value, lookup);
    let binding_status = value
        .pointer("/binding/status")
        .and_then(Value::as_str)
        .unwrap_or("none")
        .to_string();
    let binding_inferred = value
        .pointer("/binding/inferred")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let binding_writeback_blocked = value
        .pointer("/binding/writebackBlockedReason")
        .and_then(Value::as_str)
        .map(str::to_string);
    let raw_song_id = value
        .pointer("/binding/rawSongId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| song.as_ref().and_then(|song| song.raw_song_id.clone()));
    if let (Some(raw_song_id), Some(song)) = (raw_song_id, song.as_mut()) {
        song.raw_song_id = Some(raw_song_id);
    }
    let candidates = value
        .pointer("/binding/candidates")
        .and_then(Value::as_array)
        .map(|candidates| {
            candidates
                .iter()
                .filter_map(|candidate| {
                    let song_id = text_field(candidate, "songId");
                    if song_id.is_empty() {
                        return None;
                    }
                    Some(LyricsCandidateData {
                        song_id,
                        title: text_field(candidate, "title"),
                        artist: optional_text(candidate, "artist"),
                        duration_ms: candidate
                            .get("durationMs")
                            .and_then(Value::as_u64)
                            .filter(|duration| *duration > 0),
                        selected: candidate
                            .get("selected")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let attempts = lookup
        .and_then(|lookup| lookup.get("attempts"))
        .and_then(Value::as_array)
        .map(|attempts| {
            attempts
                .iter()
                .map(|attempt| LyricsAttemptData {
                    stage: text_field(attempt, "stage"),
                    provider: text_field(attempt, "provider"),
                    status: text_field(attempt, "status"),
                    detail: optional_text(attempt, "detail"),
                    elapsed_ms: attempt
                        .get("elapsedMs")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let attempt_summary = {
        let parts = attempts
            .iter()
            .map(|attempt| {
                let label = if attempt.provider.is_empty() {
                    attempt.stage.clone()
                } else {
                    attempt.provider.clone()
                };
                match attempt.detail.as_deref() {
                    Some(detail) if !detail.is_empty() => {
                        format!("{label}: {}（{detail}）", attempt.status)
                    }
                    _ => format!("{label}: {}", attempt.status),
                }
            })
            .collect::<Vec<_>>();
        let mut summary = parts.join("；");
        if summary.chars().count() > 480 {
            summary = summary.chars().take(480).collect::<String>();
            summary.push('…');
        }
        summary
    };
    let fixture = value
        .get("fixture")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let preview = value
        .get("preview")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let preview_mode = text_field(value, "previewMode");
    let empty_preview = preview && source.kind == "empty";
    let raw_status = lookup
        .and_then(|lookup| lookup.get("lyricsStatus"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            if lookup.is_none() {
                "no_current"
            } else if lookup
                .and_then(|lookup| lookup.get("lyrics"))
                .is_some_and(Value::is_object)
            {
                "found"
            } else {
                "not_found"
            }
        })
        .to_string();
    let status = if empty_preview && raw_status == "not_found" {
        "not_found".to_string()
    } else {
        raw_status
    };
    let status_label = contextual_status_label(
        &status,
        fixture,
        empty_preview,
        &source.kind,
        &binding_status,
        &attempts,
    );
    let duration = lookup.and_then(|lookup| lookup.get("duration"));
    let duration_ms = duration
        .and_then(|duration| duration.get("durationMs"))
        .and_then(Value::as_u64)
        .filter(|duration| *duration > 0);
    let duration_source = duration
        .and_then(|duration| duration.get("source"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let duration_status = duration
        .and_then(|duration| duration.get("status"))
        .and_then(Value::as_str)
        .unwrap_or(if duration_ms.is_some() {
            "known"
        } else {
            "unknown"
        })
        .to_string();
    let lines = lookup
        .and_then(|lookup| lookup.pointer("/lyrics/lines"))
        .and_then(Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .take(4000)
                .filter_map(|line| {
                    let text = text_field(line, "text");
                    let translation = text_field(line, "translation");
                    if text.is_empty() && translation.is_empty() {
                        return None;
                    }
                    Some(LyricLineData {
                        start_ms: line.get("startMs").and_then(Value::as_u64).unwrap_or(0),
                        end_ms: line.get("endMs").and_then(Value::as_u64).unwrap_or(0),
                        text,
                        translation,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let has_timed_lines = lines
        .iter()
        .any(|line| line.end_ms > line.start_ms || line.start_ms > 0);
    Ok(LyricsSnapshot {
        fixture,
        preview,
        preview_mode,
        song,
        status: status.clone(),
        status_label,
        source,
        duration_ms,
        duration_source,
        duration_status,
        lines,
        has_timed_lines,
        revision: value.get("revision").and_then(Value::as_u64).unwrap_or(0),
        library_revision: value
            .get("libraryRevision")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        lyrics_revision: value
            .get("lyricsRevision")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        binding_status,
        binding_inferred,
        binding_writeback_blocked,
        candidates,
        attempts,
        attempt_summary,
        binding_saved: value
            .get("bindingSaved")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        metadata_saved: value
            .get("metadataSaved")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        metadata_warning: optional_text(value, "metadataWarning"),
    })
}

fn valid_preset_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
}

pub fn parse_lyrics_config(value: &Value) -> Result<LyricsConfigData, ConsoleError> {
    let presets = value
        .get("presets")
        .and_then(Value::as_array)
        .ok_or_else(|| ConsoleError::new("lyrics-invalid-config", "歌词配置缺少预设列表"))?
        .iter()
        .filter_map(|preset| {
            let id = text_field(preset, "id");
            if !valid_preset_id(&id) {
                return None;
            }
            let label = text_field(preset, "label");
            let description = text_field(preset, "description");
            let accent_hex = preset
                .pointer("/variables/--ly-accent")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|accent| {
                    accent.starts_with('#')
                        && matches!(accent.len(), 4 | 7)
                        && accent[1..]
                            .chars()
                            .all(|character| character.is_ascii_hexdigit())
                })
                .unwrap_or("#8ec5ff")
                .to_string();
            Some(LyricsPresetData {
                id,
                label: if label.is_empty() {
                    "未命名预设".to_string()
                } else {
                    label
                },
                description,
                accent_hex,
            })
        })
        .collect::<Vec<_>>();
    if presets.is_empty() {
        return Err(ConsoleError::new(
            "lyrics-invalid-config",
            "歌词配置没有可用预设",
        ));
    }
    let requested_default = text_field(value, "defaultPreset");
    let default_preset = presets
        .iter()
        .find(|preset| preset.id == requested_default)
        .map(|preset| preset.id.clone())
        .unwrap_or_else(|| presets[0].id.clone());
    Ok(LyricsConfigData {
        default_preset,
        presets,
    })
}

pub fn parse_lyrics_sources(value: &Value) -> Result<LyricsSourcesData, ConsoleError> {
    let sources = value
        .get("sources")
        .and_then(Value::as_array)
        .ok_or_else(|| ConsoleError::new("lyrics-invalid-sources", "歌词来源接口缺少 sources"))?
        .iter()
        .filter_map(|source| {
            let id = text_field(source, "id");
            let label = text_field(source, "label");
            if id.is_empty() || label.is_empty() {
                return None;
            }
            Some(LyricsSourceOption {
                id,
                label,
                detail: text_field(source, "detail"),
                kind: text_field(source, "kind"),
                authorization: text_field(source, "authorization"),
                login_supported: source
                    .get("loginSupported")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                qr_supported: source
                    .get("qrSupported")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                enabled: source
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            })
        })
        .collect::<Vec<_>>();
    Ok(LyricsSourcesData {
        login_supported: value
            .get("loginSupported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        qr_supported: value
            .get("qrSupported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        auth_note: text_field(value, "authNote"),
        sources,
    })
}

pub fn parse_lyrics_import_receipt(value: &Value) -> Result<LyricsImportReceipt, ConsoleError> {
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(ConsoleError::new(
            "lyrics-import-failed",
            value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("歌词导入失败"),
        ));
    }
    let line_count = value.get("lineCount").and_then(Value::as_u64).unwrap_or(0) as usize;
    let timed = value.get("timed").and_then(Value::as_bool).unwrap_or(false);
    let filename = optional_text(value, "filename");
    let lyrics_revision = value
        .get("lyricsRevision")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let message = format!(
        "已导入 {line_count} 行{}到当前歌曲{}",
        if timed {
            " LRC 歌词"
        } else {
            "纯文本歌词"
        },
        filename
            .as_deref()
            .map(|name| format!("（{name}）"))
            .unwrap_or_default()
    );
    Ok(LyricsImportReceipt {
        line_count,
        timed,
        filename,
        lyrics_revision,
        message,
    })
}

pub fn lyrics_preset_url(base: &str, preset: &str) -> Result<String, ConsoleError> {
    let base = base.trim().trim_end_matches('/');
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return Err(ConsoleError::new(
            "lyrics-invalid-url",
            "歌词叠层地址必须为本地 HTTP 地址",
        ));
    }
    if !valid_preset_id(preset) {
        return Err(ConsoleError::new(
            "lyrics-invalid-preset",
            "歌词预设标识无效",
        ));
    }
    let separator = if base.contains('?') { '&' } else { '?' };
    Ok(format!("{base}{separator}preset={preset}"))
}

pub fn read_lyrics_text_file(path: &Path) -> Result<(String, String), String> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "lrc" | "txt" | "text") {
        return Err("请选择 .lrc、.txt 或 .text 歌词文件".into());
    }
    let metadata = fs::metadata(path).map_err(|error| format!("无法读取歌词文件：{error}"))?;
    if !metadata.is_file() {
        return Err("所选路径不是普通文件".into());
    }
    if metadata.len() > MAX_LYRICS_FILE_BYTES {
        return Err("歌词文件超过 256 KB 上限".into());
    }
    let file = File::open(path).map_err(|error| format!("无法打开歌词文件：{error}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_LYRICS_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("歌词文件读取失败：{error}"))?;
    if bytes.len() as u64 > MAX_LYRICS_FILE_BYTES {
        return Err("歌词文件超过 256 KB 上限".into());
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(0..3);
    }
    if bytes.contains(&0) {
        return Err("歌词文件不是有效的 UTF-8 文本".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "歌词文件不是有效的 UTF-8 文本".to_string())?;
    if text.trim().is_empty() {
        return Err("歌词文件内容为空".into());
    }
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("lyrics")
        .to_string();
    Ok((filename, text))
}

pub fn snapshot_matches_current(
    snapshot: &LyricsSnapshot,
    current_session_id: &str,
    current_item_id: &str,
    current_song_id: Option<&str>,
    current_title: &str,
) -> bool {
    if snapshot.fixture || snapshot.preview {
        return false;
    }
    if current_item_id.trim().is_empty() {
        return snapshot.song.is_none();
    }
    let Some(song) = snapshot.song.as_ref() else {
        return false;
    };
    if !current_session_id.trim().is_empty() && song.session_id != current_session_id.trim() {
        return false;
    }
    if song.item_id != current_item_id {
        return false;
    }
    match (song.raw_song_id.as_deref(), current_song_id) {
        (Some(response_raw), Some(current_raw)) if response_raw != current_raw => return false,
        (Some(_), None) => return false,
        (None, Some(_)) => return false,
        _ => {}
    }
    if let (Some(current_raw), Some(response_song)) = (current_song_id, song.song_id.as_deref()) {
        if current_raw != response_song {
            return false;
        }
    }
    song.title.trim().is_empty()
        || current_title.trim().is_empty()
        || song.title.trim() == current_title.trim()
}

pub fn snapshot_matches_resolve_target(
    snapshot: &LyricsSnapshot,
    request: &LyricsResolveRequest,
) -> bool {
    if snapshot.fixture || snapshot.preview {
        return false;
    }
    let Some(song) = snapshot.song.as_ref() else {
        return false;
    };
    if song.session_id != request.session_id || song.item_id != request.item_id {
        return false;
    }
    if let Some(raw_song_id) = request.song_id.as_deref() {
        let raw_matches = song.raw_song_id.as_deref() == Some(raw_song_id)
            || song.song_id.as_deref() == Some(raw_song_id);
        if !raw_matches {
            return false;
        }
    }
    song.song_id.as_deref() == Some(request.candidate_song_id.as_str())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_current_provider_and_local_responses_with_unknown_duration() {
        let provider = parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {"itemId": "q1", "songId": "s1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": null},
            "source": {"kind": "provider", "provider": "amll-ttml-db", "label": "AMLL TTML DB（公共只读）", "authorization": "public-readonly", "loginSupported": false, "qrSupported": false},
            "binding": {"status": "song_id"},
            "lookup": {
                "duration": {"durationMs": null, "source": "unknown", "status": "unknown", "fallback": false},
                "lyricsStatus": "found",
                "lyrics": {"provider": "amll-ttml-db", "lines": [{"startMs": 1000, "endMs": 2000, "text": "虚构歌词"}]}
            }
        }))
        .unwrap();
        assert_eq!(provider.source.kind, "provider");
        assert_eq!(provider.status_label, "已找到歌词");
        assert_eq!(provider.duration_ms, None);
        assert_eq!(provider.duration_status, "unknown");
        assert_eq!(provider.duration_label(), "时长未知（未使用 4:00 默认值）");
        assert!(provider.has_timed_lines);

        let local = parse_lyrics_snapshot(&json!({
            "ok": true,
            "song": {"itemId": "q1", "songId": "s1", "title": "虚构曲"},
            "source": {"kind": "local-import", "provider": "local-import", "label": "本地导入（仅本机）", "authorization": "local-user-file"},
            "lookup": {
                "duration": {"durationMs": 185000, "source": "library", "status": "known", "fallback": false},
                "lyricsStatus": "found",
                "lyrics": {"provider": "local-import", "lines": [{"startMs": 0, "endMs": 0, "text": "第一行"}, {"startMs": 0, "endMs": 0, "text": "第二行"}]}
            }
        }))
        .unwrap();
        assert_eq!(local.source.kind, "local-import");
        assert_eq!(local.duration_label(), "03:05（曲库真实时长）");
        assert!(!local.has_timed_lines);
    }

    #[test]
    fn parses_real_presets_and_builds_preset_urls() {
        let config = parse_lyrics_config(&json!({
            "version": 1,
            "defaultPreset": "amll_like",
            "presets": [
                {"id": "amll_like", "label": "AMLL 聚焦", "description": "A", "variables": {"--ly-accent": "#8ec5ff"}},
                {"id": "ktv_glow", "label": "KTV 扫光", "description": "B", "variables": {"--ly-accent": "#39e6ff"}}
            ]
        }))
        .unwrap();
        assert_eq!(config.default_preset, "amll_like");
        assert_eq!(config.presets.len(), 2);
        assert_eq!(config.presets[1].accent_hex, "#39e6ff");
        assert_eq!(
            lyrics_preset_url("http://127.0.0.1:8899/lyrics-overlay", "ktv_glow").unwrap(),
            "http://127.0.0.1:8899/lyrics-overlay?preset=ktv_glow"
        );
        assert!(lyrics_preset_url("http://127.0.0.1:8899/lyrics-overlay", "../x").is_err());
    }

    #[test]
    fn current_identity_check_rejects_stale_and_different_song() {
        let snapshot = parse_lyrics_snapshot(&json!({
            "song": {"itemId": "q1", "songId": "s1", "rawSongId": "s1", "title": "虚构曲"},
            "source": {"kind": "local-import"},
            "lookup": {"lyricsStatus": "found", "lyrics": {"provider": "local-import", "lines": [{"text": "x"}]}}
        }))
        .unwrap();
        assert!(snapshot_matches_current(
            &snapshot,
            "",
            "q1",
            Some("s1"),
            "虚构曲"
        ));
        assert!(!snapshot_matches_current(
            &snapshot,
            "",
            "q2",
            Some("s1"),
            "虚构曲"
        ));
        assert!(!snapshot_matches_current(
            &snapshot,
            "",
            "q1",
            Some("s2"),
            "虚构曲"
        ));
        assert!(!snapshot_matches_current(
            &snapshot,
            "",
            "q1",
            Some("s1"),
            "另一首"
        ));
        assert!(!snapshot_matches_current(&snapshot, "", "", None, ""));

        let no_song_id = parse_lyrics_snapshot(&json!({
            "song": {"itemId": "q1", "title": "虚构曲"},
            "source": {"kind": "provider"},
            "lookup": {"lyricsStatus": "found", "lyrics": {"provider": "amll-ttml-db", "lines": [{"text": "x"}]}}
        }))
        .unwrap();
        assert!(!snapshot_matches_current(
            &no_song_id,
            "",
            "q1",
            Some("s1"),
            "虚构曲"
        ));
        assert!(snapshot_matches_current(
            &no_song_id,
            "",
            "q1",
            None,
            "虚构曲"
        ));

        let no_song = parse_lyrics_snapshot(&json!({
            "song": null,
            "source": {"kind": "none"},
            "lookup": {"lyricsStatus": "no_current"}
        }))
        .unwrap();
        assert!(snapshot_matches_current(&no_song, "", "", None, ""));
    }

    #[test]
    fn current_identity_allows_one_way_title_artist_completion_and_rejects_fixture_or_conflict() {
        let inferred = parse_lyrics_snapshot(&json!({
            "fixture": false,
            "preview": false,
            "song": {"itemId": "q1", "songId": "library-1", "rawSongId": null, "title": "虚构曲"},
            "source": {"kind": "local-import"},
            "binding": {"status": "title_artist", "songId": "library-1", "rawSongId": null, "inferred": true},
            "lookup": {"lyricsStatus": "found", "lyrics": {"provider": "local-import", "lines": [{"text": "虚构歌词"}]}}
        }))
        .unwrap();
        assert!(
            snapshot_matches_current(&inferred, "", "q1", None, "虚构曲"),
            "a unique library candidate may complete a missing raw queue songId for the same item"
        );
        assert!(!snapshot_matches_current(
            &inferred,
            "",
            "q1",
            Some("explicit-other"),
            "虚构曲"
        ));
        assert!(!snapshot_matches_current(
            &inferred,
            "",
            "q2",
            None,
            "虚构曲"
        ));

        let explicit_conflict = parse_lyrics_snapshot(&json!({
            "song": {"itemId": "q1", "songId": "library-1", "rawSongId": "library-1", "title": "虚构曲"},
            "source": {"kind": "provider"},
            "binding": {"status": "song_id", "rawSongId": "library-1"},
            "lookup": {"lyricsStatus": "found", "lyrics": {"provider": "amll-ttml-db", "lines": [{"text": "x"}]}}
        }))
        .unwrap();
        assert!(!snapshot_matches_current(
            &explicit_conflict,
            "",
            "q1",
            Some("library-2"),
            "虚构曲"
        ));

        let fixture = parse_lyrics_snapshot(&json!({
            "fixture": true,
            "preview": true,
            "previewMode": "fixture",
            "song": {"itemId": "preview-fixture", "title": "原创测试歌词"},
            "source": {"kind": "fixture"},
            "lookup": {"lyricsStatus": "found", "lyrics": {"provider": "test-fixture", "lines": [{"text": "原创"}]}}
        }))
        .unwrap();
        assert!(
            !snapshot_matches_current(&fixture, "", "preview-fixture", None, "原创测试歌词"),
            "fixture responses must never pass the current-song identity check"
        );
    }

    #[test]
    fn parses_failure_statuses_candidates_and_attempt_summary() {
        let ambiguous = parse_lyrics_snapshot(&json!({
            "fixture": false,
            "preview": false,
            "song": {"itemId": "q1", "songId": null, "rawSongId": null, "title": "同名虚构曲"},
            "source": {"kind": "ambiguous", "label": "同名歌曲待选择（未查询来源）"},
            "binding": {
                "status": "ambiguous",
                "writebackBlockedReason": "ambiguous-song-binding",
                "candidates": [
                    {"songId": "s1", "title": "同名虚构曲", "artist": "甲歌手", "durationMs": 120000, "selected": false},
                    {"songId": "s2", "title": "同名虚构曲", "artist": "乙歌手", "durationMs": null, "selected": true}
                ]
            },
            "lookup": {
                "lyricsStatus": "not_found",
                "attempts": [{"stage": "query", "provider": "library-binding", "status": "not_found", "detail": "ambiguous-song-binding", "elapsedMs": 0}]
            }
        }))
        .unwrap();
        assert_eq!(ambiguous.status_label, "同名歌曲待选择（未查询来源）");
        assert_eq!(ambiguous.binding_status, "ambiguous");
        assert_eq!(ambiguous.candidates.len(), 2);
        assert_eq!(ambiguous.candidates[0].song_id, "s1");
        assert!(ambiguous.candidates[1].selected);
        assert_eq!(
            ambiguous.binding_writeback_blocked.as_deref(),
            Some("ambiguous-song-binding")
        );
        assert!(ambiguous.attempt_summary.contains("library-binding"));

        let timeout = parse_lyrics_snapshot(&json!({
            "fixture": false,
            "preview": false,
            "song": {"itemId": "q1", "title": "超时虚构曲"},
            "source": {"kind": "timeout", "label": "查询超时（暂时失败，可重试）"},
            "binding": {"status": "title_artist"},
            "lookup": {"lyricsStatus": "timeout", "attempts": [{"stage": "lyrics", "provider": "netease-lrc", "status": "timeout", "detail": "请求超时", "elapsedMs": 9000}]}
        }))
        .unwrap();
        assert_eq!(timeout.status_label, "查询超时（暂时失败，可重试）");
        assert!(timeout.attempt_summary.contains("netease-lrc: timeout"));

        let unauthorized = parse_lyrics_snapshot(&json!({
            "fixture": false,
            "preview": false,
            "song": {"itemId": "q1", "title": "授权虚构曲"},
            "source": {"kind": "unauthorized", "label": "来源需要授权（当前不支持登录/扫码）"},
            "binding": {"status": "title_artist"},
            "lookup": {"lyricsStatus": "unauthorized", "attempts": [{"stage": "lyrics", "provider": "netease-lrc", "status": "unauthorized", "detail": "需要授权（HTTP 401）"}]}
        }))
        .unwrap();
        assert_eq!(
            unauthorized.status_label,
            "来源需要授权（当前不支持登录/扫码）"
        );
    }

    #[test]
    fn preview_mode_round_trips_and_defaults_to_fixture() {
        assert_eq!(LyricsPreviewMode::default(), LyricsPreviewMode::Fixture);
        for mode in [
            LyricsPreviewMode::Current,
            LyricsPreviewMode::Fixture,
            LyricsPreviewMode::Empty,
        ] {
            assert_eq!(LyricsPreviewMode::from_key(mode.as_str()), mode);
        }
        assert_eq!(
            LyricsPreviewMode::from_key("unexpected"),
            LyricsPreviewMode::Fixture
        );
    }

    #[test]
    fn lyrics_file_reader_accepts_lrc_and_rejects_other_extensions_and_oversize() {
        let dir = std::env::temp_dir().join(format!("zhouzhou-lyrics-read-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let lrc = dir.join("a.lrc");
        fs::write(&lrc, "\u{feff}[00:01.00]原创测试\n").unwrap();
        let (name, text) = read_lyrics_text_file(&lrc).unwrap();
        assert_eq!(name, "a.lrc");
        assert_eq!(text, "[00:01.00]原创测试\n");

        let txt = dir.join("b.txt");
        fs::write(&txt, "纯文本歌词\n第二行\n").unwrap();
        assert!(read_lyrics_text_file(&txt).is_ok());

        let other = dir.join("c.exe");
        fs::write(&other, "MZ").unwrap();
        assert!(read_lyrics_text_file(&other).is_err());

        let big = dir.join("big.lrc");
        fs::write(&big, vec![b'a'; (MAX_LYRICS_FILE_BYTES + 1) as usize]).unwrap();
        assert!(read_lyrics_text_file(&big).is_err());

        let empty = dir.join("empty.lrc");
        fs::write(&empty, "   \n").unwrap();
        assert!(read_lyrics_text_file(&empty).is_err());

        let binary = dir.join("bin.lrc");
        fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_lyrics_text_file(&binary).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
