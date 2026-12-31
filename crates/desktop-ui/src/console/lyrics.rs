//! Native console integration for the lyrics overlay (`/lyrics-overlay`).
//!
//! Automatic UI updates never reach the external lyrics provider: they only
//! touch local endpoints (`/lyrics/config`, `/lyrics/sources`,
//! `/lyrics/preview`, `/lyrics/current?localOnly=1`). The only paths that may
//! query `/lyrics/current` with provider fallback are explicit user clicks on
//! 「刷新歌词状态」/「查询当前歌曲歌词」.
use super::{
    generated::{LyricPresetRow, LyricRow, OverlayDraft},
    set_notice, ConsoleWindow,
};
use crate::{
    backend::unix_time_ms,
    bridge::ConsoleBridge,
    error::ConsoleError,
    lyrics::{
        lyrics_preset_url, snapshot_matches_current, LyricLineData, LyricsCatalogData,
        LyricsImportInput, LyricsPanelData, LyricsPreviewMode, LyricsSnapshot, FIXTURE_IMPORT_TEXT,
    },
    model::ConsoleSnapshot,
};
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, path::Path, rc::Rc, sync::Arc, time::Instant};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CurrentRef {
    item_id: String,
    song_id: Option<String>,
    title: String,
    artist: Option<String>,
    duration_ms: Option<u64>,
}

impl CurrentRef {
    fn from_snapshot(snapshot: &ConsoleSnapshot) -> Self {
        match snapshot.current.as_ref() {
            Some(current) => Self {
                item_id: current.id.clone(),
                song_id: current.song_id.clone(),
                title: current.title.clone(),
                artist: current.artist.clone(),
                duration_ms: snapshot
                    .duration_sec
                    .filter(|seconds| *seconds > 0)
                    .and_then(|seconds| seconds.checked_mul(1000)),
            },
            None => Self::default(),
        }
    }

    fn has_song(&self) -> bool {
        !self.item_id.is_empty() || !self.title.is_empty()
    }
}

#[derive(Default)]
struct LyricsState {
    base_url: String,
    catalog: Option<LyricsCatalogData>,
    preset: String,
    preview_mode: LyricsPreviewMode,
    panel: Option<LyricsPanelData>,
    current_panel: Option<LyricsSnapshot>,
    current: CurrentRef,
    playback_ms: i64,
    active_index: i32,
    fixture_started: Option<Instant>,
    import_status: String,
    copy_status: String,
    service_error: Option<String>,
    preview_error: Option<String>,
    presets_signature: String,
    lines_signature: String,
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<LyricsState>>>> = const { RefCell::new(None) };
}

fn state_handle() -> Rc<RefCell<LyricsState>> {
    STATE.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| Rc::new(RefCell::new(LyricsState::default())))
            .clone()
    })
}

fn parse_color(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    let full = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => hex.to_string(),
        _ => return None,
    };
    if !full.bytes().all(|x| x.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(&full, 16).ok()?;
    Some(Color::from_rgb_u8(
        (rgb >> 16) as u8,
        (rgb >> 8) as u8,
        rgb as u8,
    ))
}

fn default_accent() -> Color {
    Color::from_rgb_u8(0x8e, 0xc5, 0xff)
}

fn format_start_label(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let seconds = ms / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn current_duration_label(current: &CurrentRef) -> String {
    match current.duration_ms {
        Some(ms) if ms > 0 => format!(
            "{}（当前歌曲真实时长）",
            crate::model::format_duration(ms as i64)
        ),
        _ => "时长未知（未使用 4:00 默认值）".to_string(),
    }
}

fn active_index_for(lines: &[LyricLineData], time_ms: u64, loop_total_ms: Option<u64>) -> i32 {
    if lines.is_empty() {
        return -1;
    }
    let timed = lines
        .iter()
        .any(|line| line.end_ms > line.start_ms || line.start_ms > 0);
    if !timed {
        return -1;
    }
    let time = match loop_total_ms {
        Some(total) if total > 0 => time_ms % total,
        _ => time_ms,
    };
    for (index, line) in lines.iter().enumerate() {
        let start = line.start_ms;
        let end = if line.end_ms > start {
            line.end_ms
        } else {
            lines
                .get(index + 1)
                .map(|next| next.start_ms)
                .unwrap_or(u64::MAX)
        };
        if time >= start && time < end {
            return index as i32;
        }
    }
    -1
}

fn clipboard_copy(text: &str) -> bool {
    use slint::platform::Clipboard::DefaultClipboard;

    slint::private_unstable_api::ensure_context().is_ok_and(|context| {
        let platform = context.platform();
        platform.set_clipboard_text(text, DefaultClipboard);
        platform.clipboard_text(DefaultClipboard).as_deref() == Some(text)
    })
}

struct DisplayData {
    title: String,
    meta: String,
    source: String,
    status: String,
    duration: String,
    empty: String,
    fixture: bool,
    lines: Vec<LyricLineData>,
    loop_total_ms: Option<u64>,
}

fn display_data(state: &LyricsState) -> DisplayData {
    match state.preview_mode {
        LyricsPreviewMode::Fixture | LyricsPreviewMode::Empty => match state.panel.as_ref() {
            Some(panel) => {
                let snapshot = &panel.snapshot;
                let title = snapshot
                    .song
                    .as_ref()
                    .map(|song| song.title.clone())
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| "歌词预览".to_string());
                let meta = snapshot
                    .song
                    .as_ref()
                    .and_then(|song| song.artist.clone())
                    .unwrap_or_default();
                let empty = if snapshot.is_empty_preview() {
                    "无歌词空态（仅预览）：当前没有可显示的歌词行".to_string()
                } else {
                    "没有可显示的歌词行".to_string()
                };
                let loop_total_ms = if snapshot.fixture {
                    snapshot
                        .duration_ms
                        .or_else(|| snapshot.lines.iter().map(|line| line.end_ms).max())
                } else {
                    None
                };
                DisplayData {
                    title,
                    meta,
                    source: snapshot.source.label.clone(),
                    status: snapshot.status_label.clone(),
                    duration: snapshot.duration_label(),
                    empty,
                    fixture: snapshot.fixture,
                    lines: snapshot.lines.clone(),
                    loop_total_ms,
                }
            }
            None => DisplayData {
                title: "歌词预览".to_string(),
                meta: String::new(),
                source: "—".to_string(),
                status: state
                    .preview_error
                    .clone()
                    .unwrap_or_else(|| "预览不可用".to_string()),
                duration: "时长未知（未使用 4:00 默认值）".to_string(),
                empty: "无法加载歌词预览；请检查本地歌词服务是否可用。".to_string(),
                fixture: true,
                lines: Vec::new(),
                loop_total_ms: None,
            },
        },
        LyricsPreviewMode::Current => {
            let current_title = if state.current.title.is_empty() {
                "当前没有歌曲".to_string()
            } else {
                state.current.title.clone()
            };
            let current_meta = state.current.artist.clone().unwrap_or_default();
            if let Some(snapshot) = state.current_panel.as_ref() {
                let status = if snapshot.status == "found"
                    && !snapshot.has_timed_lines
                    && !snapshot.lines.is_empty()
                {
                    format!("{}（纯文本，无时间轴）", snapshot.status_label)
                } else {
                    snapshot.status_label.clone()
                };
                DisplayData {
                    title: snapshot
                        .song
                        .as_ref()
                        .map(|song| song.title.clone())
                        .filter(|title| !title.is_empty())
                        .unwrap_or(current_title),
                    meta: snapshot
                        .song
                        .as_ref()
                        .and_then(|song| song.artist.clone())
                        .unwrap_or(current_meta),
                    source: snapshot.source.label.clone(),
                    status,
                    duration: snapshot.duration_label(),
                    empty: if state.current.has_song() {
                        "当前歌曲没有可显示的歌词。可在设置页导入本地 LRC/文本，或点击「查询当前歌曲歌词」使用现有公共只读来源。".to_string()
                    } else {
                        "当前没有歌曲".to_string()
                    },
                    fixture: false,
                    lines: snapshot.lines.clone(),
                    loop_total_ms: None,
                }
            } else {
                DisplayData {
                    title: current_title,
                    meta: current_meta,
                    source: "尚未查询".to_string(),
                    status: state.preview_error.clone().unwrap_or_else(|| {
                        if state.current.has_song() {
                            "尚未查询当前歌曲歌词".to_string()
                        } else {
                            "当前没有歌曲".to_string()
                        }
                    }),
                    duration: current_duration_label(&state.current),
                    empty: if state.current.has_song() {
                        "尚未查询或导入当前歌曲歌词。导入本地 LRC/文本后会立即显示；点击「查询当前歌曲歌词」才会使用现有公共只读来源。".to_string()
                    } else {
                        "队列为空，暂无当前歌曲".to_string()
                    },
                    fixture: false,
                    lines: Vec::new(),
                    loop_total_ms: None,
                }
            }
        }
    }
}

macro_rules! sync_text {
    ($draft:expr, $get:ident, $set:ident, $value:expr) => {{
        let value: &str = &$value;
        if $draft.$get().as_str() != value {
            $draft.$set(value.into());
        }
    }};
}

fn reload_catalog(ui: &ConsoleWindow, bridge: &dyn ConsoleBridge, state: &mut LyricsState) {
    if state.base_url.is_empty() {
        state.base_url = bridge.lyrics_url();
    }
    match bridge.lyrics_catalog() {
        Ok(catalog) => {
            if !catalog
                .presets
                .presets
                .iter()
                .any(|preset| preset.id == state.preset)
            {
                state.preset = catalog.presets.default_preset.clone();
            }
            state.catalog = Some(catalog);
            state.service_error = None;
        }
        Err(error) => {
            state.catalog = None;
            state.service_error = Some(error.diagnostic_text());
        }
    }
    let _ = ui;
}

fn reload_preview(
    bridge: &dyn ConsoleBridge,
    state: &mut LyricsState,
    mode: LyricsPreviewMode,
    local_only: bool,
) -> Result<(), ConsoleError> {
    match bridge.lyrics_panel(mode, local_only, unix_time_ms()) {
        Ok(panel) => {
            if state.catalog.is_none() {
                state.catalog = Some(LyricsCatalogData {
                    presets: panel.presets.clone(),
                    sources: panel.sources.clone(),
                });
                if !panel
                    .presets
                    .presets
                    .iter()
                    .any(|preset| preset.id == state.preset)
                {
                    state.preset = panel.presets.default_preset.clone();
                }
            }
            if mode == LyricsPreviewMode::Current {
                let matches = snapshot_matches_current(
                    &panel.snapshot,
                    &state.current.item_id,
                    state.current.song_id.as_deref(),
                    &state.current.title,
                );
                if !matches {
                    state.current_panel = None;
                    state.panel = None;
                    state.preview_mode = mode;
                    state.preview_error = Some("当前曲目已切换，旧歌词已丢弃，请刷新".to_string());
                    return Err(ConsoleError::new(
                        "stale_current",
                        "当前曲目已切换，旧歌词已丢弃，请刷新",
                    ));
                }
                state.current_panel = Some(panel.snapshot);
                state.panel = None;
            } else {
                state.panel = Some(panel);
            }
            state.preview_mode = mode;
            state.preview_error = None;
            if mode == LyricsPreviewMode::Fixture {
                state.fixture_started = Some(Instant::now());
            }
            state.active_index = -1;
            Ok(())
        }
        Err(error) => {
            if mode == LyricsPreviewMode::Current {
                state.current_panel = None;
            } else {
                state.panel = None;
            }
            state.preview_mode = mode;
            state.preview_error = Some(error.diagnostic_text());
            Err(error)
        }
    }
}

fn render(ui: &ConsoleWindow, state: &mut LyricsState) {
    let draft = ui.global::<OverlayDraft>();

    let presets = state
        .catalog
        .as_ref()
        .map(|catalog| catalog.presets.presets.clone())
        .unwrap_or_default();
    let presets_signature = presets
        .iter()
        .map(|preset| {
            format!(
                "{}|{}|{}|{}",
                preset.id, preset.label, preset.description, preset.accent_hex
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if presets_signature != state.presets_signature {
        let rows = presets
            .iter()
            .map(|preset| LyricPresetRow {
                id: preset.id.clone().into(),
                label: preset.label.clone().into(),
                description: preset.description.clone().into(),
                accent: parse_color(&preset.accent_hex).unwrap_or_else(default_accent),
            })
            .collect::<Vec<_>>();
        draft.set_lyrics_presets(ModelRc::new(VecModel::from(rows)));
        state.presets_signature = presets_signature;
    }

    let (service_ready, service_status, auth_note, sources_text) = match state.catalog.as_ref() {
        Some(catalog) => {
            let sources_text = catalog
                .sources
                .sources
                .iter()
                .map(|source| format!("{}：{}", source.label, source.detail))
                .collect::<Vec<_>>()
                .join("；");
            (
                true,
                "本地歌词服务已连接".to_string(),
                catalog.sources.auth_note.clone(),
                sources_text,
            )
        }
        None => (
            false,
            state
                .service_error
                .clone()
                .unwrap_or_else(|| "未连接本地歌词服务".to_string()),
            String::new(),
            String::new(),
        ),
    };
    if draft.get_lyrics_service_ready() != service_ready {
        draft.set_lyrics_service_ready(service_ready);
    }
    sync_text!(
        draft,
        get_lyrics_service_status,
        set_lyrics_service_status,
        service_status
    );
    sync_text!(draft, get_lyrics_auth_note, set_lyrics_auth_note, auth_note);
    sync_text!(
        draft,
        get_lyrics_sources_text,
        set_lyrics_sources_text,
        sources_text
    );

    let url = if state.catalog.is_some() && !state.base_url.is_empty() && !state.preset.is_empty() {
        lyrics_preset_url(&state.base_url, &state.preset).unwrap_or_default()
    } else {
        String::new()
    };
    sync_text!(draft, get_lyrics_url, set_lyrics_url, url);
    sync_text!(
        draft,
        get_lyrics_preset,
        set_lyrics_preset,
        state.preset.clone()
    );

    let selected = state.catalog.as_ref().and_then(|catalog| {
        catalog
            .presets
            .presets
            .iter()
            .find(|p| p.id == state.preset)
    });
    let preset_label = selected
        .map(|preset| preset.label.clone())
        .unwrap_or_default();
    let preset_description = selected
        .map(|preset| preset.description.clone())
        .unwrap_or_default();
    let accent = selected
        .and_then(|preset| parse_color(&preset.accent_hex))
        .unwrap_or_else(default_accent);
    sync_text!(
        draft,
        get_lyrics_preset_label,
        set_lyrics_preset_label,
        preset_label
    );
    sync_text!(
        draft,
        get_lyrics_preset_description,
        set_lyrics_preset_description,
        preset_description
    );
    if draft.get_lyrics_accent() != accent {
        draft.set_lyrics_accent(accent);
    }

    let has_current = state.current.has_song();
    if draft.get_lyrics_has_current() != has_current {
        draft.set_lyrics_has_current(has_current);
    }
    sync_text!(
        draft,
        get_lyrics_current_item_id,
        set_lyrics_current_item_id,
        state.current.item_id.clone()
    );
    sync_text!(
        draft,
        get_lyrics_current_song_id,
        set_lyrics_current_song_id,
        state.current.song_id.clone().unwrap_or_default()
    );
    sync_text!(
        draft,
        get_lyrics_current_title,
        set_lyrics_current_title,
        state.current.title.clone()
    );
    sync_text!(
        draft,
        get_lyrics_current_meta,
        set_lyrics_current_meta,
        state.current.artist.clone().unwrap_or_default()
    );
    let duration_text = current_duration_label(&state.current);
    sync_text!(
        draft,
        get_lyrics_current_duration,
        set_lyrics_current_duration,
        duration_text
    );

    let (current_source, current_status, current_duration_label_text) =
        match state.current_panel.as_ref() {
            Some(snapshot)
                if state.current.has_song()
                    && snapshot_matches_current(
                        snapshot,
                        &state.current.item_id,
                        state.current.song_id.as_deref(),
                        &state.current.title,
                    ) =>
            {
                (
                    snapshot.source.label.clone(),
                    snapshot.status_label.clone(),
                    snapshot.duration_label(),
                )
            }
            _ => {
                if state.current.has_song() {
                    (
                        "尚未查询".to_string(),
                        "未查询（不会自动请求第三方来源）".to_string(),
                        duration_text.clone(),
                    )
                } else {
                    (
                        "—".to_string(),
                        "当前没有歌曲".to_string(),
                        "时长未知（未使用 4:00 默认值）".to_string(),
                    )
                }
            }
        };
    sync_text!(
        draft,
        get_lyrics_current_source,
        set_lyrics_current_source,
        current_source
    );
    sync_text!(
        draft,
        get_lyrics_current_status,
        set_lyrics_current_status,
        current_status
    );
    sync_text!(
        draft,
        get_lyrics_current_duration_label,
        set_lyrics_current_duration_label,
        current_duration_label_text
    );

    let display = display_data(state);
    sync_text!(
        draft,
        get_lyrics_display_title,
        set_lyrics_display_title,
        display.title
    );
    sync_text!(
        draft,
        get_lyrics_display_meta,
        set_lyrics_display_meta,
        display.meta
    );
    sync_text!(
        draft,
        get_lyrics_display_source,
        set_lyrics_display_source,
        display.source
    );
    sync_text!(
        draft,
        get_lyrics_display_status,
        set_lyrics_display_status,
        display.status
    );
    sync_text!(
        draft,
        get_lyrics_display_duration,
        set_lyrics_display_duration,
        display.duration
    );
    sync_text!(
        draft,
        get_lyrics_display_empty,
        set_lyrics_display_empty,
        display.empty
    );
    if draft.get_lyrics_display_fixture() != display.fixture {
        draft.set_lyrics_display_fixture(display.fixture);
    }
    sync_text!(
        draft,
        get_lyrics_preview_mode,
        set_lyrics_preview_mode,
        state.preview_mode.as_str()
    );
    sync_text!(
        draft,
        get_lyrics_import_status,
        set_lyrics_import_status,
        state.import_status.clone()
    );
    sync_text!(
        draft,
        get_lyrics_copy_status,
        set_lyrics_copy_status,
        state.copy_status.clone()
    );

    let lines_signature = format!(
        "{}\u{1f}{}",
        display.lines.len(),
        display
            .lines
            .iter()
            .map(|line| format!(
                "{}:{}:{}:{}",
                line.start_ms, line.end_ms, line.text, line.translation
            ))
            .collect::<Vec<_>>()
            .join("\u{1e}")
    );
    if lines_signature != state.lines_signature {
        let rows = display
            .lines
            .iter()
            .map(|line| LyricRow {
                text: line.text.clone().into(),
                translation: line.translation.clone().into(),
                start_label: format_start_label(line.start_ms).into(),
                timed: line.end_ms > line.start_ms || line.start_ms > 0,
            })
            .collect::<Vec<_>>();
        draft.set_lyrics_lines(ModelRc::new(VecModel::from(rows)));
        state.lines_signature = lines_signature;
        state.active_index = -1;
    }

    let active = match state.preview_mode {
        LyricsPreviewMode::Empty => -1,
        LyricsPreviewMode::Fixture => {
            let time_ms = state
                .fixture_started
                .map(|started| started.elapsed().as_millis().min(u64::MAX as u128) as u64)
                .unwrap_or(0);
            active_index_for(&display.lines, time_ms, display.loop_total_ms)
        }
        LyricsPreviewMode::Current => {
            active_index_for(&display.lines, state.playback_ms.max(0) as u64, None)
        }
    };
    if state.active_index != active || draft.get_lyrics_active_index() != active {
        state.active_index = active;
        draft.set_lyrics_active_index(active);
    }
}

pub(super) fn install(
    ui: &ConsoleWindow,
    bridge: Arc<dyn ConsoleBridge>,
    _refresh_after_dispatch: bool,
) {
    let state = state_handle();
    {
        let mut current = state.borrow_mut();
        *current = LyricsState {
            base_url: bridge.lyrics_url(),
            ..LyricsState::default()
        };
        reload_catalog(ui, bridge.as_ref(), &mut current);
        let _ = reload_preview(
            bridge.as_ref(),
            &mut current,
            LyricsPreviewMode::Fixture,
            false,
        );
        render(ui, &mut current);
    }

    let draft = ui.global::<OverlayDraft>();

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_set_mode(move |mode| {
            let Some(ui) = weak.upgrade() else { return };
            let next = if mode == "lyrics" { "lyrics" } else { "legacy" };
            {
                let draft = ui.global::<OverlayDraft>();
                if draft.get_mode().as_str() != next {
                    draft.set_mode(next.into());
                }
            }
            if next == "lyrics" {
                let mut current = state.borrow_mut();
                if current.catalog.is_none() {
                    reload_catalog(&ui, bridge.as_ref(), &mut current);
                    if current.preview_mode == LyricsPreviewMode::Fixture && current.panel.is_none()
                    {
                        let _ = reload_preview(
                            bridge.as_ref(),
                            &mut current,
                            LyricsPreviewMode::Fixture,
                            false,
                        );
                    }
                }
                if current.preview_mode == LyricsPreviewMode::Fixture {
                    current.fixture_started = Some(Instant::now());
                }
                render(&ui, &mut current);
            }
        });
    }

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_set_lyrics_preset(move |preset| {
            let Some(ui) = weak.upgrade() else { return };
            let mut current = state.borrow_mut();
            if current.catalog.is_none() {
                reload_catalog(&ui, bridge.as_ref(), &mut current);
            }
            let label = match current.catalog.as_ref().and_then(|catalog| {
                catalog
                    .presets
                    .presets
                    .iter()
                    .find(|item| item.id == preset.as_str())
            }) {
                Some(found) => found.label.clone(),
                None => {
                    set_notice(&ui, "未连接本地歌词服务或预设不存在，无法切换", true);
                    render(&ui, &mut current);
                    return;
                }
            };
            current.preset = preset.to_string();
            render(&ui, &mut current);
            set_notice(&ui, &format!("已切换歌词预设：{label}"), false);
        });
    }

    {
        let state = Rc::clone(&state);
        let weak = ui.as_weak();
        draft.on_copy_lyrics_url(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut current = state.borrow_mut();
            let url = match lyrics_preset_url(&current.base_url, &current.preset) {
                Ok(url) if current.catalog.is_some() && !current.base_url.is_empty() => url,
                _ => {
                    current.copy_status = "歌词 OBS 地址不可用（未连接本地歌词服务）".to_string();
                    render(&ui, &mut current);
                    set_notice(&ui, "歌词 OBS 地址不可用，请确认本地歌词服务已连接", true);
                    return;
                }
            };
            if clipboard_copy(&url) {
                current.copy_status = format!("已复制：{url}");
                set_notice(&ui, "歌词 OBS 地址已复制", false);
            } else {
                current.copy_status = "复制失败，请重试".to_string();
                set_notice(&ui, "复制失败，请重试", true);
            }
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_set_lyrics_preview_mode(move |mode| {
            let Some(ui) = weak.upgrade() else { return };
            let target = LyricsPreviewMode::from_key(mode.as_str());
            let mut current = state.borrow_mut();
            if current.catalog.is_none() {
                reload_catalog(&ui, bridge.as_ref(), &mut current);
            }
            // "current" here is local-only: it never calls the external provider.
            let local_only = target == LyricsPreviewMode::Current;
            if let Err(error) = reload_preview(bridge.as_ref(), &mut current, target, local_only) {
                if target == LyricsPreviewMode::Current {
                    set_notice(&ui, &error.diagnostic_text(), true);
                }
            }
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_refresh_lyrics(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut current = state.borrow_mut();
            if current.catalog.is_none() {
                reload_catalog(&ui, bridge.as_ref(), &mut current);
            }
            match reload_preview(
                bridge.as_ref(),
                &mut current,
                LyricsPreviewMode::Current,
                false,
            ) {
                Ok(()) => {
                    let (status, source) = current
                        .current_panel
                        .as_ref()
                        .map(|snapshot| {
                            (snapshot.status_label.clone(), snapshot.source.label.clone())
                        })
                        .unwrap_or_else(|| ("等待歌词".to_string(), "—".to_string()));
                    current.import_status = format!("歌词状态已刷新：{status}（来源：{source}）");
                    set_notice(&ui, &format!("歌词状态已刷新：{status}"), false);
                }
                Err(error) => {
                    current.import_status =
                        format!("刷新歌词状态失败：{}", error.diagnostic_text());
                    set_notice(&ui, &error.diagnostic_text(), true);
                }
            }
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_import_lyrics_text(move || {
            let Some(ui) = weak.upgrade() else { return };
            let (text, filename) = {
                let draft = ui.global::<OverlayDraft>();
                (
                    draft.get_lyrics_import_text().to_string(),
                    draft.get_lyrics_import_filename().to_string(),
                )
            };
            let mut current = state.borrow_mut();
            if text.trim().is_empty() {
                current.import_status = "请先粘贴 LRC/文本歌词，或选择文件".to_string();
                render(&ui, &mut current);
                set_notice(&ui, "请先粘贴或选择 LRC/文本歌词", true);
                return;
            }
            if !current.current.has_song() || current.current.item_id.is_empty() {
                current.import_status = "当前没有歌曲，无法绑定歌词".to_string();
                render(&ui, &mut current);
                set_notice(&ui, "当前没有歌曲，无法绑定歌词", true);
                return;
            }
            let input = LyricsImportInput {
                item_id: current.current.item_id.clone(),
                song_id: current.current.song_id.clone(),
                title: current.current.title.clone(),
                artist: current.current.artist.clone(),
                text,
                filename: (!filename.trim().is_empty()).then(|| filename.trim().to_string()),
            };
            match bridge.import_lyrics(input, unix_time_ms()) {
                Ok(receipt) => {
                    current.import_status = receipt.message.clone();
                    match reload_preview(
                        bridge.as_ref(),
                        &mut current,
                        LyricsPreviewMode::Current,
                        true,
                    ) {
                        Ok(()) => set_notice(&ui, &receipt.message, false),
                        Err(error) => {
                            current.import_status = format!(
                                "{}；但读取本地歌词失败：{}",
                                receipt.message,
                                error.diagnostic_text()
                            );
                            set_notice(&ui, &error.diagnostic_text(), true);
                        }
                    }
                }
                Err(error) => {
                    current.import_status = format!("导入失败：{}", error.diagnostic_text());
                    set_notice(&ui, &error.diagnostic_text(), true);
                }
            }
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_pick_lyrics_file(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut current = state.borrow_mut();
            match bridge.pick_lyrics_file() {
                Ok(Some(path)) => match bridge.read_lyrics_file(Path::new(&path)) {
                    Ok((filename, text)) => {
                        let draft = ui.global::<OverlayDraft>();
                        draft.set_lyrics_import_text(text.clone().into());
                        draft.set_lyrics_import_filename(filename.clone().into());
                        current.import_status = format!(
                            "已载入 {filename}（{} 字符），点击「导入到当前歌曲」生效",
                            text.chars().count()
                        );
                        set_notice(&ui, &format!("已载入歌词文件：{filename}"), false);
                    }
                    Err(message) => {
                        current.import_status = message.clone();
                        set_notice(&ui, &message, true);
                    }
                },
                Ok(None) => {}
                Err(message) => {
                    current.import_status = message.clone();
                    set_notice(&ui, &message, true);
                }
            }
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let weak = ui.as_weak();
        draft.on_fill_lyrics_fixture(move || {
            let Some(ui) = weak.upgrade() else { return };
            {
                let draft = ui.global::<OverlayDraft>();
                draft.set_lyrics_import_text(FIXTURE_IMPORT_TEXT.into());
                draft.set_lyrics_import_filename("原创虚构测试.lrc".into());
            }
            let mut current = state.borrow_mut();
            current.import_status =
                "已填入原创虚构测试 LRC（仅本地测试，不含外部歌词）".to_string();
            render(&ui, &mut current);
        });
    }
}

pub(super) fn sync(ui: &ConsoleWindow, snapshot: &ConsoleSnapshot) {
    let state = state_handle();
    let mut current = state.borrow_mut();
    let next = CurrentRef::from_snapshot(snapshot);
    if next != current.current {
        current.current = next;
        // The current song changed: never keep lyrics that belong to the old song.
        current.current_panel = None;
        if current.preview_mode == LyricsPreviewMode::Current {
            current.panel = None;
            current.preview_error = None;
            current.active_index = -1;
        }
    }
    current.playback_ms = snapshot.song_ms.max(0);
    render(ui, &mut current);
}

pub(super) fn tick(ui: &ConsoleWindow, elapsed: i32) {
    let draft = ui.global::<OverlayDraft>();
    if draft.get_mode() != "lyrics" {
        return;
    }
    let state = state_handle();
    let mut current = state.borrow_mut();
    let lines = match current.preview_mode {
        LyricsPreviewMode::Fixture | LyricsPreviewMode::Empty => current
            .panel
            .as_ref()
            .map(|panel| panel.snapshot.lines.clone())
            .unwrap_or_default(),
        LyricsPreviewMode::Current => current
            .current_panel
            .as_ref()
            .map(|snapshot| snapshot.lines.clone())
            .unwrap_or_default(),
    };
    let (time_ms, loop_total) = match current.preview_mode {
        LyricsPreviewMode::Fixture => {
            let time = current
                .fixture_started
                .map(|started| started.elapsed().as_millis().min(u64::MAX as u128) as u64)
                .unwrap_or(0);
            let total = current
                .panel
                .as_ref()
                .and_then(|panel| panel.snapshot.duration_ms);
            (time, total)
        }
        LyricsPreviewMode::Current => {
            let base = current.playback_ms.max(0) as u64;
            let advance = if ui.get_is_singing() && elapsed > 0 {
                elapsed as u64
            } else {
                0
            };
            (base.saturating_add(advance), None)
        }
        LyricsPreviewMode::Empty => return,
    };
    let next = active_index_for(&lines, time_ms, loop_total);
    if next != current.active_index {
        current.active_index = next;
        if draft.get_lyrics_active_index() != next {
            draft.set_lyrics_active_index(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::ConsoleCommand,
        lyrics::{
            parse_lyrics_snapshot, LyricsConfigData, LyricsImportReceipt, LyricsPresetData,
            LyricsSourceOption, LyricsSourcesData,
        },
        model::build_snapshot,
        ActionReceipt,
    };
    use serde_json::json;
    use slint::{
        platform::{
            software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
            Clipboard, Platform, PlatformError, WindowAdapter,
        },
        Model,
    };
    use std::{
        path::PathBuf,
        sync::{Arc, Mutex as StdMutex},
    };
    use zhouzhou_domain::SongLibrary;

    #[derive(Default)]
    struct BridgeState {
        calls: Vec<String>,
        catalog_error: Option<ConsoleError>,
        panel_error: Option<ConsoleError>,
        imported: bool,
        picked: Option<PathBuf>,
        last_import: Option<LyricsImportInput>,
    }

    struct FakeBridge {
        state: Arc<StdMutex<BridgeState>>,
        base: String,
    }

    fn fake_bridge() -> (Arc<FakeBridge>, Arc<StdMutex<BridgeState>>) {
        let state = Arc::new(StdMutex::new(BridgeState::default()));
        (
            Arc::new(FakeBridge {
                state: Arc::clone(&state),
                base: "http://127.0.0.1:8899/lyrics-overlay".to_string(),
            }),
            state,
        )
    }

    fn catalog() -> LyricsCatalogData {
        LyricsCatalogData {
            presets: LyricsConfigData {
                default_preset: "amll_like".into(),
                presets: vec![
                    LyricsPresetData {
                        id: "amll_like".into(),
                        label: "AMLL 聚焦".into(),
                        description: "聚焦当前行".into(),
                        accent_hex: "#8ec5ff".into(),
                    },
                    LyricsPresetData {
                        id: "ktv_glow".into(),
                        label: "KTV 扫光".into(),
                        description: "扫光高亮".into(),
                        accent_hex: "#39e6ff".into(),
                    },
                ],
            },
            sources: LyricsSourcesData {
                login_supported: false,
                qr_supported: false,
                auth_note:
                    "当前版本没有第三方账号登录或扫码授权能力；仅使用现有公共只读词库与本地导入。"
                        .into(),
                sources: vec![
                    LyricsSourceOption {
                        id: "local-import".into(),
                        label: "本地 LRC / 文本".into(),
                        detail: "仅保存在本机数据目录，不上传".into(),
                        kind: "user-provided".into(),
                        authorization: "local-user-file".into(),
                        login_supported: false,
                        qr_supported: false,
                        enabled: true,
                    },
                    LyricsSourceOption {
                        id: "amll-ttml-db".into(),
                        label: "AMLL TTML DB".into(),
                        detail: "现有公开只读词库".into(),
                        kind: "public-readonly".into(),
                        authorization: "public-readonly".into(),
                        login_supported: false,
                        qr_supported: false,
                        enabled: true,
                    },
                ],
            },
        }
    }

    fn fixture_snapshot() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": true,
            "preview": true,
            "previewMode": "fixture",
            "song": {"itemId": "preview-fixture", "title": "原创测试歌词", "artist": "舟粥电台 · 虚构样本", "durationMs": 16000},
            "source": {"kind": "fixture", "provider": "test-fixture", "label": "原创测试歌词（仅预览）", "authorization": "fixture-only"},
            "lookup": {
                "duration": {"durationMs": 16000, "source": "fixture", "status": "known"},
                "lyricsStatus": "found",
                "lyrics": {"provider": "test-fixture", "lines": [
                    {"startMs": 0, "endMs": 4000, "text": "原创测试 · 第一行", "translation": "Synthetic fixture line one"},
                    {"startMs": 4000, "endMs": 8000, "text": "只用于预览，不是外部歌词"},
                    {"startMs": 8000, "endMs": 12000, "text": "舟粥电台 · 虚构样本"},
                    {"startMs": 12000, "endMs": 16000, "text": "切换预设即可查看真实渲染"}
                ]}
            }
        }))
        .unwrap()
    }

    fn empty_snapshot() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": true,
            "preview": true,
            "previewMode": "empty",
            "song": {"itemId": "preview-empty", "title": "无歌词空态预览", "artist": "舟粥电台 · 预览", "durationMs": null},
            "source": {"kind": "empty", "provider": "", "label": "无歌词空态（仅预览）", "authorization": "fixture-only"},
            "lookup": {
                "duration": {"durationMs": null, "source": "unknown", "status": "unknown"},
                "lyricsStatus": "not_found",
                "lyrics": null
            }
        }))
        .unwrap()
    }

    fn local_snapshot_found() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {"itemId": "item-1", "songId": "song-1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": 185000},
            "source": {"kind": "local-import", "provider": "local-import", "label": "本地导入（仅本机）", "authorization": "local-user-file"},
            "lookup": {
                "duration": {"durationMs": 185000, "source": "library", "status": "known"},
                "lyricsStatus": "found",
                "lyrics": {"provider": "local-import", "lines": [
                    {"startMs": 0, "endMs": 4000, "text": "原创测试 · 第一行"},
                    {"startMs": 4000, "endMs": 8000, "text": "只用于本地导入与预览"},
                    {"startMs": 8000, "endMs": 12000, "text": "舟粥电台 · 虚构样本"},
                    {"startMs": 12000, "endMs": 16000, "text": "不会访问任何外部来源"}
                ]}
            }
        }))
        .unwrap()
    }

    fn local_snapshot_missing() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {"itemId": "item-1", "songId": "song-1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": 185000},
            "source": {"kind": "none", "provider": "", "label": "未找到歌词", "authorization": "none"},
            "lookup": {
                "duration": {"durationMs": 185000, "source": "library", "status": "known"},
                "lyricsStatus": "not_found",
                "lyrics": null
            }
        }))
        .unwrap()
    }

    fn provider_snapshot() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {"itemId": "item-1", "songId": "song-1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": null},
            "source": {"kind": "provider", "provider": "amll-ttml-db", "label": "AMLL TTML DB（公共只读）", "authorization": "public-readonly"},
            "binding": {"status": "song_id"},
            "lookup": {
                "duration": {"durationMs": null, "source": "unknown", "status": "unknown", "fallback": false},
                "lyricsStatus": "found",
                "lyrics": {"provider": "amll-ttml-db", "lines": [
                    {"startMs": 0, "endMs": 4000, "text": "公开只读第一行"},
                    {"startMs": 4000, "endMs": 8000, "text": "公开只读第二行"}
                ]}
            }
        }))
        .unwrap()
    }

    impl ConsoleBridge for FakeBridge {
        fn snapshot(&self, _now_ms: i64) -> Result<ConsoleSnapshot, ConsoleError> {
            Ok(console_snapshot("item-1", "song-1", "虚构曲", 185_000, 0))
        }

        fn dispatch(
            &self,
            _command: ConsoleCommand,
            _now_ms: i64,
        ) -> Result<ActionReceipt, ConsoleError> {
            Err(ConsoleError::new("unsupported", "fake bridge"))
        }

        fn lyrics_url(&self) -> String {
            self.base.clone()
        }

        fn lyrics_catalog(&self) -> Result<LyricsCatalogData, ConsoleError> {
            let mut guard = self.state.lock().unwrap();
            guard.calls.push("catalog".into());
            if let Some(error) = guard.catalog_error.clone() {
                return Err(error);
            }
            Ok(catalog())
        }

        fn lyrics_panel(
            &self,
            mode: LyricsPreviewMode,
            local_only: bool,
            _now_ms: i64,
        ) -> Result<LyricsPanelData, ConsoleError> {
            let mut guard = self.state.lock().unwrap();
            guard
                .calls
                .push(format!("panel:{}:{}", mode.as_str(), local_only));
            if let Some(error) = guard
                .panel_error
                .clone()
                .or_else(|| guard.catalog_error.clone())
            {
                return Err(error);
            }
            let snapshot = match mode {
                LyricsPreviewMode::Fixture => fixture_snapshot(),
                LyricsPreviewMode::Empty => empty_snapshot(),
                LyricsPreviewMode::Current if local_only && guard.imported => {
                    local_snapshot_found()
                }
                LyricsPreviewMode::Current if local_only => local_snapshot_missing(),
                LyricsPreviewMode::Current => provider_snapshot(),
            };
            Ok(LyricsPanelData {
                snapshot,
                presets: catalog().presets,
                sources: catalog().sources,
            })
        }

        fn import_lyrics(
            &self,
            input: LyricsImportInput,
            _now_ms: i64,
        ) -> Result<LyricsImportReceipt, ConsoleError> {
            let mut guard = self.state.lock().unwrap();
            guard
                .calls
                .push(format!("import:{}:{}", input.item_id, input.title));
            guard.last_import = Some(input);
            guard.imported = true;
            Ok(LyricsImportReceipt {
                line_count: 4,
                timed: true,
                filename: Some("原创虚构测试.lrc".into()),
                message: "已导入 4 行 LRC 歌词到当前歌曲（原创虚构测试.lrc）".into(),
            })
        }

        fn pick_lyrics_file(&self) -> Result<Option<PathBuf>, String> {
            Ok(self.state.lock().unwrap().picked.clone())
        }

        fn read_lyrics_file(&self, path: &Path) -> Result<(String, String), String> {
            crate::lyrics::read_lyrics_text_file(path)
        }
    }

    fn console_snapshot(
        item_id: &str,
        song_id: &str,
        title: &str,
        duration_ms: u64,
        song_ms: i64,
    ) -> ConsoleSnapshot {
        let view = json!({
            "state": {
                "status": "singing",
                "startedAt": 1000,
                "endedAt": null,
                "settings": {"layout": {"panel": {"form": "walkman"}}},
                "current": {
                    "itemId": item_id,
                    "songId": song_id,
                    "kind": "song",
                    "title": title,
                    "durationMs": duration_ms,
                    "credit": {"artist": "虚构歌手"}
                },
                "queue": [],
                "pending": [],
                "sung": []
            },
            "timers": {"wallMs": 1000, "songMs": song_ms, "totalMs": 1000, "breakMs": 0},
            "serverTime": 10000
        });
        build_snapshot(&view, &SongLibrary::default())
    }

    struct LyricsTestPlatform;

    fn test_clipboard() -> &'static StdMutex<String> {
        static CLIPBOARD: std::sync::OnceLock<StdMutex<String>> = std::sync::OnceLock::new();
        CLIPBOARD.get_or_init(|| StdMutex::new(String::new()))
    }

    impl Platform for LyricsTestPlatform {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }

        fn set_clipboard_text(&self, text: &str, _clipboard: Clipboard) {
            *test_clipboard().lock().unwrap() = text.to_string();
        }

        fn clipboard_text(&self, _clipboard: Clipboard) -> Option<String> {
            Some(test_clipboard().lock().unwrap().clone())
        }
    }

    fn test_window() -> ConsoleWindow {
        slint::platform::set_platform(Box::new(LyricsTestPlatform)).ok();
        ConsoleWindow::new().unwrap()
    }

    fn call_count(state: &Arc<StdMutex<BridgeState>>, needle: &str) -> usize {
        state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|call| call.as_str() == needle)
            .count()
    }

    #[test]
    fn install_loads_real_catalog_and_fixture_preview_without_provider() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();

        assert!(draft.get_lyrics_service_ready());
        assert_eq!(
            draft.get_lyrics_service_status().as_str(),
            "本地歌词服务已连接"
        );
        assert_eq!(draft.get_lyrics_presets().row_count(), 2);
        assert_eq!(draft.get_lyrics_preset().as_str(), "amll_like");
        assert_eq!(
            draft.get_lyrics_url().as_str(),
            "http://127.0.0.1:8899/lyrics-overlay?preset=amll_like"
        );
        assert!(draft
            .get_lyrics_auth_note()
            .as_str()
            .contains("没有第三方账号登录"));
        assert!(draft
            .get_lyrics_sources_text()
            .as_str()
            .contains("本地 LRC / 文本"));
        assert!(draft.get_lyrics_display_fixture());
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);
        assert_eq!(draft.get_lyrics_display_title().as_str(), "原创测试歌词");
        assert!(draft
            .get_lyrics_display_status()
            .as_str()
            .contains("仅预览"));
        assert!(draft
            .get_lyrics_display_duration()
            .as_str()
            .contains("00:16"));
        assert_eq!(call_count(&state, "panel:fixture:false"), 1);
        assert_eq!(call_count(&state, "panel:current:false"), 0);
        assert_eq!(call_count(&state, "panel:current:true"), 0);
    }

    #[test]
    fn mode_switch_preset_selection_and_copy_produce_real_preset_url() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();
        assert_eq!(draft.get_mode().as_str(), "legacy");

        draft.invoke_set_mode("lyrics".into());
        assert_eq!(draft.get_mode().as_str(), "lyrics");
        assert_eq!(call_count(&state, "panel:current:false"), 0);

        draft.invoke_set_lyrics_preset("ktv_glow".into());
        assert_eq!(draft.get_lyrics_preset().as_str(), "ktv_glow");
        assert_eq!(
            draft.get_lyrics_url().as_str(),
            "http://127.0.0.1:8899/lyrics-overlay?preset=ktv_glow"
        );
        assert_eq!(
            draft.get_lyrics_accent(),
            Color::from_rgb_u8(0x39, 0xe6, 0xff)
        );
        assert_eq!(draft.get_lyrics_preset_label().as_str(), "KTV 扫光");

        draft.invoke_copy_lyrics_url();
        assert_eq!(
            test_clipboard().lock().unwrap().as_str(),
            "http://127.0.0.1:8899/lyrics-overlay?preset=ktv_glow"
        );
        assert!(draft.get_lyrics_copy_status().as_str().contains("已复制"));
        assert_eq!(ui.get_notice().as_str(), "歌词 OBS 地址已复制");
        assert!(!ui.get_notice_error());

        draft.invoke_set_lyrics_preset("does_not_exist".into());
        assert_eq!(draft.get_lyrics_preset().as_str(), "ktv_glow");
        assert!(ui.get_notice_error());

        draft.invoke_set_mode("legacy".into());
        assert_eq!(draft.get_mode().as_str(), "legacy");
    }

    #[test]
    fn preview_modes_are_local_only_until_explicit_refresh() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();

        draft.invoke_set_lyrics_preview_mode("empty".into());
        assert_eq!(draft.get_lyrics_preview_mode().as_str(), "empty");
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert_eq!(draft.get_lyrics_display_title().as_str(), "无歌词空态预览");
        assert_eq!(
            draft.get_lyrics_display_status().as_str(),
            "无歌词空态（仅预览）"
        );
        assert!(draft
            .get_lyrics_display_empty()
            .as_str()
            .contains("无歌词空态"));
        assert_eq!(
            draft.get_lyrics_display_duration().as_str(),
            "时长未知（未使用 4:00 默认值）"
        );

        draft.invoke_set_lyrics_preview_mode("fixture".into());
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);
        assert!(draft.get_lyrics_display_fixture());

        sync(
            &ui,
            &console_snapshot("item-1", "song-1", "虚构曲", 185_000, 0),
        );
        draft.invoke_set_lyrics_preview_mode("current".into());
        assert_eq!(call_count(&state, "panel:current:true"), 1);
        assert_eq!(call_count(&state, "panel:current:false"), 0);
        assert_eq!(draft.get_lyrics_display_title().as_str(), "虚构曲");
        assert_eq!(draft.get_lyrics_display_status().as_str(), "未找到歌词");
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(draft
            .get_lyrics_display_empty()
            .as_str()
            .contains("导入本地"));
        assert_eq!(
            draft.get_lyrics_current_duration_label().as_str(),
            "03:05（曲库真实时长）"
        );

        draft.invoke_refresh_lyrics();
        assert_eq!(call_count(&state, "panel:current:false"), 1);
        assert_eq!(draft.get_lyrics_lines().row_count(), 2);
        assert_eq!(
            draft.get_lyrics_current_source().as_str(),
            "AMLL TTML DB（公共只读）"
        );
        assert_eq!(draft.get_lyrics_current_status().as_str(), "已找到歌词");
        assert_eq!(
            draft.get_lyrics_current_duration_label().as_str(),
            "时长未知（未使用 4:00 默认值）"
        );
        assert!(draft.get_lyrics_import_status().as_str().contains("已刷新"));
    }

    #[test]
    fn import_binds_current_song_and_displays_local_lyrics() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot("item-1", "song-1", "虚构曲", 185_000, 0),
        );
        assert!(draft.get_lyrics_has_current());
        assert_eq!(draft.get_lyrics_current_title().as_str(), "虚构曲");
        assert_eq!(draft.get_lyrics_current_meta().as_str(), "虚构歌手");
        assert_eq!(
            draft.get_lyrics_current_duration().as_str(),
            "03:05（当前歌曲真实时长）"
        );

        draft.invoke_fill_lyrics_fixture();
        assert!(draft
            .get_lyrics_import_text()
            .as_str()
            .contains("[00:00.00]原创测试 · 第一行"));
        assert_eq!(
            draft.get_lyrics_import_filename().as_str(),
            "原创虚构测试.lrc"
        );

        draft.invoke_import_lyrics_text();
        assert_eq!(call_count(&state, "import:item-1:虚构曲"), 1);
        let imported = state.lock().unwrap().last_import.clone().unwrap();
        assert_eq!(imported.song_id.as_deref(), Some("song-1"));
        assert_eq!(imported.artist.as_deref(), Some("虚构歌手"));
        assert_eq!(imported.filename.as_deref(), Some("原创虚构测试.lrc"));
        assert!(imported.text.contains("原创测试 · 第一行"));
        assert!(draft
            .get_lyrics_import_status()
            .as_str()
            .contains("已导入 4 行"));
        assert_eq!(draft.get_lyrics_preview_mode().as_str(), "current");
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);
        assert_eq!(
            draft.get_lyrics_display_source().as_str(),
            "本地导入（仅本机）"
        );
        assert_eq!(
            draft.get_lyrics_current_source().as_str(),
            "本地导入（仅本机）"
        );
        assert_eq!(draft.get_lyrics_current_status().as_str(), "已找到歌词");
        assert_eq!(
            draft.get_lyrics_current_duration_label().as_str(),
            "03:05（曲库真实时长）"
        );
        assert_eq!(call_count(&state, "panel:current:true"), 1);
        assert_eq!(call_count(&state, "panel:current:false"), 0);
    }

    #[test]
    fn switching_song_clears_old_lyrics_and_rejects_stale_provider_response() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot("item-1", "song-1", "虚构曲", 185_000, 0),
        );
        draft.invoke_fill_lyrics_fixture();
        draft.invoke_import_lyrics_text();
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);

        sync(
            &ui,
            &console_snapshot("item-2", "song-2", "另一首", 200_000, 0),
        );
        assert_eq!(draft.get_lyrics_current_title().as_str(), "另一首");
        assert_eq!(draft.get_lyrics_current_item_id().as_str(), "item-2");
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert_eq!(draft.get_lyrics_current_source().as_str(), "尚未查询");
        assert!(draft
            .get_lyrics_current_status()
            .as_str()
            .contains("未查询"));
        assert!(draft
            .get_lyrics_display_empty()
            .as_str()
            .contains("尚未查询"));

        // The fake provider still answers for item-1; the console must reject it.
        draft.invoke_refresh_lyrics();
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(draft
            .get_lyrics_display_status()
            .as_str()
            .contains("当前曲目已切换"));
        assert!(ui.get_notice_error());
        assert_eq!(draft.get_lyrics_current_source().as_str(), "尚未查询");
        assert_eq!(
            state.lock().unwrap().calls.last().map(String::as_str),
            Some("panel:current:false")
        );
    }

    #[test]
    fn file_picker_loads_bounded_lyrics_text_and_reports_errors() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        let dir = std::env::temp_dir().join(format!("zhouzhou-lyrics-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("原创虚构歌词.lrc");
        std::fs::write(&file, "[00:01.00]原创虚构文件歌词\n[00:05.00]第二行\n").unwrap();
        state.lock().unwrap().picked = Some(file.clone());
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();

        draft.invoke_pick_lyrics_file();
        assert_eq!(
            draft.get_lyrics_import_text().as_str(),
            "[00:01.00]原创虚构文件歌词\n[00:05.00]第二行\n"
        );
        assert_eq!(
            draft.get_lyrics_import_filename().as_str(),
            "原创虚构歌词.lrc"
        );
        assert!(draft.get_lyrics_import_status().as_str().contains("已载入"));

        let exe = dir.join("not-lyrics.exe");
        std::fs::write(&exe, "MZ").unwrap();
        state.lock().unwrap().picked = Some(exe);
        draft.invoke_pick_lyrics_file();
        assert!(draft.get_lyrics_import_status().as_str().contains(".lrc"));
        assert!(ui.get_notice_error());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unavailable_service_reports_error_instead_of_fake_presets_or_url() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        state.lock().unwrap().catalog_error = Some(ConsoleError::new(
            "lyrics-service-unavailable",
            "未连接本地歌词服务：测试注入",
        ));
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();
        assert!(!draft.get_lyrics_service_ready());
        assert!(draft
            .get_lyrics_service_status()
            .as_str()
            .contains("未连接本地歌词服务"));
        assert_eq!(draft.get_lyrics_presets().row_count(), 0);
        assert_eq!(draft.get_lyrics_url().as_str(), "");
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);

        draft.invoke_copy_lyrics_url();
        assert!(draft.get_lyrics_copy_status().as_str().contains("不可用"));
        assert!(ui.get_notice_error());
    }

    #[test]
    fn active_line_tracks_playback_and_fixture_clock() {
        let lines = local_snapshot_found().lines;
        assert_eq!(active_index_for(&lines, 0, None), 0);
        assert_eq!(active_index_for(&lines, 3_999, None), 0);
        assert_eq!(active_index_for(&lines, 4_000, None), 1);
        assert_eq!(active_index_for(&lines, 8_000, None), 2);
        assert_eq!(active_index_for(&lines, 12_500, None), 3);
        assert_eq!(active_index_for(&lines, 16_000, None), -1);
        assert_eq!(active_index_for(&lines, 17_000, Some(16_000)), 0);
        assert_eq!(active_index_for(&lines, 21_000, Some(16_000)), 1);
        assert_eq!(active_index_for(&[], 1_000, None), -1);

        let ui = test_window();
        let (bridge, _state) = fake_bridge();
        install(&ui, bridge, false);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot("item-1", "song-1", "虚构曲", 185_000, 4_500),
        );
        draft.invoke_fill_lyrics_fixture();
        draft.invoke_import_lyrics_text();
        draft.invoke_set_mode("lyrics".into());
        draft.invoke_set_lyrics_preview_mode("current".into());
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);
        tick(&ui, 0);
        assert_eq!(draft.get_lyrics_active_index(), 1);
        sync(
            &ui,
            &console_snapshot("item-1", "song-1", "虚构曲", 185_000, 9_000),
        );
        tick(&ui, 0);
        assert_eq!(draft.get_lyrics_active_index(), 2);

        draft.invoke_set_mode("legacy".into());
        tick(&ui, 0);
        assert_eq!(draft.get_lyrics_active_index(), 2);
    }
}
