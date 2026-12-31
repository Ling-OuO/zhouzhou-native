//! Native console integration for the lyrics overlay (`/lyrics-overlay`).
//!
//! Automatic UI updates never reach the external lyrics provider: they only
//! touch local endpoints (`/lyrics/config`, `/lyrics/sources`,
//! `/lyrics/preview`, `/lyrics/current?localOnly=1`). The only paths that may
//! query `/lyrics/current` with provider fallback are explicit user clicks on
//! 「刷新歌词状态」/「查询当前歌曲歌词」.
use super::{
    generated::{LyricCandidateRow, LyricPresetRow, LyricRow, OverlayDraft},
    set_notice, ConsoleWindow,
};
use crate::{
    backend::unix_time_ms,
    bridge::ConsoleBridge,
    error::ConsoleError,
    lyrics::{
        lyrics_preset_url, snapshot_matches_current, snapshot_matches_resolve_target,
        LyricLineData, LyricsCatalogData, LyricsImportInput, LyricsImportReceipt, LyricsPanelData,
        LyricsPreviewMode, LyricsResolveRequest, LyricsSnapshot, FIXTURE_IMPORT_TEXT,
    },
    model::ConsoleSnapshot,
};
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::Instant,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CurrentRef {
    session_id: String,
    item_id: String,
    song_id: Option<String>,
    title: String,
    artist: Option<String>,
    duration_ms: Option<u64>,
    revision: u64,
}

impl CurrentRef {
    fn from_snapshot(snapshot: &ConsoleSnapshot) -> Self {
        match snapshot.current.as_ref() {
            Some(current) => Self {
                session_id: snapshot.session_id.clone(),
                item_id: current.id.clone(),
                song_id: current.song_id.clone(),
                title: current.title.clone(),
                artist: current.artist.clone(),
                duration_ms: snapshot
                    .duration_sec
                    .filter(|seconds| *seconds > 0)
                    .and_then(|seconds| seconds.checked_mul(1000)),
                revision: snapshot.revision,
            },
            None => Self::default(),
        }
    }

    fn has_song(&self) -> bool {
        !self.item_id.is_empty() || !self.title.is_empty()
    }

    fn token(&self) -> RequestToken {
        RequestToken {
            session_id: self.session_id.clone(),
            item_id: self.item_id.clone(),
            song_id: self.song_id.clone(),
            title: self.title.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RequestToken {
    session_id: String,
    item_id: String,
    song_id: Option<String>,
    title: String,
}

impl RequestToken {
    fn matches(&self, current: &CurrentRef) -> bool {
        self.session_id == current.session_id
            && self.item_id == current.item_id
            && self.song_id == current.song_id
            && self.title == current.title
    }

    fn matches_resolve_result(&self, current: &CurrentRef, request: &LyricsResolveRequest) -> bool {
        self.session_id == current.session_id
            && self.item_id == current.item_id
            && self.title == current.title
            && (self.song_id == current.song_id
                || current.song_id.as_deref() == Some(request.candidate_song_id.as_str()))
            && current.revision >= request.expected_revision
    }

    fn label(&self) -> String {
        if self.title.trim().is_empty() {
            self.item_id.clone()
        } else {
            self.title.clone()
        }
    }
}

#[derive(Clone, Debug)]
struct PendingResolve {
    generation: u64,
    token: RequestToken,
    candidate_song_id: String,
    expected_revision: u64,
}

impl PendingResolve {
    fn matches_binding_ack(&self, previous: &CurrentRef, next: &CurrentRef) -> bool {
        self.token.session_id == next.session_id
            && self.token.item_id == next.item_id
            && self.token.title == next.title
            && self.token.song_id.as_deref() == previous.song_id.as_deref()
            && next.song_id.as_deref() == Some(self.candidate_song_id.as_str())
            && next.revision >= self.expected_revision
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelAnnounce {
    None,
    Refresh,
    CandidatePreview,
}

enum JobRequest {
    Init {
        generation: u64,
    },
    Catalog {
        generation: u64,
    },
    Panel {
        generation: u64,
        mode: LyricsPreviewMode,
        local_only: bool,
        candidate: Option<String>,
        token: Option<RequestToken>,
        announce: PanelAnnounce,
    },
    Import {
        generation: u64,
        token: RequestToken,
        candidate: Option<String>,
        input: LyricsImportInput,
    },
    Resolve {
        generation: u64,
        token: RequestToken,
        request: LyricsResolveRequest,
    },
}

impl JobRequest {
    fn generation(&self) -> u64 {
        match self {
            Self::Init { generation }
            | Self::Catalog { generation }
            | Self::Panel { generation, .. }
            | Self::Import { generation, .. }
            | Self::Resolve { generation, .. } => *generation,
        }
    }
}

enum JobResult {
    Init {
        catalog: Result<LyricsCatalogData, ConsoleError>,
        fixture: Result<LyricsPanelData, ConsoleError>,
    },
    Catalog(Result<LyricsCatalogData, ConsoleError>),
    Panel {
        mode: LyricsPreviewMode,
        candidate: Option<String>,
        token: Option<RequestToken>,
        announce: PanelAnnounce,
        result: Result<LyricsPanelData, ConsoleError>,
    },
    Import {
        token: RequestToken,
        result: Result<(LyricsImportReceipt, Result<LyricsPanelData, ConsoleError>), ConsoleError>,
    },
    Resolve {
        token: RequestToken,
        request: LyricsResolveRequest,
        result: Result<LyricsSnapshot, ConsoleError>,
    },
}

struct JobMessage {
    generation: u64,
    result: JobResult,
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
    selected_candidate: Option<String>,
    candidate_written_back: bool,
    candidate_writeback_note: String,
    draft_owner: Option<RequestToken>,
    draft_frozen: bool,
    busy: bool,
    pending_jobs: usize,
    request_generation: u64,
    pending_resolve: Option<PendingResolve>,
    bridge: Option<Arc<dyn ConsoleBridge>>,
    request_tx: Option<Sender<JobRequest>>,
    result_rx: Option<Receiver<JobMessage>>,
    applied_lyrics_revision: u64,
    lines_version: u64,
    rendered_lines_version: u64,
    line_model_builds: u64,
    candidates_signature: String,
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
    // Lyric documents are sorted by start time by every parser (LRC, TTML,
    // local import), so binary search keeps per-tick work O(log n) even for
    // 4000-line documents.
    let after = lines.partition_point(|line| line.start_ms <= time);
    if after == 0 {
        return -1;
    }
    let index = after - 1;
    let line = &lines[index];
    let end = if line.end_ms > line.start_ms {
        line.end_ms
    } else {
        lines
            .get(index + 1)
            .map(|next| next.start_ms)
            .unwrap_or(u64::MAX)
    };
    if time >= line.start_ms && time < end {
        index as i32
    } else {
        -1
    }
}

fn clipboard_copy(text: &str) -> bool {
    use slint::platform::Clipboard::DefaultClipboard;

    slint::private_unstable_api::ensure_context().is_ok_and(|context| {
        let platform = context.platform();
        platform.set_clipboard_text(text, DefaultClipboard);
        platform.clipboard_text(DefaultClipboard).as_deref() == Some(text)
    })
}

struct DisplayData<'a> {
    title: String,
    meta: String,
    source: String,
    status: String,
    duration: String,
    empty: String,
    fixture: bool,
    lines: &'a [LyricLineData],
    loop_total_ms: Option<u64>,
}

fn matching_current_panel(state: &LyricsState) -> Option<&LyricsSnapshot> {
    state.current_panel.as_ref().filter(|snapshot| {
        state.current.has_song()
            && snapshot_matches_current(
                snapshot,
                &state.current.session_id,
                &state.current.item_id,
                state.current.song_id.as_deref(),
                &state.current.title,
            )
    })
}

fn display_data(state: &LyricsState) -> DisplayData<'_> {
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
                    lines: snapshot.lines.as_slice(),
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
                lines: &[],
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
            if let Some(snapshot) = matching_current_panel(state) {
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
                    lines: snapshot.lines.as_slice(),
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
                    lines: &[],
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

fn apply_catalog(state: &mut LyricsState, result: Result<LyricsCatalogData, ConsoleError>) {
    match result {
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
}

fn apply_preview_panel(state: &mut LyricsState, mode: LyricsPreviewMode, panel: LyricsPanelData) {
    state.panel = Some(panel);
    state.preview_mode = mode;
    state.preview_error = None;
    state.active_index = -1;
    state.lines_version = state.lines_version.wrapping_add(1);
    if mode == LyricsPreviewMode::Fixture {
        state.fixture_started = Some(Instant::now());
    }
}

fn ensure_worker(state: &mut LyricsState, bridge: &Arc<dyn ConsoleBridge>) {
    if state.request_tx.is_some() {
        return;
    }
    let (request_tx, request_rx) = mpsc::channel::<JobRequest>();
    let (result_tx, result_rx) = mpsc::channel::<JobMessage>();
    let worker_bridge = Arc::clone(bridge);
    let spawned = std::thread::Builder::new()
        .name("zhouzhou-lyrics".to_string())
        .spawn(move || {
            while let Ok(request) = request_rx.recv() {
                let generation = request.generation();
                let result = execute_job(worker_bridge.as_ref(), request);
                if result_tx.send(JobMessage { generation, result }).is_err() {
                    break;
                }
            }
        });
    match spawned {
        Ok(_) => {
            state.request_tx = Some(request_tx);
            state.result_rx = Some(result_rx);
        }
        Err(error) => {
            state.service_error = Some(format!("无法启动歌词后台任务：{error}"));
        }
    }
}

fn dispatch(state: &mut LyricsState, bridge: &Arc<dyn ConsoleBridge>, request: JobRequest) {
    ensure_worker(state, bridge);
    let sent = state
        .request_tx
        .as_ref()
        .is_some_and(|tx| tx.send(request).is_ok());
    if sent {
        state.pending_jobs += 1;
        state.busy = true;
    } else {
        state.request_tx = None;
        state.result_rx = None;
        state.pending_jobs = 0;
        state.busy = false;
        state.service_error = Some("歌词后台任务通道不可用".to_string());
    }
}

fn request_catalog(state: &mut LyricsState, bridge: &Arc<dyn ConsoleBridge>) {
    state.request_generation = state.request_generation.wrapping_add(1);
    let generation = state.request_generation;
    dispatch(state, bridge, JobRequest::Catalog { generation });
}

fn ensure_preview_panel(state: &mut LyricsState) {
    if state.catalog.is_none()
        || state.busy
        || state.panel.is_some()
        || state.preview_mode == LyricsPreviewMode::Current
    {
        return;
    }
    let Some(bridge) = state.bridge.clone() else {
        return;
    };
    let mode = state.preview_mode;
    state.request_generation = state.request_generation.wrapping_add(1);
    let generation = state.request_generation;
    dispatch(
        state,
        &bridge,
        JobRequest::Panel {
            generation,
            mode,
            local_only: false,
            candidate: None,
            token: None,
            announce: PanelAnnounce::None,
        },
    );
}

fn execute_job(bridge: &dyn ConsoleBridge, request: JobRequest) -> JobResult {
    match request {
        JobRequest::Init { .. } => {
            let catalog = bridge.lyrics_catalog();
            let fixture = bridge.lyrics_panel(LyricsPreviewMode::Fixture, false, unix_time_ms());
            JobResult::Init { catalog, fixture }
        }
        JobRequest::Catalog { .. } => JobResult::Catalog(bridge.lyrics_catalog()),
        JobRequest::Panel {
            mode,
            local_only,
            candidate,
            token,
            announce,
            ..
        } => {
            let result = match candidate.as_deref() {
                Some(candidate) => bridge.lyrics_panel_for_candidate(
                    mode,
                    local_only,
                    Some(candidate),
                    unix_time_ms(),
                ),
                None => bridge.lyrics_panel(mode, local_only, unix_time_ms()),
            };
            JobResult::Panel {
                mode,
                candidate,
                token,
                announce,
                result,
            }
        }
        JobRequest::Import {
            token,
            candidate,
            input,
            ..
        } => {
            let result = bridge.import_lyrics(input, unix_time_ms()).map(|receipt| {
                let panel = match candidate.as_deref() {
                    Some(candidate) => bridge.lyrics_panel_for_candidate(
                        LyricsPreviewMode::Current,
                        true,
                        Some(candidate),
                        unix_time_ms(),
                    ),
                    None => bridge.lyrics_panel(LyricsPreviewMode::Current, true, unix_time_ms()),
                };
                (receipt, panel)
            });
            JobResult::Import { token, result }
        }
        JobRequest::Resolve { token, request, .. } => {
            let result = bridge.resolve_lyrics_candidate(&request, unix_time_ms());
            JobResult::Resolve {
                token,
                request,
                result,
            }
        }
    }
}

fn apply_job_result(ui: &ConsoleWindow, state: &mut LyricsState, message: JobMessage) -> bool {
    let generation = message.generation;
    let generation_ok = generation == state.request_generation;
    if matches!(
        &message.result,
        JobResult::Panel { .. } | JobResult::Resolve { .. }
    ) && !generation_ok
    {
        return false;
    }
    match message.result {
        JobResult::Init { catalog, fixture } => {
            let catalog_ok = catalog.is_ok();
            apply_catalog(state, catalog);
            if let Ok(panel) = fixture {
                if state.panel.is_none() && state.preview_mode == LyricsPreviewMode::Fixture {
                    apply_preview_panel(state, LyricsPreviewMode::Fixture, panel);
                }
            }
            if catalog_ok {
                ensure_preview_panel(state);
            }
            true
        }
        JobResult::Catalog(result) => {
            let catalog_ok = result.is_ok();
            apply_catalog(state, result);
            if catalog_ok {
                ensure_preview_panel(state);
            }
            true
        }
        JobResult::Panel {
            mode,
            candidate,
            token,
            announce,
            result,
        } => {
            if let Some(candidate) = candidate.as_deref() {
                if state.selected_candidate.as_deref() != Some(candidate) {
                    return false;
                }
            }
            if mode == LyricsPreviewMode::Current {
                if let Some(token) = token.as_ref() {
                    if !token.matches(&state.current) {
                        return false;
                    }
                }
                if !state.current.has_song() {
                    state.current_panel = None;
                    state.preview_error = None;
                    state.lines_version = state.lines_version.wrapping_add(1);
                    return true;
                }
                match result {
                    Ok(panel) => {
                        if !snapshot_matches_current(
                            &panel.snapshot,
                            &state.current.session_id,
                            &state.current.item_id,
                            state.current.song_id.as_deref(),
                            &state.current.title,
                        ) {
                            state.current_panel = None;
                            state.panel = None;
                            state.preview_mode = LyricsPreviewMode::Current;
                            state.preview_error =
                                Some("当前曲目已切换，旧歌词已丢弃，请刷新".to_string());
                            state.lines_version = state.lines_version.wrapping_add(1);
                            if announce == PanelAnnounce::Refresh {
                                state.import_status =
                                    "刷新歌词状态失败：当前曲目已切换，旧歌词已丢弃".to_string();
                                set_notice(ui, "当前曲目已切换，旧歌词已丢弃，请刷新", true);
                            }
                            return true;
                        }
                        let lyrics_revision = panel.snapshot.lyrics_revision;
                        state.current_panel = Some(panel.snapshot);
                        state.panel = None;
                        state.preview_mode = LyricsPreviewMode::Current;
                        state.preview_error = None;
                        state.active_index = -1;
                        state.lines_version = state.lines_version.wrapping_add(1);
                        state.applied_lyrics_revision = lyrics_revision;
                        match announce {
                            PanelAnnounce::Refresh => {
                                let (status_label, source_label) = {
                                    let snapshot =
                                        state.current_panel.as_ref().expect("panel applied");
                                    (snapshot.status_label.clone(), snapshot.source.label.clone())
                                };
                                state.import_status = format!(
                                    "歌词状态已刷新：{status_label}（来源：{source_label}）"
                                );
                                set_notice(ui, &format!("歌词状态已刷新：{status_label}"), false);
                            }
                            PanelAnnounce::CandidatePreview => {
                                let selected = state.selected_candidate.clone().unwrap_or_default();
                                let label = {
                                    let snapshot =
                                        state.current_panel.as_ref().expect("panel applied");
                                    snapshot
                                        .candidates
                                        .iter()
                                        .find(|candidate| candidate.song_id == selected)
                                        .map(|candidate| match candidate.artist.as_deref() {
                                            Some(artist) if !artist.is_empty() => {
                                                format!("{} · {}", candidate.title, artist)
                                            }
                                            _ => candidate.title.clone(),
                                        })
                                        .unwrap_or(selected)
                                };
                                state.candidate_written_back = false;
                                state.candidate_writeback_note.clear();
                                state.import_status = format!(
                                    "已只读预览候选：{label}（未绑定、未写回；点击「绑定并补全」会持久绑定当前队列项，并补全所选曲目缺失元数据）"
                                );
                                set_notice(ui, "已只读预览候选（未写回）", false);
                            }
                            PanelAnnounce::None => {}
                        }
                    }
                    Err(error) => {
                        state.preview_error = Some(error.diagnostic_text());
                        match announce {
                            PanelAnnounce::Refresh => {
                                state.import_status =
                                    format!("刷新歌词状态失败：{}", error.diagnostic_text());
                                set_notice(ui, &error.diagnostic_text(), true);
                            }
                            PanelAnnounce::CandidatePreview => {
                                state.import_status =
                                    format!("候选预览失败：{}", error.diagnostic_text());
                                set_notice(ui, &error.diagnostic_text(), true);
                            }
                            PanelAnnounce::None => {}
                        }
                    }
                }
                true
            } else {
                if state.preview_mode != mode {
                    return false;
                }
                match result {
                    Ok(panel) => apply_preview_panel(state, mode, panel),
                    Err(error) => {
                        state.panel = None;
                        state.preview_error = Some(error.diagnostic_text());
                        state.lines_version = state.lines_version.wrapping_add(1);
                    }
                }
                true
            }
        }
        JobResult::Import { token, result } => {
            if !token.matches(&state.current) {
                return false;
            }
            match result {
                Ok((receipt, panel_result)) => {
                    state.import_status = receipt.message.clone();
                    state.draft_frozen = false;
                    match panel_result {
                        Ok(panel) => {
                            if snapshot_matches_current(
                                &panel.snapshot,
                                &state.current.session_id,
                                &state.current.item_id,
                                state.current.song_id.as_deref(),
                                &state.current.title,
                            ) {
                                let lyrics_revision = panel.snapshot.lyrics_revision;
                                state.current_panel = Some(panel.snapshot);
                                state.panel = None;
                                state.preview_mode = LyricsPreviewMode::Current;
                                state.preview_error = None;
                                state.active_index = -1;
                                state.lines_version = state.lines_version.wrapping_add(1);
                                state.applied_lyrics_revision = lyrics_revision;
                                set_notice(ui, &receipt.message, false);
                            } else {
                                state.import_status =
                                    format!("{}；但当前曲目已切换，旧歌词已丢弃", receipt.message);
                                set_notice(ui, "当前曲目已切换，导入结果未显示到新歌曲", true);
                            }
                        }
                        Err(error) => {
                            state.import_status = format!(
                                "{}；但读取本地歌词失败：{}",
                                receipt.message,
                                error.diagnostic_text()
                            );
                            set_notice(ui, &error.diagnostic_text(), true);
                        }
                    }
                }
                Err(error) => {
                    state.import_status = format!("导入失败：{}", error.diagnostic_text());
                    set_notice(ui, &error.diagnostic_text(), true);
                }
            }
            true
        }
        JobResult::Resolve {
            token,
            request,
            result,
        } => {
            if state
                .pending_resolve
                .as_ref()
                .is_some_and(|pending| pending.generation == generation)
            {
                state.pending_resolve = None;
            }
            if !token.matches_resolve_result(&state.current, &request) {
                return false;
            }
            match result {
                Ok(snapshot) => {
                    if !snapshot_matches_resolve_target(&snapshot, &request) {
                        state.import_status = "候选绑定结果与请求目标不一致，已丢弃".to_string();
                        set_notice(ui, "候选绑定结果与请求目标不一致，已丢弃", true);
                        return true;
                    }
                    let candidate = snapshot
                        .song
                        .as_ref()
                        .and_then(|song| song.song_id.clone())
                        .unwrap_or_else(|| request.candidate_song_id.clone());
                    let label = snapshot
                        .candidates
                        .iter()
                        .find(|item| item.song_id == candidate)
                        .map(|item| match item.artist.as_deref() {
                            Some(artist) if !artist.is_empty() => {
                                format!("{} · {}", item.title, artist)
                            }
                            _ => item.title.clone(),
                        })
                        .or_else(|| {
                            snapshot
                                .song
                                .as_ref()
                                .map(|song| match song.artist.as_deref() {
                                    Some(artist) if !artist.is_empty() => {
                                        format!("{} · {}", song.title, artist)
                                    }
                                    _ => song.title.clone(),
                                })
                        })
                        .unwrap_or_else(|| candidate.clone());
                    let lyrics_revision = snapshot.lyrics_revision;
                    let writeback_note = match (snapshot.binding_saved, snapshot.metadata_saved) {
                        (true, true) => format!(
                            "已将当前队列歌曲绑定到 {label}（songId={candidate}），并补全所选曲目缺失元数据"
                        ),
                        (true, false) if snapshot.metadata_warning.is_some() => format!(
                            "已将当前队列歌曲绑定到 {label}（songId={candidate}）；元数据未写回：{}",
                            snapshot.metadata_warning.as_deref().unwrap_or_default()
                        ),
                        (true, false) => format!(
                            "已将当前队列歌曲绑定到 {label}（songId={candidate}）；没有可写回的缺失元数据，未修改曲库"
                        ),
                        (false, true) => format!(
                            "队列绑定未新增变更（bindingSaved=false）；已为 {label}（songId={candidate}）补全缺失元数据"
                        ),
                        (false, false) if snapshot.metadata_warning.is_some() => format!(
                            "队列绑定未新增变更（bindingSaved=false），{label}（songId={candidate}）元数据未写回：{}",
                            snapshot.metadata_warning.as_deref().unwrap_or_default()
                        ),
                        (false, false) => format!(
                            "队列绑定未新增变更（bindingSaved=false）；{label}（songId={candidate}）没有可写回的缺失元数据，未修改曲库"
                        ),
                    };
                    let old_identity = state.current.clone();
                    if snapshot.binding_saved {
                        if let Some(bound_song_id) =
                            snapshot.song.as_ref().and_then(|song| song.song_id.clone())
                        {
                            state.current.song_id = Some(bound_song_id);
                        }
                    }
                    state.current.revision = snapshot.revision;
                    if state
                        .draft_owner
                        .as_ref()
                        .is_some_and(|owner| owner.matches(&old_identity))
                    {
                        state.draft_owner = Some(state.current.token());
                    }
                    state.selected_candidate = Some(candidate.clone());
                    state.candidate_written_back = snapshot.metadata_saved;
                    state.candidate_writeback_note = writeback_note.clone();
                    state.current_panel = Some(snapshot);
                    state.panel = None;
                    state.preview_mode = LyricsPreviewMode::Current;
                    state.preview_error = None;
                    state.active_index = -1;
                    state.lines_version = state.lines_version.wrapping_add(1);
                    state.applied_lyrics_revision = lyrics_revision;
                    state.import_status = writeback_note;
                    set_notice(
                        ui,
                        if state.candidate_written_back {
                            "已绑定候选并写回缺失元数据"
                        } else {
                            "已绑定候选，未写回元数据"
                        },
                        false,
                    );
                }
                Err(error) => {
                    state.import_status = format!("候选绑定失败：{}", error.diagnostic_text());
                    set_notice(ui, &error.diagnostic_text(), true);
                }
            }
            true
        }
    }
}

pub(super) fn pump(ui: &ConsoleWindow) {
    let state = state_handle();
    let mut current = state.borrow_mut();
    let mut messages = Vec::new();
    if let Some(rx) = current.result_rx.as_ref() {
        loop {
            match rx.try_recv() {
                Ok(message) => messages.push(message),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    current.result_rx = None;
                    current.request_tx = None;
                    current.pending_jobs = 0;
                    current.busy = false;
                    break;
                }
            }
        }
    }
    if messages.is_empty() {
        return;
    }
    let mut changed = false;
    for message in messages {
        current.pending_jobs = current.pending_jobs.saturating_sub(1);
        changed |= apply_job_result(ui, &mut current, message);
    }
    if current.pending_jobs == 0 {
        current.busy = false;
        changed = true;
    }
    if changed {
        render(ui, &mut current);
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
                "本地歌词服务已连接（配置可用，非来源健康探测）".to_string(),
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
                        &state.current.session_id,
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
                    let status = state
                        .preview_error
                        .clone()
                        .unwrap_or_else(|| "未查询（不会自动请求第三方来源）".to_string());
                    ("尚未查询".to_string(), status, duration_text.clone())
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

    if draft.get_lyrics_busy() != state.busy {
        draft.set_lyrics_busy(state.busy);
    }
    let draft_owner_text = state
        .draft_owner
        .as_ref()
        .map(RequestToken::label)
        .unwrap_or_default();
    sync_text!(
        draft,
        get_lyrics_draft_owner,
        set_lyrics_draft_owner,
        draft_owner_text
    );
    if draft.get_lyrics_draft_frozen() != state.draft_frozen {
        draft.set_lyrics_draft_frozen(state.draft_frozen);
    }

    let (candidate_status, candidate_rows, attempt_summary, attempt_detail) =
        match matching_current_panel(state) {
            Some(snapshot) => {
                let selected = state.selected_candidate.clone().or_else(|| {
                    snapshot
                        .candidates
                        .iter()
                        .find(|candidate| candidate.selected)
                        .map(|candidate| candidate.song_id.clone())
                });
                let selected_label = selected.as_deref().and_then(|selected_id| {
                    snapshot
                        .candidates
                        .iter()
                        .find(|candidate| candidate.song_id == selected_id)
                        .map(|candidate| match candidate.artist.as_deref() {
                            Some(artist) if !artist.is_empty() => {
                                format!("{} · {}", candidate.title, artist)
                            }
                            _ => candidate.title.clone(),
                        })
                });
                let candidate_status = if !state.candidate_writeback_note.is_empty() {
                    state.candidate_writeback_note.clone()
                } else if snapshot.binding_status == "ambiguous" {
                    format!(
                        "同名歌曲待选择（{} 个候选）：可只读预览，不会自动选取；确认后点击「绑定并补全」。",
                        snapshot.candidates.len()
                    )
                } else if let Some(label) = selected_label.as_deref() {
                    if state.candidate_written_back {
                        format!(
                            "已绑定并写回所选曲目元数据：{label}（songId={}）",
                            selected.as_deref().unwrap_or_default()
                        )
                    } else {
                        format!(
                            "只读预览候选：{label}（未绑定、未写回；点击「绑定并补全」会持久绑定当前队列项，并补全所选曲目缺失元数据）"
                        )
                    }
                } else {
                    String::new()
                };
                let candidate_rows = snapshot
                    .candidates
                    .iter()
                    .map(|candidate| {
                        let is_selected = selected.as_deref() == Some(candidate.song_id.as_str())
                            || (selected.is_none() && candidate.selected);
                        (candidate.clone(), is_selected)
                    })
                    .collect::<Vec<_>>();
                let attempt_detail = snapshot
                    .attempts
                    .iter()
                    .take(12)
                    .map(|attempt| {
                        let detail = attempt
                            .detail
                            .as_deref()
                            .filter(|detail| !detail.is_empty())
                            .map(|detail| format!("（{detail}）"))
                            .unwrap_or_default();
                        format!(
                            "{} / {}：{}{} · {}ms",
                            attempt.stage,
                            attempt.provider,
                            attempt.status,
                            detail,
                            attempt.elapsed_ms
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    candidate_status,
                    candidate_rows,
                    snapshot.attempt_summary.clone(),
                    attempt_detail,
                )
            }
            None => (String::new(), Vec::new(), String::new(), String::new()),
        };
    let candidates_signature = candidate_rows
        .iter()
        .map(|(candidate, is_selected)| {
            format!(
                "{}|{}|{}|{}|{}",
                candidate.song_id,
                candidate.title,
                candidate.artist.clone().unwrap_or_default(),
                candidate.duration_ms.unwrap_or(0),
                is_selected
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    if candidates_signature != state.candidates_signature {
        let rows = candidate_rows
            .iter()
            .map(|(candidate, is_selected)| LyricCandidateRow {
                song_id: candidate.song_id.clone().into(),
                title: candidate.title.clone().into(),
                artist: candidate.artist.clone().unwrap_or_default().into(),
                duration: candidate
                    .duration_ms
                    .filter(|duration| *duration > 0)
                    .map(|duration| crate::model::format_duration(duration as i64))
                    .unwrap_or_default()
                    .into(),
                selected: *is_selected,
            })
            .collect::<Vec<_>>();
        draft.set_lyrics_candidates(ModelRc::new(VecModel::from(rows)));
        state.candidates_signature = candidates_signature;
    }
    sync_text!(
        draft,
        get_lyrics_candidate_status,
        set_lyrics_candidate_status,
        candidate_status
    );
    sync_text!(
        draft,
        get_lyrics_attempt_summary,
        set_lyrics_attempt_summary,
        attempt_summary
    );
    sync_text!(
        draft,
        get_lyrics_attempt_detail,
        set_lyrics_attempt_detail,
        attempt_detail
    );

    let lines_changed = state.lines_version != state.rendered_lines_version;
    let (active, rows_to_set) = {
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
        let active = match state.preview_mode {
            LyricsPreviewMode::Empty => -1,
            LyricsPreviewMode::Fixture => {
                let time_ms = state
                    .fixture_started
                    .map(|started| started.elapsed().as_millis().min(u64::MAX as u128) as u64)
                    .unwrap_or(0);
                active_index_for(display.lines, time_ms, display.loop_total_ms)
            }
            LyricsPreviewMode::Current => {
                active_index_for(display.lines, state.playback_ms.max(0) as u64, None)
            }
        };
        let rows = lines_changed.then(|| {
            display
                .lines
                .iter()
                .map(|line| LyricRow {
                    text: line.text.clone().into(),
                    translation: line.translation.clone().into(),
                    start_label: format_start_label(line.start_ms).into(),
                    timed: line.end_ms > line.start_ms || line.start_ms > 0,
                })
                .collect::<Vec<_>>()
        });
        (active, rows)
    };
    if let Some(rows) = rows_to_set {
        draft.set_lyrics_lines(ModelRc::new(VecModel::from(rows)));
        state.rendered_lines_version = state.lines_version;
        state.line_model_builds = state.line_model_builds.wrapping_add(1);
        state.active_index = -1;
    }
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
            bridge: Some(Arc::clone(&bridge)),
            request_generation: 1,
            ..LyricsState::default()
        };
        let generation = current.request_generation;
        dispatch(&mut current, &bridge, JobRequest::Init { generation });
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
                if current.catalog.is_none() && !current.busy {
                    request_catalog(&mut current, &bridge);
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
            if current.catalog.is_none() && !current.busy {
                request_catalog(&mut current, &bridge);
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
            if current.catalog.is_none() && !current.busy {
                request_catalog(&mut current, &bridge);
            }
            // "current" here is local-only: it never calls the external provider.
            let local_only = target == LyricsPreviewMode::Current;
            current.preview_mode = target;
            current.request_generation = current.request_generation.wrapping_add(1);
            let generation = current.request_generation;
            let token = (target == LyricsPreviewMode::Current).then(|| current.current.token());
            let candidate = (target == LyricsPreviewMode::Current)
                .then(|| current.selected_candidate.clone())
                .flatten();
            dispatch(
                &mut current,
                &bridge,
                JobRequest::Panel {
                    generation,
                    mode: target,
                    local_only,
                    candidate,
                    token,
                    announce: PanelAnnounce::None,
                },
            );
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
            if current.catalog.is_none() && !current.busy {
                request_catalog(&mut current, &bridge);
            }
            if !current.current.has_song() || current.current.item_id.is_empty() {
                current.import_status = "当前没有歌曲，无法查询歌词".to_string();
                render(&ui, &mut current);
                set_notice(&ui, "当前没有歌曲，无法查询歌词", true);
                return;
            }
            current.request_generation = current.request_generation.wrapping_add(1);
            let generation = current.request_generation;
            let token = current.current.token();
            let candidate = current.selected_candidate.clone();
            current.import_status = "正在后台查询当前歌曲歌词…".to_string();
            dispatch(
                &mut current,
                &bridge,
                JobRequest::Panel {
                    generation,
                    mode: LyricsPreviewMode::Current,
                    local_only: false,
                    candidate,
                    token: Some(token),
                    announce: PanelAnnounce::Refresh,
                },
            );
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
            if current.draft_frozen
                || current
                    .draft_owner
                    .as_ref()
                    .is_some_and(|owner| !owner.matches(&current.current))
            {
                let owner = current
                    .draft_owner
                    .as_ref()
                    .map(RequestToken::label)
                    .unwrap_or_else(|| "其他歌曲".to_string());
                current.import_status = format!(
                    "导入草稿属于「{owner}」，不会写入当前歌曲「{}」；请切回原歌曲或点击「改绑到当前歌曲」",
                    current.current.title
                );
                render(&ui, &mut current);
                set_notice(&ui, "已保留原歌曲的导入草稿，未写入当前歌曲", true);
                return;
            }
            let token = current.current.token();
            current.draft_owner = Some(token.clone());
            current.draft_frozen = false;
            let input = LyricsImportInput {
                session_id: current.current.session_id.clone(),
                item_id: current.current.item_id.clone(),
                song_id: current.current.song_id.clone(),
                title: current.current.title.clone(),
                artist: current.current.artist.clone(),
                text,
                filename: (!filename.trim().is_empty()).then(|| filename.trim().to_string()),
            };
            current.request_generation = current.request_generation.wrapping_add(1);
            let generation = current.request_generation;
            let candidate = current.selected_candidate.clone();
            current.import_status = "正在后台保存本地歌词…".to_string();
            dispatch(
                &mut current,
                &bridge,
                JobRequest::Import {
                    generation,
                    token,
                    candidate,
                    input,
                },
            );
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
                        if current.current.has_song() {
                            current.draft_owner = Some(current.current.token());
                            current.draft_frozen = false;
                        }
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
            if current.current.has_song() {
                current.draft_owner = Some(current.current.token());
                current.draft_frozen = false;
            }
            current.import_status =
                "已填入原创虚构测试 LRC（仅本地测试，不含外部歌词）".to_string();
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let weak = ui.as_weak();
        draft.on_lyrics_import_text_edited(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut current = state.borrow_mut();
            if current.current.has_song() {
                match current.draft_owner.as_ref() {
                    None => {
                        current.draft_owner = Some(current.current.token());
                        current.draft_frozen = false;
                    }
                    Some(owner) if owner.matches(&current.current) => {
                        current.draft_frozen = false;
                    }
                    Some(_) => {
                        // A frozen draft from another song stays frozen until the
                        // user explicitly rebinds it.
                    }
                }
            }
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let weak = ui.as_weak();
        draft.on_rebind_lyrics_draft(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut current = state.borrow_mut();
            if !current.current.has_song() || current.current.item_id.is_empty() {
                set_notice(&ui, "当前没有歌曲，无法改绑草稿", true);
                return;
            }
            current.draft_owner = Some(current.current.token());
            current.draft_frozen = false;
            current.import_status = format!(
                "已将导入草稿改绑到当前歌曲：{}（尚未导入，点击「导入到当前歌曲」后生效）",
                current.current.title
            );
            render(&ui, &mut current);
            set_notice(&ui, "已将导入草稿改绑到当前歌曲", false);
        });
    }

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_select_lyrics_candidate(move |song_id| {
            let Some(ui) = weak.upgrade() else { return };
            let candidate = song_id.to_string();
            let mut current = state.borrow_mut();
            if !current.current.has_song() {
                set_notice(&ui, "当前没有歌曲，无法预览候选", true);
                return;
            }
            let known = matching_current_panel(&current)
                .map(|snapshot| {
                    snapshot
                        .candidates
                        .iter()
                        .any(|item| item.song_id == candidate)
                })
                .unwrap_or(false);
            if !known {
                set_notice(&ui, "所选候选不在当前同名候选中", true);
                return;
            }
            current.selected_candidate = Some(candidate.clone());
            current.candidate_written_back = false;
            current.candidate_writeback_note.clear();
            current.request_generation = current.request_generation.wrapping_add(1);
            let generation = current.request_generation;
            let token = current.current.token();
            current.import_status = "正在后台只读预览所选候选（不会绑定或写回）…".to_string();
            dispatch(
                &mut current,
                &bridge,
                JobRequest::Panel {
                    generation,
                    mode: LyricsPreviewMode::Current,
                    local_only: false,
                    candidate: Some(candidate),
                    token: Some(token),
                    announce: PanelAnnounce::CandidatePreview,
                },
            );
            render(&ui, &mut current);
        });
    }

    {
        let state = Rc::clone(&state);
        let bridge = Arc::clone(&bridge);
        let weak = ui.as_weak();
        draft.on_resolve_lyrics_candidate(move |song_id| {
            let Some(ui) = weak.upgrade() else { return };
            let candidate = song_id.to_string();
            let mut current = state.borrow_mut();
            if !current.current.has_song() {
                set_notice(&ui, "当前没有歌曲，无法写回候选", true);
                return;
            }
            let known = matching_current_panel(&current)
                .map(|snapshot| {
                    snapshot
                        .candidates
                        .iter()
                        .any(|item| item.song_id == candidate)
                })
                .unwrap_or(false);
            if !known {
                set_notice(&ui, "所选候选不在当前同名候选中", true);
                return;
            }
            current.selected_candidate = Some(candidate.clone());
            current.candidate_written_back = false;
            current.candidate_writeback_note.clear();
            current.request_generation = current.request_generation.wrapping_add(1);
            let generation = current.request_generation;
            let token = current.current.token();
            let expected_revision = current.current.revision;
            let pending = PendingResolve {
                generation,
                token: token.clone(),
                candidate_song_id: candidate.clone(),
                expected_revision,
            };
            let request = LyricsResolveRequest {
                session_id: current.current.session_id.clone(),
                item_id: current.current.item_id.clone(),
                song_id: current.current.song_id.clone(),
                title: current.current.title.clone(),
                artist: current.current.artist.clone(),
                expected_revision,
                candidate_song_id: candidate,
                idempotency_key: format!(
                    "candidate-{}-{}-{}",
                    current.current.item_id,
                    song_id,
                    unix_time_ms()
                ),
            };
            current.pending_resolve = Some(pending);
            current.import_status = "正在后台绑定所选候选并补全缺失元数据…".to_string();
            dispatch(
                &mut current,
                &bridge,
                JobRequest::Resolve {
                    generation,
                    token,
                    request,
                },
            );
            render(&ui, &mut current);
        });
    }
}

pub(super) fn sync(ui: &ConsoleWindow, snapshot: &ConsoleSnapshot) {
    let state = state_handle();
    let mut current = state.borrow_mut();
    let previous = current.current.clone();
    let next = CurrentRef::from_snapshot(snapshot);
    let identity_changed = next.session_id != current.current.session_id
        || next.item_id != current.current.item_id
        || next.song_id != current.current.song_id
        || next.title != current.current.title
        || next.artist != current.current.artist;
    let binding_ack = identity_changed
        && current.pending_resolve.as_ref().is_some_and(|pending| {
            pending.generation == current.request_generation
                && pending.matches_binding_ack(&previous, &next)
        });
    current.current = next;
    if identity_changed {
        if !binding_ack {
            current.pending_resolve = None;
            current.request_generation = current.request_generation.wrapping_add(1);
        }
        // The current song changed: never keep lyrics that belong to the old song.
        current.current_panel = None;
        current.selected_candidate = None;
        current.candidate_written_back = false;
        current.candidate_writeback_note.clear();
        current.preview_error = None;
        current.active_index = -1;
        current.lines_version = current.lines_version.wrapping_add(1);
        if current.preview_mode == LyricsPreviewMode::Current {
            current.panel = None;
        }
        // Preserve a non-empty import draft across song switches, but freeze it
        // so it can never be written into a different song by accident.
        let text = ui.global::<OverlayDraft>().get_lyrics_import_text();
        if text.trim().is_empty() {
            current.draft_owner = None;
            current.draft_frozen = false;
        } else if let Some(owner) = current.draft_owner.as_ref() {
            current.draft_frozen = !owner.matches(&current.current);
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
    let (time_ms, loop_total) = match current.preview_mode {
        LyricsPreviewMode::Empty => return,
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
    };
    let next = {
        let lines: &[LyricLineData] = match current.preview_mode {
            LyricsPreviewMode::Fixture | LyricsPreviewMode::Empty => current
                .panel
                .as_ref()
                .map(|panel| panel.snapshot.lines.as_slice())
                .unwrap_or(&[]),
            LyricsPreviewMode::Current => current
                .current_panel
                .as_ref()
                .map(|snapshot| snapshot.lines.as_slice())
                .unwrap_or(&[]),
        };
        active_index_for(lines, time_ms, loop_total)
    };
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
        import_error: Option<ConsoleError>,
        imported: bool,
        picked: Option<PathBuf>,
        last_import: Option<LyricsImportInput>,
        panel_override: Option<LyricsSnapshot>,
        local_override: Option<LyricsSnapshot>,
        candidate_panels: std::collections::HashMap<String, LyricsSnapshot>,
        resolved: Vec<String>,
        resolve_requests: Vec<LyricsResolveRequest>,
        resolve_metadata_saved: bool,
        delay_ms: u64,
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

    fn pump_jobs(ui: &ConsoleWindow) {
        let deadline = Instant::now() + std::time::Duration::from_secs(15);
        loop {
            pump(ui);
            let pending = state_handle().borrow().pending_jobs;
            if pending == 0 {
                pump(ui);
                return;
            }
            assert!(
                Instant::now() < deadline,
                "lyrics worker did not finish in time"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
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
            "song": {"itemId": "item-1", "songId": "song-1", "rawSongId": "song-1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": 185000},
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
            "song": {"itemId": "item-1", "songId": "song-1", "rawSongId": "song-1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": 185000},
            "source": {"kind": "local-miss", "provider": "", "label": "本地未导入（未请求第三方来源）", "authorization": "none"},
            "lookup": {
                "duration": {"durationMs": 185000, "source": "library", "status": "known"},
                "lyricsStatus": "not_found",
                "lyrics": null,
                "attempts": [
                    {"stage": "lyrics", "provider": "local-import", "status": "not_found", "detail": "仅查询本地导入歌词，未调用第三方来源", "elapsedMs": 0}
                ]
            }
        }))
        .unwrap()
    }

    fn provider_snapshot() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {"itemId": "item-1", "songId": "song-1", "rawSongId": "song-1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": null},
            "source": {"kind": "provider", "provider": "amll-ttml-db", "label": "AMLL TTML DB（公共只读）", "authorization": "public-readonly"},
            "binding": {"status": "song_id", "rawSongId": "song-1", "songId": "song-1"},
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

    fn unique_inferred_snapshot() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {
                "itemId": "item-1",
                "songId": "lib-A",
                "rawSongId": null,
                "title": "晴天",
                "artist": "虚构歌手A",
                "creditArtist": "虚构歌手A",
                "durationMs": null
            },
            "source": {"kind": "local-import", "provider": "local-import", "label": "本地导入（仅本机）", "authorization": "local-user-file"},
            "binding": {"status": "title_artist", "rawSongId": null, "songId": "lib-A", "inferred": true},
            "lookup": {
                "duration": {"durationMs": null, "source": "unknown", "status": "unknown"},
                "lyricsStatus": "found",
                "lyrics": {"provider": "local-import", "lines": [
                    {"startMs": 0, "endMs": 4000, "text": "原创合成 · 晴天候选第一行"},
                    {"startMs": 4000, "endMs": 8000, "text": "只用于本地测试"}
                ]}
            }
        }))
        .unwrap()
    }

    fn ambiguous_snapshot() -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {
                "itemId": "item-1",
                "songId": null,
                "rawSongId": null,
                "title": "晴天",
                "artist": null,
                "creditArtist": "虚构歌手A",
                "durationMs": null
            },
            "source": {"kind": "ambiguous", "provider": "", "label": "同名歌曲待选择（未查询来源）", "authorization": "none"},
            "binding": {
                "status": "ambiguous",
                "rawSongId": null,
                "songId": null,
                "inferred": false,
                "writebackBlockedReason": "ambiguous-song-binding",
                "lookupBlockedReason": "ambiguous-song-binding",
                "candidates": [
                    {"songId": "lib-A", "title": "晴天", "artist": "虚构歌手A", "durationMs": 200000, "selected": false},
                    {"songId": "lib-B", "title": "晴天", "artist": "虚构歌手B", "durationMs": 210000, "selected": false}
                ]
            },
            "lookup": {
                "duration": {"durationMs": null, "source": "unknown", "status": "unknown"},
                "lyricsStatus": "not_found",
                "lyrics": null,
                "attempts": [
                    {"stage": "query", "provider": "library-binding", "status": "not_found", "detail": "ambiguous-song-binding", "elapsedMs": 0}
                ]
            }
        }))
        .unwrap()
    }

    fn candidate_snapshot(song_id: &str, artist: &str) -> LyricsSnapshot {
        parse_lyrics_snapshot(&json!({
            "ok": true,
            "fixture": false,
            "preview": false,
            "song": {
                "itemId": "item-1",
                "songId": song_id,
                "rawSongId": null,
                "title": "晴天",
                "artist": artist,
                "creditArtist": "虚构歌手A",
                "durationMs": 200000
            },
            "source": {"kind": "provider", "provider": "amll-ttml-db", "label": "AMLL TTML DB（公共只读）", "authorization": "public-readonly"},
            "binding": {
                "status": "selected_candidate",
                "rawSongId": null,
                "songId": song_id,
                "inferred": true,
                "selectedCandidateSongId": song_id,
                "candidates": [
                    {"songId": "lib-A", "title": "晴天", "artist": "虚构歌手A", "durationMs": 200000, "selected": song_id == "lib-A"},
                    {"songId": "lib-B", "title": "晴天", "artist": "虚构歌手B", "durationMs": 210000, "selected": song_id == "lib-B"}
                ]
            },
            "lookup": {
                "duration": {"durationMs": 200000, "source": "library", "status": "known"},
                "lyricsStatus": "found",
                "lyrics": {"provider": "amll-ttml-db", "lines": [
                    {"startMs": 0, "endMs": 4000, "text": format!("虚构候选 {song_id} 第一行")},
                    {"startMs": 4000, "endMs": 8000, "text": "原创合成歌词，非外部来源"}
                ]}
            }
        }))
        .unwrap()
    }

    impl ConsoleBridge for FakeBridge {
        fn snapshot(&self, _now_ms: i64) -> Result<ConsoleSnapshot, ConsoleError> {
            Ok(console_snapshot(
                "item-1",
                Some("song-1"),
                "虚构曲",
                185_000,
                0,
            ))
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
            let (snapshot, delay) = {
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
                    LyricsPreviewMode::Current => {
                        let override_snapshot = if local_only {
                            guard.local_override.clone()
                        } else {
                            guard.panel_override.clone()
                        };
                        match override_snapshot {
                            Some(snapshot) => snapshot,
                            None if local_only && guard.imported => local_snapshot_found(),
                            None if local_only => local_snapshot_missing(),
                            None => provider_snapshot(),
                        }
                    }
                };
                (snapshot, guard.delay_ms)
            };
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            Ok(LyricsPanelData {
                snapshot,
                presets: catalog().presets,
                sources: catalog().sources,
            })
        }

        fn lyrics_panel_for_candidate(
            &self,
            mode: LyricsPreviewMode,
            local_only: bool,
            candidate_song_id: Option<&str>,
            now_ms: i64,
        ) -> Result<LyricsPanelData, ConsoleError> {
            let Some(candidate) = candidate_song_id.map(str::trim).filter(|id| !id.is_empty())
            else {
                return self.lyrics_panel(mode, local_only, now_ms);
            };
            let (snapshot, delay) = {
                let mut guard = self.state.lock().unwrap();
                guard.calls.push(format!(
                    "panel:{}:{}:candidate={candidate}",
                    mode.as_str(),
                    local_only
                ));
                (
                    guard.candidate_panels.get(candidate).cloned(),
                    guard.delay_ms,
                )
            };
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            let snapshot = snapshot
                .ok_or_else(|| ConsoleError::new("candidate_not_found", "测试桥未配置该候选"))?;
            Ok(LyricsPanelData {
                snapshot,
                presets: catalog().presets,
                sources: catalog().sources,
            })
        }

        fn resolve_lyrics_candidate(
            &self,
            request: &LyricsResolveRequest,
            _now_ms: i64,
        ) -> Result<LyricsSnapshot, ConsoleError> {
            let (snapshot, delay) = {
                let mut guard = self.state.lock().unwrap();
                let candidate_song_id = request.candidate_song_id.as_str();
                guard.calls.push(format!("resolve:{candidate_song_id}"));
                guard.resolved.push(candidate_song_id.to_string());
                guard.resolve_requests.push(request.clone());
                let mut snapshot = guard
                    .candidate_panels
                    .get(candidate_song_id)
                    .cloned()
                    .ok_or_else(|| {
                        ConsoleError::new("candidate_not_found", "测试桥未配置该候选")
                    })?;
                if let Some(song) = snapshot.song.as_mut() {
                    song.session_id = request.session_id.clone();
                    song.item_id = request.item_id.clone();
                    song.song_id = Some(candidate_song_id.to_string());
                    song.raw_song_id = Some(candidate_song_id.to_string());
                    song.title = request.title.clone();
                }
                snapshot.binding_status = "selected_candidate".to_string();
                snapshot.binding_saved = true;
                snapshot.revision = request.expected_revision.saturating_add(1);
                snapshot.metadata_saved = guard.resolve_metadata_saved;
                for candidate in snapshot.candidates.iter_mut() {
                    candidate.selected = candidate.song_id == candidate_song_id;
                }
                (snapshot, guard.delay_ms)
            };
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            Ok(snapshot)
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
            if let Some(error) = guard.import_error.clone() {
                return Err(error);
            }
            guard.last_import = Some(input);
            guard.imported = true;
            Ok(LyricsImportReceipt {
                line_count: 4,
                timed: true,
                filename: Some("原创虚构测试.lrc".into()),
                lyrics_revision: 2,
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
        song_id: Option<&str>,
        title: &str,
        duration_ms: u64,
        song_ms: i64,
    ) -> ConsoleSnapshot {
        console_snapshot_in_session("", 0, item_id, song_id, title, duration_ms, song_ms)
    }

    fn console_snapshot_in_session(
        session_id: &str,
        revision: u64,
        item_id: &str,
        song_id: Option<&str>,
        title: &str,
        duration_ms: u64,
        song_ms: i64,
    ) -> ConsoleSnapshot {
        let view = json!({
            "sessionId": session_id,
            "revision": revision,
            "state": {
                "sessionId": session_id,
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
        assert!(draft.get_lyrics_busy());
        pump_jobs(&ui);
        assert!(!draft.get_lyrics_busy());

        assert!(draft.get_lyrics_service_ready());
        assert!(draft
            .get_lyrics_service_status()
            .as_str()
            .contains("本地歌词服务已连接"));
        assert!(draft
            .get_lyrics_service_status()
            .as_str()
            .contains("非来源健康探测"));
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
        pump_jobs(&ui);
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
        pump_jobs(&ui);

        draft.invoke_set_lyrics_preview_mode("empty".into());
        pump_jobs(&ui);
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
        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);
        assert!(draft.get_lyrics_display_fixture());

        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        assert_eq!(call_count(&state, "panel:current:true"), 1);
        assert_eq!(call_count(&state, "panel:current:false"), 0);
        assert_eq!(draft.get_lyrics_display_title().as_str(), "虚构曲");
        assert_eq!(
            draft.get_lyrics_display_status().as_str(),
            "本地未导入（未请求第三方来源）"
        );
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
        pump_jobs(&ui);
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
        pump_jobs(&ui);
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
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
        pump_jobs(&ui);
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
        pump_jobs(&ui);
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        draft.invoke_fill_lyrics_fixture();
        draft.invoke_import_lyrics_text();
        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);

        sync(
            &ui,
            &console_snapshot("item-2", Some("song-2"), "另一首", 200_000, 0),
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
        pump_jobs(&ui);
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
        pump_jobs(&ui);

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
        pump_jobs(&ui);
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
        pump_jobs(&ui);
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 4_500),
        );
        draft.invoke_fill_lyrics_fixture();
        draft.invoke_import_lyrics_text();
        pump_jobs(&ui);
        draft.invoke_set_mode("lyrics".into());
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);
        tick(&ui, 0);
        assert_eq!(draft.get_lyrics_active_index(), 1);
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 9_000),
        );
        tick(&ui, 0);
        assert_eq!(draft.get_lyrics_active_index(), 2);

        draft.invoke_set_mode("legacy".into());
        tick(&ui, 0);
        assert_eq!(draft.get_lyrics_active_index(), 2);
    }

    #[test]
    fn ordinary_queue_item_without_song_id_displays_unique_local_import() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(&ui, &console_snapshot("item-1", None, "晴天", 0, 0));
        state.lock().unwrap().local_override = Some(unique_inferred_snapshot());

        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);

        assert_eq!(draft.get_lyrics_current_song_id().as_str(), "");
        assert_eq!(draft.get_lyrics_lines().row_count(), 2);
        assert_eq!(
            draft.get_lyrics_display_source().as_str(),
            "本地导入（仅本机）"
        );
        assert_eq!(draft.get_lyrics_current_status().as_str(), "已找到歌词");
        assert!(!ui.get_notice_error());

        // Cross-layer identity rules: one-way completion is allowed, fixture
        // previews and conflicting explicit raw IDs are rejected.
        assert!(snapshot_matches_current(
            &unique_inferred_snapshot(),
            "",
            "item-1",
            None,
            "晴天"
        ));
        assert!(!snapshot_matches_current(
            &fixture_snapshot(),
            "",
            "item-1",
            None,
            "晴天"
        ));
        assert!(!snapshot_matches_current(
            &unique_inferred_snapshot(),
            "",
            "item-1",
            Some("other-raw"),
            "晴天"
        ));
        assert!(!snapshot_matches_current(
            &unique_inferred_snapshot(),
            "",
            "item-2",
            None,
            "晴天"
        ));
    }

    #[test]
    fn fixture_or_conflicting_response_is_rejected_on_current_path() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);

        state.lock().unwrap().panel_override = Some(fixture_snapshot());
        draft.invoke_refresh_lyrics();
        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(draft
            .get_lyrics_display_status()
            .as_str()
            .contains("当前曲目已切换"));
        assert!(ui.get_notice_error());

        let mut conflict = provider_snapshot();
        conflict.song.as_mut().unwrap().raw_song_id = Some("other-song".into());
        state.lock().unwrap().panel_override = Some(conflict);
        draft.invoke_refresh_lyrics();
        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(draft
            .get_lyrics_display_status()
            .as_str()
            .contains("当前曲目已切换"));
    }

    #[test]
    fn draft_freezes_across_song_switch_and_requires_explicit_rebind() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        draft.invoke_fill_lyrics_fixture();
        assert!(!draft.get_lyrics_draft_frozen());
        assert!(draft.get_lyrics_draft_owner().as_str().contains("虚构曲"));

        sync(
            &ui,
            &console_snapshot("item-2", Some("song-2"), "另一首", 200_000, 0),
        );
        assert!(draft.get_lyrics_draft_frozen());
        assert!(draft.get_lyrics_draft_owner().as_str().contains("虚构曲"));
        assert!(draft
            .get_lyrics_import_text()
            .as_str()
            .contains("原创测试 · 第一行"));
        assert_eq!(
            draft.get_lyrics_import_filename().as_str(),
            "原创虚构测试.lrc"
        );

        // Default import must never write the frozen draft into song B.
        draft.invoke_import_lyrics_text();
        pump_jobs(&ui);
        assert_eq!(call_count(&state, "import:item-2:另一首"), 0);
        assert!(draft
            .get_lyrics_import_status()
            .as_str()
            .contains("不会写入当前歌曲"));
        assert!(ui.get_notice_error());

        // Returning to song A unfreezes the preserved draft.
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        assert!(!draft.get_lyrics_draft_frozen());
        draft.invoke_import_lyrics_text();
        pump_jobs(&ui);
        assert_eq!(call_count(&state, "import:item-1:虚构曲"), 1);

        // Switching to B again keeps the draft frozen until an explicit rebind.
        sync(
            &ui,
            &console_snapshot("item-2", Some("song-2"), "另一首", 200_000, 0),
        );
        assert!(draft.get_lyrics_draft_frozen());
        draft.invoke_rebind_lyrics_draft();
        assert!(!draft.get_lyrics_draft_frozen());
        assert!(draft.get_lyrics_draft_owner().as_str().contains("另一首"));
        draft.invoke_import_lyrics_text();
        pump_jobs(&ui);
        assert_eq!(call_count(&state, "import:item-2:另一首"), 1);
        let imported = state.lock().unwrap().last_import.clone().unwrap();
        assert_eq!(imported.item_id, "item-2");
    }

    #[test]
    fn slow_bridge_result_is_nonblocking_and_late_result_cannot_overwrite_switched_song() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        draft.invoke_set_mode("lyrics".into());
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        {
            let mut guard = state.lock().unwrap();
            guard.delay_ms = 300;
            guard.panel_override = Some(provider_snapshot());
        }

        let started = Instant::now();
        draft.invoke_refresh_lyrics();
        assert!(
            started.elapsed() < std::time::Duration::from_millis(120),
            "refresh must not block the Slint event loop"
        );
        assert!(draft.get_lyrics_busy());

        // The UI stays responsive while the worker waits on the slow provider.
        sync(
            &ui,
            &console_snapshot("item-2", Some("song-2"), "另一首", 200_000, 0),
        );
        tick(&ui, 0);
        assert_eq!(draft.get_lyrics_current_title().as_str(), "另一首");
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);

        // The late worker result belongs to item-1 and must be discarded.
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            pump(&ui);
            if state_handle().borrow().pending_jobs == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "slow worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        pump(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert_eq!(draft.get_lyrics_current_title().as_str(), "另一首");
        assert!(!draft.get_lyrics_busy());
    }

    #[test]
    fn candidate_preview_is_read_only_until_explicit_writeback() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(&ui, &console_snapshot("item-1", None, "晴天", 0, 0));
        state.lock().unwrap().local_override = Some(ambiguous_snapshot());
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);

        assert_eq!(draft.get_lyrics_candidates().row_count(), 2);
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("同名歌曲待选择"));
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(draft
            .get_lyrics_attempt_summary()
            .as_str()
            .contains("ambiguous-song-binding"));

        {
            let mut guard = state.lock().unwrap();
            guard
                .candidate_panels
                .insert("lib-A".into(), candidate_snapshot("lib-A", "虚构歌手A"));
            guard
                .candidate_panels
                .insert("lib-B".into(), candidate_snapshot("lib-B", "虚构歌手B"));
        }

        // Read-only preview must not write back the library binding.
        draft.invoke_select_lyrics_candidate("lib-A".into());
        pump_jobs(&ui);
        assert!(state.lock().unwrap().resolved.is_empty());
        assert_eq!(draft.get_lyrics_lines().row_count(), 2);
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("只读预览"));
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("未写回"));
        assert!(!ui.get_notice_error());

        // Explicit writeback records a metadata save when provider metadata exists.
        state.lock().unwrap().resolve_metadata_saved = true;
        draft.invoke_resolve_lyrics_candidate("lib-A".into());
        pump_jobs(&ui);
        assert_eq!(state.lock().unwrap().resolved, vec!["lib-A".to_string()]);
        assert!(draft
            .get_lyrics_import_status()
            .as_str()
            .contains("已将当前队列歌曲绑定到"));
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("补全所选曲目缺失元数据"));
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("songId=lib-A"));
        assert_eq!(draft.get_lyrics_lines().row_count(), 2);
        assert!(!ui.get_notice_error());
    }

    #[test]
    fn candidate_resolve_without_metadata_does_not_claim_songid_writeback() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(&ui, &console_snapshot("item-1", None, "晴天", 0, 0));
        state.lock().unwrap().local_override = Some(ambiguous_snapshot());
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        {
            let mut guard = state.lock().unwrap();
            guard
                .candidate_panels
                .insert("lib-A".into(), candidate_snapshot("lib-A", "虚构歌手A"));
            guard.resolve_metadata_saved = false;
        }

        draft.invoke_resolve_lyrics_candidate("lib-A".into());
        pump_jobs(&ui);

        assert_eq!(state.lock().unwrap().resolved, vec!["lib-A".to_string()]);
        let status = draft.get_lyrics_candidate_status();
        let import_status = draft.get_lyrics_import_status();
        assert!(import_status.as_str().contains("已将当前队列歌曲绑定到"));
        assert!(import_status.as_str().contains("没有可写回的缺失元数据"));
        assert!(!import_status.as_str().contains("补全所选曲目缺失元数据"));
        assert!(status.as_str().contains("未修改曲库"));
        assert!(!status.as_str().contains("补全所选曲目缺失元数据"));
        assert!(!ui.get_notice_error());
    }

    #[test]
    fn session_switch_reusing_same_item_id_clears_lyrics_and_freezes_draft() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot_in_session("sess-A", 5, "q_1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        let mut local = local_snapshot_found();
        let song = local.song.as_mut().unwrap();
        song.session_id = "sess-A".into();
        song.item_id = "q_1".into();
        state.lock().unwrap().local_override = Some(local);
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 4);
        draft.invoke_fill_lyrics_fixture();
        assert!(!draft.get_lyrics_draft_frozen());

        // A fresh session reuses q_1 for the same library song. It must not
        // inherit the previous session's lyrics or draft ownership.
        sync(
            &ui,
            &console_snapshot_in_session("sess-B", 1, "q_1", Some("song-1"), "虚构曲", 185_000, 0),
        );
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(draft.get_lyrics_draft_frozen());
        draft.invoke_import_lyrics_text();
        pump_jobs(&ui);
        assert_eq!(call_count(&state, "import:q_1:虚构曲"), 0);
        assert!(ui.get_notice_error());
    }

    #[test]
    fn async_resolve_captures_identity_revision_and_never_targets_switched_item() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot_in_session("sess-A", 17, "item-A", None, "同名虚构曲", 200_000, 0),
        );
        let mut ambiguous = ambiguous_snapshot();
        let song = ambiguous.song.as_mut().unwrap();
        song.session_id = "sess-A".into();
        song.item_id = "item-A".into();
        song.title = "同名虚构曲".into();
        state.lock().unwrap().local_override = Some(ambiguous);
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        {
            let mut guard = state.lock().unwrap();
            guard
                .candidate_panels
                .insert("lib-B".into(), candidate_snapshot("lib-B", "虚构歌手B"));
            guard.delay_ms = 250;
        }

        let started = Instant::now();
        draft.invoke_resolve_lyrics_candidate("lib-B".into());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(120),
            "resolve must be dispatched to the worker without blocking the UI"
        );
        assert!(draft.get_lyrics_busy());

        // The user moves to item B before the worker executes. The captured
        // command must still carry A's full identity and expected revision.
        sync(
            &ui,
            &console_snapshot_in_session("sess-A", 19, "item-B", None, "另一首", 180_000, 0),
        );
        assert_eq!(draft.get_lyrics_current_title().as_str(), "另一首");
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        pump_jobs(&ui);

        let guard = state.lock().unwrap();
        assert_eq!(guard.resolve_requests.len(), 1);
        let request = &guard.resolve_requests[0];
        assert_eq!(request.session_id, "sess-A");
        assert_eq!(request.item_id, "item-A");
        assert_eq!(request.title, "同名虚构曲");
        assert_eq!(request.artist.as_deref(), Some("虚构歌手"));
        assert_eq!(request.expected_revision, 17);
        assert_eq!(request.song_id, None);
        assert_eq!(request.candidate_song_id, "lib-B");
        assert!(request
            .idempotency_key
            .starts_with("candidate-item-A-lib-B-"));
        drop(guard);
        assert_eq!(draft.get_lyrics_current_title().as_str(), "另一首");
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(draft.get_lyrics_candidate_status().as_str().is_empty());
        assert!(!draft.get_lyrics_busy());
    }

    #[test]
    fn resolved_candidate_binding_survives_followup_state_poll_without_note_loss() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot_in_session("sess-R", 40, "q_1", None, "晴天", 0, 0),
        );
        let mut ambiguous = ambiguous_snapshot();
        ambiguous.song.as_mut().unwrap().session_id = "sess-R".into();
        ambiguous.song.as_mut().unwrap().item_id = "q_1".into();
        state.lock().unwrap().local_override = Some(ambiguous);
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        {
            let mut guard = state.lock().unwrap();
            guard
                .candidate_panels
                .insert("lib-B".into(), candidate_snapshot("lib-B", "虚构歌手B"));
            guard.resolve_metadata_saved = false;
        }

        draft.invoke_resolve_lyrics_candidate("lib-B".into());
        pump_jobs(&ui);
        let request = state.lock().unwrap().resolve_requests[0].clone();
        assert_eq!(request.session_id, "sess-R");
        assert_eq!(request.item_id, "q_1");
        assert_eq!(request.expected_revision, 40);
        assert_eq!(request.candidate_song_id, "lib-B");
        assert_eq!(draft.get_lyrics_current_song_id().as_str(), "lib-B");
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("已将当前队列歌曲绑定到"));
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("没有可写回的缺失元数据"));

        // The next server state poll reflects the new stable queue binding and
        // revision. It must keep the resolved panel and truthful note.
        sync(
            &ui,
            &console_snapshot_in_session("sess-R", 41, "q_1", Some("lib-B"), "晴天", 0, 0),
        );
        assert_eq!(draft.get_lyrics_current_song_id().as_str(), "lib-B");
        assert_eq!(draft.get_lyrics_lines().row_count(), 2);
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("已将当前队列歌曲绑定到"));
    }

    #[test]
    fn resolve_result_reconciles_when_binding_ack_sync_arrives_before_worker_callback() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot_in_session("sess-ACK", 40, "q_1", None, "晴天", 0, 0),
        );
        let mut ambiguous = ambiguous_snapshot();
        let song = ambiguous.song.as_mut().unwrap();
        song.session_id = "sess-ACK".into();
        song.item_id = "q_1".into();
        song.title = "晴天".into();
        state.lock().unwrap().local_override = Some(ambiguous);
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        {
            let mut guard = state.lock().unwrap();
            guard
                .candidate_panels
                .insert("lib-B".into(), candidate_snapshot("lib-B", "虚构歌手B"));
            guard.delay_ms = 180;
        }

        draft.invoke_resolve_lyrics_candidate("lib-B".into());
        assert!(draft.get_lyrics_busy());

        // The native console can poll the runner and observe the committed
        // queue binding before the worker callback is pumped.
        sync(
            &ui,
            &console_snapshot_in_session("sess-ACK", 41, "q_1", Some("lib-B"), "晴天", 0, 0),
        );
        assert_eq!(draft.get_lyrics_current_song_id().as_str(), "lib-B");

        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 2);
        assert_eq!(draft.get_lyrics_current_song_id().as_str(), "lib-B");
        assert!(draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("已将当前队列歌曲绑定到"));
        assert!(!draft.get_lyrics_busy());
    }

    #[test]
    fn stale_resolve_result_is_rejected_after_switching_away_and_back() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot_in_session(
                "sess-Stale",
                20,
                "item-A",
                None,
                "同名虚构曲",
                200_000,
                0,
            ),
        );
        let mut ambiguous = ambiguous_snapshot();
        let song = ambiguous.song.as_mut().unwrap();
        song.session_id = "sess-Stale".into();
        song.item_id = "item-A".into();
        song.title = "同名虚构曲".into();
        state.lock().unwrap().local_override = Some(ambiguous);
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        {
            let mut guard = state.lock().unwrap();
            guard
                .candidate_panels
                .insert("lib-B".into(), candidate_snapshot("lib-B", "虚构歌手B"));
            guard.delay_ms = 180;
        }

        draft.invoke_resolve_lyrics_candidate("lib-B".into());
        sync(
            &ui,
            &console_snapshot_in_session("sess-Stale", 21, "item-B", None, "另一首", 180_000, 0),
        );
        sync(
            &ui,
            &console_snapshot_in_session(
                "sess-Stale",
                22,
                "item-A",
                None,
                "同名虚构曲",
                200_000,
                0,
            ),
        );
        pump_jobs(&ui);

        assert_eq!(draft.get_lyrics_current_title().as_str(), "同名虚构曲");
        assert!(draft.get_lyrics_current_song_id().is_empty());
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert!(!draft
            .get_lyrics_candidate_status()
            .as_str()
            .contains("已将当前队列歌曲绑定到"));
        assert!(!draft.get_lyrics_busy());
        assert_eq!(state.lock().unwrap().resolve_requests.len(), 1);
        assert_eq!(
            state.lock().unwrap().resolve_requests[0].expected_revision,
            20
        );
    }

    #[test]
    fn large_timed_lyrics_rebuild_line_model_only_on_version_change() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "长歌词", 3_600_000, 0),
        );
        let mut snapshot = local_snapshot_found();
        snapshot.song.as_mut().unwrap().title = "长歌词".into();
        snapshot.lines = (0..4000)
            .map(|index| LyricLineData {
                start_ms: index * 500,
                end_ms: (index + 1) * 500,
                text: format!("原创合成第 {index} 行"),
                translation: String::new(),
            })
            .collect();
        state.lock().unwrap().local_override = Some(snapshot);
        state.lock().unwrap().imported = true;
        draft.invoke_set_lyrics_preview_mode("current".into());
        pump_jobs(&ui);
        assert_eq!(draft.get_lyrics_lines().row_count(), 4000);
        let builds = state_handle().borrow().line_model_builds;

        for step in 0..20 {
            sync(
                &ui,
                &console_snapshot("item-1", Some("song-1"), "长歌词", 3_600_000, step * 1000),
            );
            tick(&ui, 0);
        }
        assert_eq!(
            state_handle().borrow().line_model_builds,
            builds,
            "ticks and playback syncs must not rebuild the line model"
        );
        assert_eq!(draft.get_lyrics_active_index(), 38);

        sync(
            &ui,
            &console_snapshot("item-2", Some("song-2"), "另一首", 200_000, 0),
        );
        assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        assert_eq!(state_handle().borrow().line_model_builds, builds + 1);
    }

    #[test]
    fn temporary_failures_and_attempt_details_are_distinct_from_not_found() {
        let ui = test_window();
        let (bridge, state) = fake_bridge();
        install(&ui, bridge, false);
        pump_jobs(&ui);
        let draft = ui.global::<OverlayDraft>();
        sync(
            &ui,
            &console_snapshot("item-1", Some("song-1"), "虚构曲", 185_000, 0),
        );

        let cases = [
            ("timeout", "timeout", "查询超时（暂时失败，可重试）"),
            (
                "rate-limited",
                "rate_limited",
                "来源限流（暂时失败，可重试）",
            ),
            (
                "unauthorized",
                "unauthorized",
                "来源需要授权（当前不支持登录/扫码）",
            ),
            ("unavailable", "unavailable", "来源暂时不可用（可重试）"),
            ("not-found", "not_found", "来源未收录（已查询）"),
        ];
        for (source_kind, status, expected) in cases {
            let snapshot = parse_lyrics_snapshot(&json!({
                "ok": true,
                "fixture": false,
                "preview": false,
                "song": {"itemId": "item-1", "songId": "song-1", "rawSongId": "song-1", "title": "虚构曲", "artist": "虚构歌手", "durationMs": 185000},
                "source": {"kind": source_kind, "provider": "", "label": "测试来源状态", "authorization": "none"},
                "binding": {"status": "song_id", "rawSongId": "song-1", "songId": "song-1"},
                "lookup": {
                    "duration": {"durationMs": 185000, "source": "library", "status": "known"},
                    "lyricsStatus": status,
                    "lyrics": null,
                    "attempts": [
                        {"stage": "lyrics", "provider": "amll-ttml-db", "status": status, "detail": "synthetic provider fixture", "elapsedMs": 123}
                    ]
                }
            }))
            .unwrap();
            state.lock().unwrap().panel_override = Some(snapshot);
            draft.invoke_refresh_lyrics();
            pump_jobs(&ui);
            assert_eq!(
                draft.get_lyrics_display_status().as_str(),
                expected,
                "source kind {source_kind}"
            );
            assert!(
                draft.get_lyrics_attempt_summary().as_str().contains(status),
                "attempt summary for {source_kind}"
            );
            assert!(draft
                .get_lyrics_attempt_detail()
                .as_str()
                .contains("amll-ttml-db"));
            assert!(draft.get_lyrics_attempt_detail().as_str().contains("123ms"));
            assert_eq!(draft.get_lyrics_lines().row_count(), 0);
        }
    }
}
