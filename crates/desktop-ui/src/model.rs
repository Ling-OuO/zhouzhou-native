use std::sync::Arc;

use serde_json::{json, Value};
use zhouzhou_application::ManagedSession;
use zhouzhou_domain::{SongLibrary, Statistics};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentItem {
    pub id: String,
    pub song_id: Option<String>,
    pub kind_key: String,
    pub kind_label: String,
    pub title: String,
    pub artist: Option<String>,
    pub meta: String,
    pub credit: String,
    pub cue: String,
    pub is_blindbox: bool,
    pub is_drawn: bool,
    pub has_song_title: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct QueueItemData {
    pub position: i32,
    pub index_label: String,
    pub id: String,
    pub kind_key: String,
    pub kind_label: String,
    pub title: String,
    pub artist: String,
    pub meta: String,
    pub detail: String,
    pub is_current: bool,
    pub status_key: String,
    pub status_label: String,
    pub duration_text: String,
    pub can_move_up: bool,
    pub can_move_down: bool,
    pub editable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PendingItemData {
    pub request_id: String,
    pub kind_key: String,
    pub kind_label: String,
    pub title: String,
    pub nick: String,
    pub badge: String,
    pub meta: String,
    pub flags: String,
    pub is_first: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SungItemData {
    pub index_label: String,
    pub song_id: String,
    pub title: String,
    pub meta: String,
    pub duration_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LibraryItemData {
    pub id: String,
    pub title: String,
    pub duration: String,
    pub aliases: String,
    pub allow_blindbox: bool,
    pub tags: String,
    pub credit: String,
    pub cue: String,
    pub artist: String,
    pub lyricist: String,
    pub composer: String,
    pub raw_cue: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DanmakuEventData {
    pub at: i64,
    pub kind: String,
    pub label: String,
    pub text: String,
    pub decision: String,
    pub event_id: String,
    pub source: String,
    pub room_id: String,
    pub nick: String,
    pub request_id: String,
    pub item_id: String,
    pub raw_text: String,
    pub recognition: String,
    pub rule_hit: String,
    pub final_action: String,
    pub failure_reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WorkflowItemData {
    pub item_id: String,
    pub request_id: String,
    pub kind_key: String,
    pub kind_label: String,
    pub title: String,
    pub value: String,
    pub nick: String,
    pub source: String,
    pub status_key: String,
    pub status_label: String,
    pub reason: String,
    pub requested_at: i64,
    pub accepted_at: Option<i64>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub updated_at: i64,
}

impl WorkflowItemData {
    pub(crate) fn is_manual(&self) -> bool {
        self.source == "manual" || (self.source.is_empty() && self.request_id.is_empty())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkflowSnapshot {
    pub generated_at: i64,
    pub total_count: u64,
    pub pending_count: u64,
    pub accepted_count: u64,
    pub playing_count: u64,
    pub completed_count: u64,
    pub failed_count: u64,
    pub skipped_count: u64,
    pub items: Vec<WorkflowItemData>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct StatEntry {
    pub title: String,
    pub requests: u64,
    pub sung: u64,
    pub weekly_requests: u64,
    pub weekly_sung: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct FanStatEntry {
    pub nick: String,
    pub requests: u64,
    pub sung: u64,
    pub weekly_requests: u64,
    pub weekly_sung: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsSnapshot {
    pub generated_at: i64,
    pub week_start_ms: i64,
    pub week_end_ms: i64,
    pub week_label: String,
    pub session_count: u64,
    pub total_requests: u64,
    pub total_sung: u64,
    pub weekly_requests: u64,
    pub weekly_sung: u64,
    pub weekly_hottest: Vec<StatEntry>,
    pub songs: Vec<StatEntry>,
    pub fans: Vec<FanStatEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreSummary {
    pub session_id: String,
    pub summary: String,
    pub sung_count: i64,
    pub total_text: String,
    pub wall_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionEntry {
    pub session_id: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub status: String,
    pub archived_at: Option<i64>,
    pub restored_from: Option<String>,
    pub current: bool,
    pub can_restore: bool,
    pub can_delete: bool,
    pub event_count: u64,
    pub sung_count: i64,
    pub total_ms: i64,
    pub wall_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSnapshot {
    pub accept_requests: bool,
    pub review_enabled: bool,
    pub auto_approve_enabled: bool,
    pub auto_approve_level: String,
    pub auto_approve_fan_club_only: bool,
    pub queue_max: String,
    pub per_user_queue_max: String,
    pub duplicate_policy: String,
    pub undo_levels: String,
    pub room_id: String,
    pub auto_start_on_live: bool,
    pub hotkey_start_next: String,
    pub hotkey_break: String,
    pub hotkey_draw: String,
    pub hotkey_undo: String,
    pub hotkey_resing_or_skip: String,
    pub hotkey_approve: String,
    pub hotkey_reject: String,
    pub hotkey_toggle_hidden: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlaySnapshot {
    pub form: String,
    pub theme: String,
    pub panel_x: String,
    pub panel_y: String,
    pub panel_width: String,
    pub panel_scale: String,
    pub panel_opacity: String,
    pub list_count: String,
    pub header_text: String,
    pub brand_text: String,
    pub song_font: String,
    pub timer_font: String,
    pub show_art: bool,
    pub show_credit: bool,
    pub show_next: bool,
    pub show_list: bool,
    pub show_history: bool,
    pub show_brand: bool,
    pub reveal_x: String,
    pub reveal_y: String,
    pub reveal_width: String,
    pub reveal_size: String,
    pub reveal_font: String,
    pub ambient_on: bool,
    pub ambient_kind: String,
    pub layout: Value,
    pub walkman_scene: Value,
    pub state: Value,
    pub timers: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleSnapshot {
    pub status_key: String,
    pub status_label: String,
    pub status_detail: String,
    pub undo_token: String,
    pub undo_label: String,
    pub session_id: String,
    pub revision: u64,
    pub state_revision: u64,
    pub library_revision: u64,
    pub has_started: bool,
    pub is_live: bool,
    pub is_ended: bool,
    pub is_singing: bool,
    pub paused_song: bool,
    pub is_break: bool,
    pub is_idle: bool,
    pub overlay_hidden: bool,
    pub locked: bool,
    pub pending_count: i32,
    pub queue_count: i32,
    pub sung_count: i32,
    pub library_count: i32,
    pub wall_ms: i64,
    pub song_ms: i64,
    pub duration_sec: Option<u64>,
    pub total_ms: i64,
    pub break_ms: i64,
    pub wall_text: String,
    pub song_text: String,
    pub total_text: String,
    pub break_text: String,
    pub current: Option<CurrentItem>,
    pub queue: Vec<QueueItemData>,
    pub suspended: Vec<QueueItemData>,
    pub pending: Vec<PendingItemData>,
    pub sung: Vec<SungItemData>,
    pub library: Arc<[LibraryItemData]>,
    pub restore: Option<RestoreSummary>,
    pub settings: SettingsSnapshot,
    pub overlay: OverlaySnapshot,
    pub server_time: i64,
    pub start_button_label: String,
    pub f1_label: String,
    pub f2_label: String,
    pub f5_label: String,
    pub overlay_button_label: String,
    pub danmaku_connected: bool,
    pub danmaku_status_label: String,
    pub danmaku_status_detail: String,
    pub danmaku_room_id: String,
    pub danmaku_accepted: i32,
    pub danmaku_pending: i32,
    pub danmaku_last_at: i64,
    pub danmaku_last_message: String,
    pub danmaku_recent: String,
    pub danmaku_events: Vec<DanmakuEventData>,
    pub workflow: WorkflowSnapshot,
    pub statistics: StatisticsSnapshot,
    pub sessions: Vec<SessionEntry>,
}

impl ConsoleSnapshot {
    pub fn signal_signature(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.status_key,
            self.session_id,
            self.has_started,
            self.is_ended,
            self.is_break,
            self.overlay_hidden,
            self.locked,
            self.queue_count,
            self.pending_count,
            self.sung_count,
            self.library_count,
            self.restore
                .as_ref()
                .map(|restore| restore.session_id.as_str())
                .unwrap_or(""),
            self.danmaku_connected,
            self.danmaku_events.len(),
            self.danmaku_events
                .last()
                .map(|event| event.text.as_str())
                .unwrap_or(""),
            self.sessions.len(),
            self.sessions
                .first()
                .map(|session| session.session_id.as_str())
                .unwrap_or("")
        )
    }
}

pub fn build_snapshot(view: &Value, library: &SongLibrary) -> ConsoleSnapshot {
    let library_items = Arc::from(build_library_items(library));
    build_snapshot_with_library_items(view, library, library_items)
}

pub(crate) fn build_library_items(library: &SongLibrary) -> Vec<LibraryItemData> {
    library
        .songs
        .iter()
        .map(|song| {
            let artist = extra_string(song, "artist");
            let lyricist = extra_string(song, "lyricist");
            let composer = extra_string(song, "composer");
            let raw_cue = extra_string(song, "cue");
            let credit =
                format_parts(&[("歌手", &artist), ("作词", &lyricist), ("作曲", &composer)]);
            let tags = if song.tags.is_empty() {
                "未分类".to_string()
            } else {
                song.tags.join(" / ")
            };
            LibraryItemData {
                id: song.id.clone(),
                title: song.title.clone(),
                duration: song
                    .duration_sec()
                    .map(|seconds| format!("{:02}:{:02}", seconds / 60, seconds % 60))
                    .unwrap_or_default(),
                aliases: song.aliases().collect::<Vec<_>>().join(","),
                allow_blindbox: song.allow_blindbox(),
                tags,
                credit: if credit.is_empty() {
                    "暂无署名".to_string()
                } else {
                    credit
                },
                cue: if raw_cue.trim().is_empty() {
                    "暂无提示词".to_string()
                } else {
                    format!("提示：{}", raw_cue.trim())
                },
                artist,
                lyricist,
                composer,
                raw_cue,
            }
        })
        .collect()
}

pub(crate) fn build_snapshot_with_library_items(
    view: &Value,
    library: &SongLibrary,
    library_items: Arc<[LibraryItemData]>,
) -> ConsoleSnapshot {
    build_snapshot_from_view(&SnapshotView::from_view(view), library, library_items)
}

pub(crate) struct SnapshotView<'a> {
    pub state: &'a Value,
    pub timers: &'a Value,
    pub last: &'a Value,
    pub danmaku: &'a Value,
    pub workflow: &'a Value,
    pub walkman: &'a Value,
    pub revision: u64,
    pub state_revision: u64,
    pub library_revision: u64,
    pub server_time: i64,
}

impl<'a> SnapshotView<'a> {
    pub fn from_view(view: &'a Value) -> Self {
        static NULL: Value = Value::Null;
        SnapshotView {
            state: view.get("state").unwrap_or(&NULL),
            timers: view.get("timers").unwrap_or(&NULL),
            last: view.get("last").unwrap_or(&NULL),
            danmaku: view.get("danmaku").unwrap_or(&NULL),
            workflow: view.get("workflow").unwrap_or(&NULL),
            walkman: view.pointer("/render/walkman").unwrap_or(&NULL),
            revision: view.get("revision").and_then(Value::as_u64).unwrap_or(0),
            state_revision: view
                .get("stateRevision")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            library_revision: view
                .get("libraryRevision")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            server_time: view.get("serverTime").and_then(Value::as_i64).unwrap_or(0),
        }
    }
}

pub(crate) fn build_snapshot_from_view(
    view: &SnapshotView<'_>,
    library: &SongLibrary,
    library_items: Arc<[LibraryItemData]>,
) -> ConsoleSnapshot {
    let state = view.state;
    let timers = view.timers;

    let started_at = state.get("startedAt").and_then(Value::as_i64).unwrap_or(0);
    let ended_at = state.get("endedAt").and_then(Value::as_i64).unwrap_or(0);
    let has_started = started_at != 0;
    let is_ended = ended_at != 0;
    let is_live = has_started && !is_ended;
    let domain_status = state
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("idle");
    let is_break = domain_status == "break";
    let is_singing = domain_status == "singing";
    let is_idle = domain_status == "idle";
    let paused_song =
        is_break && state.pointer("/break/resumeTo").and_then(Value::as_str) == Some("singing");
    let locked = state
        .get("locked")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let overlay_hidden = state
        .get("hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let current = state.get("current").and_then(parse_current_item);
    let queue_values = state.get("queue").and_then(Value::as_array);
    let queue_len = queue_values.map(Vec::len).unwrap_or(0);
    let active_queue_index = if is_singing || paused_song {
        current
            .as_ref()
            .map(|item| item.id.as_str())
            .filter(|id| !id.is_empty())
            .and_then(|id| {
                queue_values.and_then(|values| {
                    values
                        .iter()
                        .position(|value| string_field(value, "itemId") == id)
                })
            })
            .or_else(|| (queue_len > 0).then_some(0))
    } else {
        None
    };
    let queue = queue_values
        .map(|values| {
            values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let is_current = active_queue_index == Some(index);
                    let (status_key, status_label) = if is_current {
                        if is_singing {
                            ("playing", "播放中")
                        } else {
                            ("paused", "已暂停")
                        }
                    } else {
                        ("queued", "已入队")
                    };
                    parse_queue_item(
                        value,
                        index,
                        queue_len,
                        status_key,
                        status_label,
                        is_current,
                        library,
                    )
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let suspended = state
        .get("suspended")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .enumerate()
                .map(|(index, value)| parse_suspended_item(value, index, library))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let pending = state
        .get("pending")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .enumerate()
                .map(|(index, value)| parse_pending_item(value, index))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let pending_count = pending.len() as i32;
    let sung_values = state.get("sung").and_then(Value::as_array);
    let sung_len = sung_values.map(Vec::len).unwrap_or(0);
    let sung = sung_values
        .map(|values| {
            values
                .iter()
                .enumerate()
                .rev()
                .map(|(index, value)| parse_sung_item(value, index))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let wall_ms = timer_value(timers, "wallMs");
    let song_ms = timer_value(timers, "songMs");
    let total_ms = timer_value(timers, "totalMs");
    let break_ms = timer_value(timers, "breakMs");

    let (status_key, status_label, status_detail) = status_copy(
        has_started,
        is_ended,
        domain_status,
        paused_song,
        locked,
        current.as_ref(),
        pending.len(),
    );

    let settings_value = state.get("settings").unwrap_or(&Value::Null);
    let settings = parse_settings(settings_value);
    let room_id = settings.room_id.clone();
    let danmaku = view.danmaku;
    let danmaku_events = parse_danmaku_events(danmaku);
    let mut workflow = parse_workflow(view.workflow);
    reconcile_workflow(&mut workflow, &queue);
    let (danmaku_status_label, danmaku_status_detail) = if room_id.trim().is_empty() {
        (
            danmaku
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("未配置房间")
                .to_string(),
            danmaku
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("请在直播设置填写抖音房间号")
                .to_string(),
        )
    } else {
        (
            danmaku
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("SDK 连接中")
                .to_string(),
            danmaku
                .get("detail")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("房间 {room_id} · 正在连接 SDK")),
        )
    };
    let overlay = parse_overlay(view.walkman, state, timers);
    let restore = parse_restore(Some(view.last));

    let f1_label = if is_singing {
        "完成当前歌曲"
    } else if current.is_some() {
        if is_break {
            "休息中不可开始"
        } else {
            "开始演唱当前歌曲"
        }
    } else {
        "开始演唱"
    };

    ConsoleSnapshot {
        status_key,
        status_label,
        status_detail,
        undo_token: String::new(),
        undo_label: String::new(),
        session_id: state
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        revision: view.revision,
        state_revision: view.state_revision,
        library_revision: view.library_revision,
        has_started,
        is_live,
        is_ended,
        is_singing,
        paused_song,
        is_break,
        is_idle,
        overlay_hidden,
        locked,
        pending_count: pending.len() as i32,
        queue_count: queue_len as i32,
        sung_count: sung_len as i32,
        library_count: library_items.len() as i32,
        wall_ms,
        song_ms,
        duration_sec: duration_ms_for_item(state.get("current").unwrap_or(&Value::Null), library)
            .and_then(|ms| (ms >= 1000).then_some((ms / 1000) as u64)),
        total_ms,
        break_ms,
        wall_text: format_duration(wall_ms),
        song_text: format_duration(song_ms),
        total_text: format_duration(total_ms),
        break_text: format_duration(break_ms),
        current,
        queue,
        suspended,
        pending,
        sung,
        library: library_items,
        restore,
        settings,
        overlay,
        server_time: view.server_time,
        start_button_label: if is_ended {
            "开始新场次".to_string()
        } else {
            "开始直播".to_string()
        },
        f1_label: f1_label.to_string(),
        f2_label: if is_break {
            "结束休息并继续".to_string()
        } else {
            "进入休息".to_string()
        },
        f5_label: "跳过当前歌曲".to_string(),
        overlay_button_label: if overlay_hidden {
            "显示叠层".to_string()
        } else {
            "隐藏叠层".to_string()
        },
        danmaku_connected: danmaku
            .get("connected")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        danmaku_status_label,
        danmaku_status_detail,
        danmaku_room_id: room_id,
        danmaku_accepted: 0,
        danmaku_pending: pending_count,
        danmaku_last_at: 0,
        danmaku_last_message: danmaku
            .get("lastMessage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        danmaku_recent: String::new(),
        danmaku_events,
        workflow,
        statistics: StatisticsSnapshot::default(),
        sessions: Vec::new(),
    }
}

pub(crate) fn parse_danmaku_events(value: &Value) -> Vec<DanmakuEventData> {
    value
        .get("recentEvents")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    if !item.is_object() {
                        return None;
                    }
                    let text = string_field(item, "text");
                    Some(DanmakuEventData {
                        at: item.get("at").and_then(Value::as_i64).unwrap_or(0),
                        kind: item
                            .get("kind")
                            .and_then(Value::as_str)
                            .unwrap_or("chat")
                            .to_string(),
                        label: item
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or("弹幕")
                            .to_string(),
                        text,
                        decision: item
                            .get("decision")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        event_id: string_field(item, "eventId"),
                        source: string_field(item, "source"),
                        room_id: string_field(item, "roomId"),
                        nick: string_field(item, "nick"),
                        request_id: string_field(item, "requestId"),
                        item_id: string_field(item, "itemId"),
                        raw_text: item
                            .get("rawText")
                            .and_then(Value::as_str)
                            .unwrap_or_else(|| {
                                item.get("text").and_then(Value::as_str).unwrap_or("")
                            })
                            .to_string(),
                        recognition: string_field(item, "recognition"),
                        rule_hit: string_field(item, "ruleHit"),
                        final_action: string_field(item, "finalAction"),
                        failure_reason: string_field(item, "failureReason"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_workflow(value: &Value) -> WorkflowSnapshot {
    let root = value
        .get("workflow")
        .filter(|value| value.is_object())
        .unwrap_or(value);
    let items = root
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let item_id = item
                        .get("itemId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())?
                        .to_string();
                    let status_key = item
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("pending")
                        .to_string();
                    let status_label = match workflow_status_label(&status_key) {
                        "未知" => item
                            .get("statusLabel")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .unwrap_or("未知")
                            .to_string(),
                        label => label.to_string(),
                    };
                    Some(WorkflowItemData {
                        item_id,
                        request_id: optional_string(item, "requestId").unwrap_or_default(),
                        kind_key: item
                            .get("kind")
                            .and_then(Value::as_str)
                            .unwrap_or("song")
                            .to_string(),
                        kind_label: if item.get("kind").and_then(Value::as_str) == Some("blindbox")
                        {
                            "盲盒".to_string()
                        } else {
                            "歌曲".to_string()
                        },
                        title: string_field(item, "title"),
                        value: string_field(item, "value"),
                        nick: optional_string(item, "nick").unwrap_or_default(),
                        source: string_field(item, "source"),
                        status_key: status_key.clone(),
                        status_label,
                        reason: optional_string(item, "reason").unwrap_or_default(),
                        requested_at: item.get("requestedAt").and_then(Value::as_i64).unwrap_or(0),
                        accepted_at: item.get("acceptedAt").and_then(Value::as_i64),
                        started_at: item.get("startedAt").and_then(Value::as_i64),
                        finished_at: item.get("finishedAt").and_then(Value::as_i64),
                        updated_at: item.get("updatedAt").and_then(Value::as_i64).unwrap_or(0),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    WorkflowSnapshot {
        generated_at: root.get("generatedAt").and_then(Value::as_i64).unwrap_or(0),
        total_count: root
            .get("totalCount")
            .and_then(Value::as_u64)
            .unwrap_or(items.len() as u64),
        pending_count: root
            .get("pendingCount")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| count_workflow_items(&items, "pending")),
        accepted_count: root
            .get("acceptedCount")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| count_workflow_items(&items, "accepted")),
        playing_count: root
            .get("playingCount")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| count_workflow_items(&items, "playing")),
        completed_count: root
            .get("completedCount")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| count_workflow_items(&items, "completed")),
        failed_count: root
            .get("failedCount")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| count_workflow_items(&items, "failed")),
        skipped_count: root
            .get("skippedCount")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| count_workflow_items(&items, "skipped")),
        items,
    }
}

fn count_workflow_items(items: &[WorkflowItemData], status: &str) -> u64 {
    items
        .iter()
        .filter(|item| item.status_key == status)
        .count() as u64
}

fn workflow_status_label(status: &str) -> &'static str {
    match status {
        "pending" => "待处理",
        "accepted" => "已入队",
        "paused" => "已暂停",
        "suspended" => "已挂起",
        "playing" => "播放中",
        "completed" => "已完成",
        "failed" => "失败",
        "skipped" => "已跳过",
        _ => "未知",
    }
}

fn reconcile_workflow(workflow: &mut WorkflowSnapshot, queue: &[QueueItemData]) {
    for item in &mut workflow.items {
        if let Some(queued) = queue
            .iter()
            .find(|queued| !queued.id.is_empty() && queued.id == item.item_id)
        {
            let (status_key, status_label) = match queued.status_key.as_str() {
                "playing" => ("playing", "播放中"),
                "paused" => ("accepted", "已暂停"),
                _ => ("accepted", "已入队"),
            };
            item.status_key = status_key.to_string();
            item.status_label = status_label.to_string();
            if item.title.trim().is_empty() {
                item.title = queued.title.clone();
            }
        } else if matches!(item.status_key.as_str(), "playing" | "paused") {
            item.status_key = "accepted".to_string();
            item.status_label = "已入队".to_string();
        }
    }

    let (mut pending, mut accepted, mut playing) = (0_u64, 0_u64, 0_u64);
    let (mut completed, mut failed, mut skipped) = (0_u64, 0_u64, 0_u64);
    for item in &workflow.items {
        match item.status_key.as_str() {
            "pending" => pending += 1,
            "accepted" | "paused" => accepted += 1,
            "playing" => playing += 1,
            "completed" => completed += 1,
            "failed" => failed += 1,
            "skipped" => skipped += 1,
            _ => {}
        }
    }
    workflow.pending_count = pending;
    workflow.accepted_count = accepted;
    workflow.playing_count = playing;
    workflow.completed_count = completed;
    workflow.failed_count = failed;
    workflow.skipped_count = skipped;
}

#[cfg(test)]
fn stat_count(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

#[cfg(test)]
fn stat_text(value: &Value, key: &str, fallback: &str) -> String {
    let text = value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_default();
    if text.trim().is_empty() {
        fallback.to_string()
    } else {
        text
    }
}

#[cfg(test)]
pub(crate) fn parse_statistics(value: &Value) -> StatisticsSnapshot {
    let weekly_hottest = value
        .get("weeklyHottest")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| StatEntry {
                    title: stat_text(item, "title", "未知歌曲"),
                    requests: stat_count(item, "requests"),
                    sung: stat_count(item, "sung"),
                    weekly_requests: stat_count(item, "weeklyRequests"),
                    weekly_sung: stat_count(item, "weeklySung"),
                })
                .collect()
        })
        .unwrap_or_default();
    let songs = value
        .get("songs")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| StatEntry {
                    title: stat_text(item, "title", "未知歌曲"),
                    requests: stat_count(item, "requests"),
                    sung: stat_count(item, "sung"),
                    weekly_requests: stat_count(item, "weeklyRequests"),
                    weekly_sung: stat_count(item, "weeklySung"),
                })
                .collect()
        })
        .unwrap_or_default();
    let fans = value
        .get("fans")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| FanStatEntry {
                    nick: stat_text(item, "nick", "匿名观众"),
                    requests: stat_count(item, "requests"),
                    sung: stat_count(item, "sung"),
                    weekly_requests: stat_count(item, "weeklyRequests"),
                    weekly_sung: stat_count(item, "weeklySung"),
                })
                .collect()
        })
        .unwrap_or_default();
    StatisticsSnapshot {
        generated_at: value
            .get("generatedAt")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        week_start_ms: value
            .get("weekStartMs")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        week_end_ms: value.get("weekEndMs").and_then(Value::as_i64).unwrap_or(0),
        week_label: stat_text(value, "weekLabel", ""),
        session_count: stat_count(value, "sessionCount"),
        total_requests: stat_count(value, "totalRequests"),
        total_sung: stat_count(value, "totalSung"),
        weekly_requests: stat_count(value, "weeklyRequests"),
        weekly_sung: stat_count(value, "weeklySung"),
        weekly_hottest,
        songs,
        fans,
    }
}

pub(crate) fn snapshot_statistics(statistics: &Statistics) -> StatisticsSnapshot {
    let song_entry = |entry: &zhouzhou_domain::SongStatRow| StatEntry {
        title: if entry.title.trim().is_empty() {
            "未知歌曲".to_string()
        } else {
            entry.title.clone()
        },
        requests: entry.requests,
        sung: entry.sung,
        weekly_requests: entry.weekly_requests,
        weekly_sung: entry.weekly_sung,
    };
    StatisticsSnapshot {
        generated_at: statistics.generated_at,
        week_start_ms: statistics.week_start_ms,
        week_end_ms: statistics.week_end_ms,
        week_label: statistics.week_label.clone(),
        session_count: statistics.session_count,
        total_requests: statistics.total_requests,
        total_sung: statistics.total_sung,
        weekly_requests: statistics.weekly_requests,
        weekly_sung: statistics.weekly_sung,
        weekly_hottest: statistics.weekly_hottest.iter().map(song_entry).collect(),
        songs: statistics.songs.iter().map(song_entry).collect(),
        fans: statistics
            .fans
            .iter()
            .map(|entry| FanStatEntry {
                nick: if entry.nick.trim().is_empty() {
                    "匿名观众".to_string()
                } else {
                    entry.nick.clone()
                },
                requests: entry.requests,
                sung: entry.sung,
                weekly_requests: entry.weekly_requests,
                weekly_sung: entry.weekly_sung,
            })
            .collect(),
    }
}

fn optional_string(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
pub(crate) fn parse_sessions(value: &Value) -> Vec<SessionEntry> {
    let items = value
        .as_array()
        .or_else(|| value.get("sessions").and_then(Value::as_array));
    items
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let session_id = item
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())?
                .to_string();
            let summary = item.get("summary").unwrap_or(&Value::Null);
            Some(SessionEntry {
                session_id,
                created_at: item.get("createdAt").and_then(Value::as_i64).unwrap_or(0),
                started_at: item.get("startedAt").and_then(Value::as_i64),
                ended_at: item.get("endedAt").and_then(Value::as_i64),
                status: item
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("archived")
                    .to_string(),
                archived_at: item.get("archivedAt").and_then(Value::as_i64),
                restored_from: optional_string(item, "restoredFrom"),
                current: item
                    .get("current")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                can_restore: item
                    .get("canRestore")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                can_delete: item
                    .get("canDelete")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                event_count: item.get("eventCount").and_then(Value::as_u64).unwrap_or(0),
                sung_count: summary.get("sung").and_then(Value::as_i64).unwrap_or(0),
                total_ms: summary.get("totalMs").and_then(Value::as_i64).unwrap_or(0),
                wall_ms: summary.get("wallMs").and_then(Value::as_i64).unwrap_or(0),
            })
        })
        .collect()
}

pub(crate) fn snapshot_sessions(sessions: &[ManagedSession]) -> Vec<SessionEntry> {
    sessions
        .iter()
        .filter_map(|session| {
            let session_id = session.session_id.trim();
            if session_id.is_empty() {
                return None;
            }
            Some(SessionEntry {
                session_id: session_id.to_string(),
                created_at: session.created_at,
                started_at: session.started_at,
                ended_at: session.ended_at,
                status: session.status.clone(),
                archived_at: session.archived_at,
                restored_from: session
                    .restored_from
                    .as_deref()
                    .map(str::trim)
                    .filter(|origin| !origin.is_empty())
                    .map(str::to_owned),
                current: session.current,
                can_restore: session.can_restore,
                can_delete: session.can_delete,
                event_count: session.event_count as u64,
                sung_count: session.summary.sung,
                total_ms: session.summary.total_ms,
                wall_ms: session.summary.wall_ms,
            })
        })
        .collect()
}

fn status_copy(
    has_started: bool,
    is_ended: bool,
    domain_status: &str,
    paused_song: bool,
    locked: bool,
    current: Option<&CurrentItem>,
    pending_count: usize,
) -> (String, String, String) {
    let is_break = domain_status == "break";
    let is_singing = domain_status == "singing";
    if locked {
        return (
            "locked".to_string(),
            "队列已锁定".to_string(),
            "自动点歌已暂停接收，可在设置中检查是否结束直播。".to_string(),
        );
    }
    if is_ended {
        return (
            "ended".to_string(),
            "本场已结束".to_string(),
            "可恢复上一场，或按“开始新场次”继续直播。".to_string(),
        );
    }
    if is_break {
        if paused_song && current.is_some() {
            return (
                "break".to_string(),
                "已暂停".to_string(),
                "当前歌曲已暂停，按 F2 结束休息并继续。".to_string(),
            );
        }
        return (
            "break".to_string(),
            "休息中".to_string(),
            "纯唱与歌曲计时已暂停，按 F2 结束休息。".to_string(),
        );
    }
    if is_singing {
        let detail = current
            .map(|item| format!("正在播放：{}", item.title))
            .unwrap_or_else(|| "歌曲计时进行中".to_string());
        return ("singing".to_string(), "播放中".to_string(), detail);
    }
    if has_started {
        let detail = if pending_count > 0 {
            format!("直播已开始；{pending_count} 条点歌等待确认，当前未开唱。")
        } else {
            "直播已开始；队列首项就绪后可点击 F1 开唱。".to_string()
        };
        return ("live".to_string(), "直播中".to_string(), detail);
    }
    (
        "standby".to_string(),
        "待开播".to_string(),
        "尚未开始直播；可先整理队列与待确认点歌。".to_string(),
    )
}

fn parse_current_item(value: &Value) -> Option<CurrentItem> {
    if value.is_null() {
        return None;
    }
    let item = parse_item(value);
    let kind_key = item.kind_key.clone();
    let kind_label = item.kind_label.clone();
    let is_blindbox = kind_key == "blindbox";
    let is_drawn = value
        .get("songId")
        .and_then(Value::as_str)
        .is_some_and(|song_id| !song_id.is_empty());
    Some(CurrentItem {
        id: item.id,
        song_id: value
            .get("songId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|song_id| !song_id.is_empty())
            .map(str::to_string),
        kind_key,
        kind_label,
        title: item.title,
        artist: value
            .pointer("/credit/artist")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
            .map(str::to_string),
        meta: item.meta,
        credit: item.credit,
        cue: item.cue,
        is_blindbox,
        is_drawn,
        has_song_title: item.has_song_title,
    })
}

fn parse_queue_item(
    value: &Value,
    index: usize,
    len: usize,
    status_key: &str,
    status_label: &str,
    is_current: bool,
    library: &SongLibrary,
) -> QueueItemData {
    let item = parse_item(value);
    let detail = format_parts(&[("", &item.credit), ("", &item.cue)]);
    QueueItemData {
        position: index as i32,
        index_label: format!("#{:02}", index + 1),
        id: item.id,
        kind_key: item.kind_key,
        kind_label: item.kind_label,
        title: item.title,
        artist: value
            .pointer("/credit/artist")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned(),
        meta: item.meta,
        detail,
        is_current,
        status_key: status_key.to_string(),
        status_label: status_label.to_string(),
        duration_text: duration_ms_for_item(value, library)
            .map(format_duration)
            .unwrap_or_else(|| "未知".to_string()),
        can_move_up: index > 0,
        can_move_down: index + 1 < len,
        editable: item.has_song_title,
    }
}

fn parse_suspended_item(value: &Value, index: usize, library: &SongLibrary) -> QueueItemData {
    let mut item = parse_queue_item(value, index, 0, "suspended", "已挂起", false, library);
    item.is_current = false;
    item.can_move_up = false;
    item.can_move_down = false;
    item
}

fn duration_ms_for_item(value: &Value, library: &SongLibrary) -> Option<i64> {
    if !value.is_object() {
        return None;
    }
    duration_ms_from_fields(value).or_else(|| library_duration_ms(value, library))
}

fn duration_ms_from_fields(value: &Value) -> Option<i64> {
    for key in ["durationMs", "duration_ms"] {
        if let Some(ms) = value.get(key).and_then(positive_number) {
            let ms = ms.round();
            if ms >= 1.0 && ms <= i64::MAX as f64 {
                return Some(ms as i64);
            }
        }
    }
    for key in [
        "durationSec",
        "duration_sec",
        "durationSeconds",
        "duration_seconds",
    ] {
        if let Some(ms) = value
            .get(key)
            .and_then(positive_number)
            .and_then(seconds_to_ms)
        {
            return Some(ms);
        }
    }
    ["duration", "durationText", "duration_text", "时长"]
        .iter()
        .find_map(|key| value.get(*key).and_then(duration_value_ms))
}

fn duration_value_ms(value: &Value) -> Option<i64> {
    match value {
        Value::Number(_) => positive_number(value).and_then(seconds_to_ms),
        Value::String(text) => parse_duration_text_ms(text),
        _ => None,
    }
}

fn positive_number(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }?;
    (number.is_finite() && number > 0.0).then_some(number)
}

fn parse_duration_text_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let parts = text.split(':').collect::<Vec<_>>();
    match parts.as_slice() {
        [raw] => raw.trim().parse::<f64>().ok().and_then(seconds_to_ms),
        [minutes, seconds] => {
            let minutes = minutes.trim().parse::<f64>().ok()?;
            let seconds = seconds.trim().parse::<f64>().ok()?;
            if minutes < 0.0 || seconds < 0.0 || seconds >= 60.0 {
                return None;
            }
            seconds_to_ms(minutes * 60.0 + seconds)
        }
        [hours, minutes, seconds] => {
            let hours = hours.trim().parse::<f64>().ok()?;
            let minutes = minutes.trim().parse::<f64>().ok()?;
            let seconds = seconds.trim().parse::<f64>().ok()?;
            if hours < 0.0 || minutes < 0.0 || seconds < 0.0 || minutes >= 60.0 || seconds >= 60.0 {
                return None;
            }
            seconds_to_ms(hours * 3600.0 + minutes * 60.0 + seconds)
        }
        _ => None,
    }
}

fn seconds_to_ms(seconds: f64) -> Option<i64> {
    let milliseconds = (seconds * 1000.0).round();
    (seconds.is_finite() && seconds > 0.0 && milliseconds >= 1.0 && milliseconds <= i64::MAX as f64)
        .then_some(milliseconds as i64)
}

fn library_duration_ms(value: &Value, library: &SongLibrary) -> Option<i64> {
    let song_id = value
        .get("songId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let title = {
        let title = string_field(value, "title");
        if title.trim().is_empty()
            && value.get("kind").and_then(Value::as_str).unwrap_or("song") == "song"
        {
            string_field(value, "value")
        } else {
            title
        }
    };
    let title = title.trim();
    let song = song_id
        .and_then(|id| library.songs.iter().find(|song| song.id == id))
        .or_else(|| {
            if title.is_empty() {
                return None;
            }
            library
                .songs
                .iter()
                .find(|song| song.title == title || song.aliases().any(|alias| alias == title))
        })?;
    song.duration_sec()
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1000))
}

struct ParsedItem {
    id: String,
    kind_key: String,
    kind_label: String,
    title: String,
    has_song_title: bool,
    meta: String,
    credit: String,
    cue: String,
}

fn parse_item(value: &Value) -> ParsedItem {
    let kind_key = value
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("song")
        .to_string();
    let kind_label = if kind_key == "blindbox" {
        "盲盒".to_string()
    } else {
        "歌曲".to_string()
    };
    let raw_value = string_field(value, "value");
    let raw_title = string_field(value, "title");
    // A legacy draw can have a real title without a recording ID.
    let has_song_title = kind_key != "blindbox" || !raw_title.trim().is_empty();
    let title = if kind_key == "blindbox" {
        if raw_title.trim().is_empty() {
            if raw_value.trim().is_empty() {
                "盲盒 · 未指定标签".to_string()
            } else {
                format!("待揭晓 · {}", raw_value.trim())
            }
        } else {
            raw_title
        }
    } else if raw_title.trim().is_empty() {
        raw_value.clone()
    } else {
        raw_title
    };

    let mut meta_parts = Vec::new();
    if kind_key == "blindbox"
        && value
            .get("songId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
        && !raw_value.trim().is_empty()
    {
        meta_parts.push(format!("标签：{}", raw_value.trim()));
    }
    if let Some(nick) = value
        .get("nick")
        .and_then(Value::as_str)
        .filter(|nick| !nick.trim().is_empty())
    {
        meta_parts.push(format!("点歌：{nick}"));
    }
    let source = value.get("source").and_then(Value::as_str).unwrap_or("");
    if !source.is_empty() {
        meta_parts.push(format!("来源：{}", source_label(source)));
    }

    ParsedItem {
        id: string_field(value, "itemId"),
        kind_key,
        kind_label,
        title,
        has_song_title,
        meta: meta_parts.join(" · "),
        credit: format_credit(value),
        cue: value
            .get("cue")
            .and_then(Value::as_str)
            .filter(|cue| !cue.trim().is_empty())
            .map(|cue| format!("提示：{}", cue.trim()))
            .unwrap_or_default(),
    }
}

fn parse_pending_item(value: &Value, index: usize) -> PendingItemData {
    let kind_key = value
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("song")
        .to_string();
    let kind_label = if kind_key == "blindbox" {
        "盲盒点歌".to_string()
    } else {
        "歌曲点歌".to_string()
    };
    let raw_value = string_field(value, "value");
    let title = if kind_key == "blindbox" {
        format!("盲盒 · {}", raw_value)
    } else {
        raw_value
    };
    let nick = value
        .get("nick")
        .and_then(Value::as_str)
        .filter(|nick| !nick.trim().is_empty())
        .unwrap_or("匿名观众")
        .to_string();
    let badge = value
        .get("badge")
        .and_then(Value::as_object)
        .map(|badge| {
            let name = badge
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("粉丝团");
            let level = badge.get("level").and_then(Value::as_f64).unwrap_or(0.0);
            if name.trim().is_empty() {
                format!("Lv.{}", display_number(level))
            } else {
                format!("{} Lv.{}", name.trim(), display_number(level))
            }
        })
        .unwrap_or_default();
    let source = value.get("source").and_then(Value::as_str).unwrap_or("");
    let mut flags = Vec::new();
    if value.get("full").and_then(Value::as_bool) == Some(true) {
        flags.push("队列已满");
    }
    if value.get("dup").and_then(Value::as_bool) == Some(true) {
        flags.push("重复点歌");
    }
    PendingItemData {
        request_id: string_field(value, "requestId"),
        kind_key,
        kind_label,
        title,
        nick,
        badge,
        meta: if source.is_empty() {
            "来源未知".to_string()
        } else {
            format!("来源：{}", source_label(source))
        },
        flags: flags.join(" · "),
        is_first: index == 0,
    }
}

fn parse_sung_item(value: &Value, index: usize) -> SungItemData {
    let title = {
        let title = string_field(value, "title");
        if title.trim().is_empty() {
            format!("未命名曲目 {}", index + 1)
        } else {
            title
        }
    };
    let meta = value
        .get("nick")
        .and_then(Value::as_str)
        .filter(|nick| !nick.trim().is_empty())
        .map(|nick| format!("点歌：{nick}"))
        .unwrap_or_else(|| "手动或历史曲目".to_string());
    let ms = value.get("ms").and_then(Value::as_i64).unwrap_or(0);
    SungItemData {
        index_label: format!("#{:02}", index + 1),
        song_id: string_field(value, "songId"),
        title,
        meta,
        duration_text: format_duration(ms),
    }
}

fn parse_restore(value: Option<&Value>) -> Option<RestoreSummary> {
    let value = value.filter(|value| value.is_object())?;
    let session_id = string_field(value, "sessionId");
    let sung = value.get("sung").and_then(Value::as_i64).unwrap_or(0);
    let total_ms = value.get("totalMs").and_then(Value::as_i64).unwrap_or(0);
    let wall_ms = value.get("wallMs").and_then(Value::as_i64).unwrap_or(0);
    let total_text = format_duration(total_ms);
    let wall_text = format_duration(wall_ms);
    Some(RestoreSummary {
        session_id: session_id.clone(),
        summary: format!(
            "场次 {} · 已唱 {} 首 · 直播 {} · 演唱 {}",
            if session_id.is_empty() {
                "未知"
            } else {
                session_id.as_str()
            },
            sung,
            wall_text,
            total_text
        ),
        sung_count: sung,
        total_text,
        wall_text,
    })
}

fn parse_overlay(walkman_scene: &Value, state: &Value, timers: &Value) -> OverlaySnapshot {
    let layout = state.pointer("/settings/layout").unwrap_or(&Value::Null);
    let panel = layout.get("panel").unwrap_or(&Value::Null);
    let reveal = layout.get("reveal").unwrap_or(&Value::Null);
    let ambient = layout.get("ambient").unwrap_or(&Value::Null);
    let string_value = |object: &Value, key: &str, fallback: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or(fallback)
            .to_string()
    };
    let bool_value = |object: &Value, key: &str, fallback: bool| {
        object.get(key).and_then(Value::as_bool).unwrap_or(fallback)
    };
    OverlaySnapshot {
        form: string_value(panel, "form", "walkman"),
        theme: string_value(panel, "theme", "sakura"),
        panel_x: display_number(number_setting(panel, "x", 5.0)),
        panel_y: display_number(number_setting(panel, "y", 15.0)),
        panel_width: display_number(number_setting(panel, "w", 52.0)),
        panel_scale: display_number(number_setting(panel, "scale", 1.0) * 100.0),
        panel_opacity: display_number(number_setting(panel, "bgOpacity", 0.78) * 100.0),
        list_count: display_number(number_setting(panel, "listCount", 5.0)),
        header_text: string_value(panel, "hdrText", "NOW SINGING"),
        brand_text: string_value(panel, "brandText", "舟粥电台"),
        song_font: string_value(panel, "songFont", ""),
        timer_font: string_value(panel, "timerFont", ""),
        show_art: bool_value(panel, "showArt", true),
        show_credit: bool_value(panel, "showCredit", true),
        show_next: bool_value(panel, "showNext", true),
        show_list: bool_value(panel, "showList", true),
        show_history: bool_value(panel, "showHistory", false),
        show_brand: bool_value(panel, "showBrand", true),
        reveal_x: display_number(number_setting(reveal, "x", 10.0)),
        reveal_y: display_number(number_setting(reveal, "y", 52.0)),
        reveal_width: display_number(number_setting(reveal, "w", 80.0)),
        reveal_size: display_number(number_setting(reveal, "size", 8.0)),
        reveal_font: string_value(reveal, "font", ""),
        ambient_on: bool_value(ambient, "on", false),
        ambient_kind: string_value(ambient, "kind", "snow"),
        layout: layout.clone(),
        walkman_scene: if walkman_scene.is_null() {
            json!({})
        } else {
            walkman_scene.clone()
        },
        state: state.clone(),
        timers: timers.clone(),
    }
}

fn parse_settings(settings: &Value) -> SettingsSnapshot {
    let auto_approve_enabled = settings
        .get("autoApproveEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let auto_approve_fan_club_only = settings
        .get("autoApproveFanClubOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let auto_start_on_live = settings
        .get("autoStartOnLive")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let duplicate_policy = match settings
        .get("duplicatePolicy")
        .and_then(Value::as_str)
        .unwrap_or("allow")
    {
        "warn" | "notify" => "notify",
        "reject" => "reject",
        _ => "allow",
    }
    .to_string();
    let hotkey = |name: &str, fallback: &str| {
        settings
            .get("hotkeys")
            .and_then(|value| value.get(name))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(fallback)
            .to_ascii_uppercase()
    };
    SettingsSnapshot {
        accept_requests: settings
            .get("acceptRequests")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        review_enabled: settings
            .get("reviewEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        auto_approve_enabled,
        auto_approve_level: display_number(number_setting(settings, "autoApproveLevel", 5.0)),
        auto_approve_fan_club_only,
        queue_max: display_number(number_setting(settings, "queueMax", 0.0)),
        per_user_queue_max: display_number(number_setting(settings, "perUserQueueMax", 3.0)),
        duplicate_policy,
        undo_levels: display_number(number_setting(settings, "undoLevels", 1.0)),
        room_id: settings
            .get("anchor")
            .and_then(|anchor| anchor.get("roomId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        auto_start_on_live,
        hotkey_start_next: hotkey("startNext", "F1"),
        hotkey_break: hotkey("break", "F2"),
        hotkey_draw: hotkey("draw", "F3"),
        hotkey_undo: hotkey("undo", "F4"),
        hotkey_resing_or_skip: hotkey("resingOrSkip", "F5"),
        hotkey_approve: hotkey("approve", "F6"),
        hotkey_reject: hotkey("reject", "F7"),
        hotkey_toggle_hidden: hotkey("toggleHidden", "F9"),
    }
}

fn format_credit(value: &Value) -> String {
    let Some(credit) = value.get("credit") else {
        return String::new();
    };
    let artist = credit.get("artist").and_then(Value::as_str).unwrap_or("");
    let lyricist = credit.get("lyricist").and_then(Value::as_str).unwrap_or("");
    let composer = credit.get("composer").and_then(Value::as_str).unwrap_or("");
    format_parts(&[("歌手", artist), ("作词", lyricist), ("作曲", composer)])
}

fn format_parts(parts: &[(&str, &str)]) -> String {
    parts
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(label, value)| {
            if label.is_empty() {
                value.trim().to_string()
            } else {
                format!("{label}：{}", value.trim())
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn extra_string(song: &zhouzhou_domain::Song, key: &str) -> String {
    song.extra
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

pub(crate) fn source_label(source: &str) -> &str {
    match source {
        "manual" => "手动添加",
        "danmaku" => "弹幕点歌",
        "dyhub" => "DyHub",
        "douyin-sdk" => "抖音直播",
        "userscript" => "用户脚本",
        "auto" => "自动通过",
        other => other,
    }
}

fn timer_value(timers: &Value, key: &str) -> i64 {
    timers.get(key).and_then(Value::as_i64).unwrap_or(0).max(0)
}

fn number_setting(settings: &Value, key: &str, fallback: f64) -> f64 {
    settings
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
        .max(0.0)
}

fn string_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn display_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        let mut formatted = format!("{value:.2}");
        while formatted.ends_with('0') {
            formatted.pop();
        }
        if formatted.ends_with('.') {
            formatted.pop();
        }
        formatted
    }
}

pub fn format_duration(ms: i64) -> String {
    let total_seconds = ms.max(0) / 1000;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn duration_formatting_handles_hours_and_negative_values() {
        assert_eq!(format_duration(-1), "00:00");
        assert_eq!(format_duration(65_000), "01:05");
        assert_eq!(format_duration(3_723_000), "01:02:03");
    }

    #[test]
    fn danmaku_parser_preserves_the_four_stage_chain_and_legacy_text() {
        let events = parse_danmaku_events(&json!({
            "recentEvents": [{
                "at": 42,
                "kind": "request",
                "label": "点歌识别",
                "text": "排队 夜曲",
                "eventId": "evt-1",
                "source": "dyhub",
                "roomId": "728800",
                "nick": "小舟",
                "requestId": "req-1",
                "itemId": "request_req-1",
                "rawText": "排队 夜曲",
                "recognition": "识别为歌曲：夜曲",
                "ruleHit": "自动通过规则命中",
                "finalAction": "已自动进入队列"
            },
            {
                "at": 43,
                "kind": "chat",
                "text": "旧格式弹幕"
            }]
        }));

        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event_id, "evt-1");
        assert_eq!(events[0].request_id, "req-1");
        assert_eq!(events[0].raw_text, "排队 夜曲");
        assert_eq!(events[0].recognition, "识别为歌曲：夜曲");
        assert_eq!(events[0].rule_hit, "自动通过规则命中");
        assert_eq!(events[0].final_action, "已自动进入队列");
        assert_eq!(events[1].raw_text, "旧格式弹幕");
    }

    #[test]
    fn workflow_parser_preserves_all_states_and_derives_missing_counts() {
        let workflow = parse_workflow(&json!({
            "generatedAt": 20_000,
            "items": [
                {"itemId":"r1","requestId":"r1","kind":"song","title":"待处理","status":"pending"},
                {"itemId":"q1","kind":"song","title":"已接受","status":"accepted"},
                {"itemId":"q2","kind":"song","title":"播放中","status":"playing","statusLabel":"播放中"},
                {"itemId":"q3","kind":"song","title":"已完成","status":"completed"},
                {"itemId":"q4","kind":"song","title":"失败","status":"failed","reason":"规则拒绝"},
                {"itemId":"q5","kind":"song","title":"跳过","status":"skipped"}
            ]
        }));
        assert_eq!(workflow.generated_at, 20_000);
        assert_eq!(workflow.total_count, 6);
        assert_eq!(workflow.pending_count, 1);
        assert_eq!(workflow.accepted_count, 1);
        assert_eq!(workflow.playing_count, 1);
        assert_eq!(workflow.completed_count, 1);
        assert_eq!(workflow.failed_count, 1);
        assert_eq!(workflow.skipped_count, 1);
        assert_eq!(workflow.items[4].reason, "规则拒绝");
        assert_eq!(workflow.items[5].status_label, "已跳过");
    }

    #[test]
    fn snapshot_prefers_revealed_blindbox_title_and_reverses_history() {
        let view = json!({
            "state": {
                "status": "idle",
                "queue": [{
                    "itemId": "q_2",
                    "kind": "blindbox",
                    "value": "流行",
                    "title": "晴天",
                    "nick": "小舟",
                    "source": "manual"
                }],
                "pending": [],
                "sung": [
                    {"itemId": "q_0", "title": "第一首", "ms": 1000},
                    {"itemId": "q_1", "title": "第二首", "ms": 2000}
                ],
                "settings": {}
            },
            "timers": {
                "wallMs": 65000,
                "songMs": 0,
                "totalMs": 3000,
                "breakMs": 0
            },
            "last": null,
            "serverTime": 100000
        });
        let snapshot = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(snapshot.queue[0].title, "晴天");
        assert_eq!(snapshot.sung[0].title, "第二首");
        assert_eq!(snapshot.sung[0].index_label, "#02");
        assert_eq!(snapshot.wall_text, "01:05");
        assert_eq!(snapshot.status_key, "standby");
        assert_eq!(snapshot.settings.auto_approve_level, "5");
    }

    #[test]
    fn queue_rows_mark_only_song_or_revealed_blindbox_editable() {
        let view = json!({
            "state": {
                "queue": [
                    {"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"},
                    {"itemId": "q2", "kind": "blindbox", "value": "流行", "title": ""},
                    {"itemId": "q3", "kind": "blindbox", "value": "流行", "title": "夜曲"}
                ],
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let snapshot = build_snapshot(&view, &SongLibrary::default());
        assert!(snapshot.queue[0].editable);
        assert!(!snapshot.queue[1].editable);
        assert!(snapshot.queue[2].editable);
        for (index, entry) in view["state"]["queue"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let current = parse_current_item(entry).unwrap();
            assert_eq!(current.has_song_title, snapshot.queue[index].editable);
        }
    }

    #[test]
    fn queue_items_distinguish_queued_playing_and_paused_states() {
        let mut view = json!({
            "state": {
                "status": "idle",
                "queue": [
                    {"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"},
                    {"itemId": "q2", "kind": "song", "value": "夜曲", "title": "夜曲"}
                ],
                "current": {"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"},
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let idle = build_snapshot(&view, &SongLibrary::default());
        assert!(!idle.queue[0].is_current);
        assert_eq!(idle.queue[0].status_key, "queued");
        assert_eq!(idle.queue[0].status_label, "已入队");
        assert!(!idle.queue[1].is_current);
        assert_eq!(idle.queue[1].status_label, "已入队");

        view["state"]["status"] = json!("singing");
        let singing = build_snapshot(&view, &SongLibrary::default());
        assert!(singing.queue[0].is_current);
        assert_eq!(singing.queue[0].status_key, "playing");
        assert_eq!(singing.queue[0].status_label, "播放中");
        assert!(!singing.queue[1].is_current);
        assert_eq!(singing.queue[1].status_key, "queued");
        assert_eq!(singing.status_label, "播放中");

        view["state"]["status"] = json!("break");
        view["state"]["break"] = json!({"resumeTo": "singing"});
        let paused = build_snapshot(&view, &SongLibrary::default());
        assert!(paused.paused_song);
        assert_eq!(paused.status_key, "break");
        assert_eq!(paused.status_label, "已暂停");
        assert!(paused.queue[0].is_current);
        assert_eq!(paused.queue[0].status_key, "paused");
        assert_eq!(paused.queue[0].status_label, "已暂停");
        assert!(!paused.queue[1].is_current);
        assert_eq!(paused.queue[1].status_label, "已入队");

        view["state"]["break"] = json!({"resumeTo": "idle"});
        let resting = build_snapshot(&view, &SongLibrary::default());
        assert!(!resting.paused_song);
        assert_eq!(resting.status_label, "休息中");
        assert!(!resting.queue[0].is_current);
        assert_eq!(resting.queue[0].status_label, "已入队");
    }

    #[test]
    fn queue_durations_use_payload_fields_library_and_unknown() {
        let library: SongLibrary = serde_json::from_value(json!({
            "songs": [
                {"id": "song-1", "title": "晴天", "aliases": ["晴"], "durationSec": 269},
                {"id": "song-2", "title": "夜曲", "durationSec": 226}
            ]
        }))
        .unwrap();
        let view = json!({
            "state": {
                "status": "idle",
                "queue": [
                    {"itemId": "q1", "kind": "song", "title": "A", "durationMs": 65000, "durationSec": 999},
                    {"itemId": "q2", "kind": "song", "title": "B", "durationSec": 125},
                    {"itemId": "q3", "kind": "song", "title": "C", "duration": "1:02:03"},
                    {"itemId": "q4", "kind": "song", "title": "晴天"},
                    {"itemId": "q5", "kind": "song", "title": "晴"},
                    {"itemId": "q6", "kind": "song", "title": "未知曲目"},
                    {"itemId": "q7", "kind": "song", "title": "D", "durationSec": 0},
                    {"itemId": "q8", "kind": "song", "title": "E", "duration": "bad"},
                    {"itemId": "q9", "kind": "blindbox", "value": "流行"}
                ],
                "current": {"itemId": "q4", "kind": "song", "title": "晴天"},
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let snapshot = build_snapshot(&view, &library);
        assert_eq!(snapshot.queue[0].duration_text, "01:05");
        assert_eq!(snapshot.queue[1].duration_text, "02:05");
        assert_eq!(snapshot.queue[2].duration_text, "01:02:03");
        assert_eq!(snapshot.queue[3].duration_text, "04:29");
        assert_eq!(snapshot.queue[4].duration_text, "04:29");
        assert_eq!(snapshot.queue[5].duration_text, "未知");
        assert_eq!(snapshot.queue[6].duration_text, "未知");
        assert_eq!(snapshot.queue[7].duration_text, "未知");
        assert_eq!(snapshot.queue[8].duration_text, "未知");
        assert_eq!(snapshot.duration_sec, Some(269));
    }

    #[test]
    fn workflow_reconciles_stale_playback_state_with_queue() {
        let mut view = json!({
            "state": {
                "status": "idle",
                "queue": [
                    {"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"},
                    {"itemId": "q2", "kind": "song", "value": "夜曲", "title": "夜曲"}
                ],
                "current": {"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"},
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "workflow": {
                "items": [
                    {"itemId": "q1", "title": "晴天", "status": "playing", "statusLabel": "播放中"},
                    {"itemId": "q2", "title": "夜曲", "status": "accepted", "statusLabel": "已接受"},
                    {"itemId": "q3", "title": "过期播放", "status": "playing"},
                    {"itemId": "q4", "title": "已唱", "status": "completed"},
                    {"itemId": "q5", "title": "失败", "status": "failed"},
                    {"itemId": "q6", "title": "挂起", "status": "suspended"}
                ]
            },
            "last": null,
            "serverTime": 1
        });
        let idle = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(idle.workflow.items[0].status_key, "accepted");
        assert_eq!(idle.workflow.items[0].status_label, "已入队");
        assert_eq!(idle.workflow.items[1].status_label, "已入队");
        assert_eq!(idle.workflow.items[2].status_key, "accepted");
        assert_eq!(idle.workflow.playing_count, 0);
        assert_eq!(idle.workflow.accepted_count, 3);
        assert_eq!(idle.workflow.completed_count, 1);
        assert_eq!(idle.workflow.failed_count, 1);

        view["state"]["status"] = json!("singing");
        let singing = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(singing.workflow.items[0].status_key, "playing");
        assert_eq!(singing.workflow.items[0].status_label, "播放中");
        assert_eq!(singing.workflow.playing_count, 1);
        assert_eq!(singing.workflow.accepted_count, 2);

        view["state"]["status"] = json!("break");
        view["state"]["break"] = json!({"resumeTo": "singing"});
        let paused = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(paused.workflow.items[0].status_key, "accepted");
        assert_eq!(paused.workflow.items[0].status_label, "已暂停");
        assert_eq!(paused.workflow.items[1].status_label, "已入队");
        assert_eq!(paused.workflow.playing_count, 0);
        assert_eq!(paused.workflow.accepted_count, 3);
    }

    #[test]
    fn snapshot_parses_suspended_items_separately_from_queue() {
        let view = json!({
            "state": {
                "queue": [{"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"}],
                "suspended": [
                    {"itemId": "q2", "kind": "song", "value": "稻香", "title": "稻香", "nick": "小舟", "suspendedAt": 500},
                    {"itemId": "q3", "kind": "blindbox", "value": "流行", "title": ""}
                ],
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let snapshot = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(snapshot.queue.len(), 1);
        assert_eq!(snapshot.suspended.len(), 2);
        assert_eq!(snapshot.suspended[0].title, "稻香");
        assert_eq!(snapshot.suspended[0].meta, "点歌：小舟");
        assert!(!snapshot.suspended[0].is_current);
        assert!(!snapshot.suspended[0].can_move_up);
        assert!(!snapshot.suspended[0].can_move_down);
        assert_eq!(snapshot.suspended[1].title, "待揭晓 · 流行");
        assert!(!snapshot.suspended[1].editable);
    }

    #[test]
    fn snapshot_surfaces_credit_cue_flags_and_restore() {
        let view = json!({
            "state": {
                "sessionId": "2026-12-29_190000",
                "startedAt": 1000,
                "endedAt": 9000,
                "status": "idle",
                "queue": [{
                    "itemId": "q_1",
                    "kind": "song",
                    "value": "晴天",
                    "title": "晴天",
                    "credit": {"artist": "周杰伦", "lyricist": "周杰伦", "composer": ""},
                    "cue": "前奏响起"
                }],
                "pending": [{
                    "requestId": "r1",
                    "kind": "blindbox",
                    "value": "流行",
                    "nick": "小舟",
                    "badge": {"name": "粉丝团", "level": 6},
                    "source": "dyhub",
                    "full": true,
                    "dup": true
                }],
                "sung": [],
                "settings": {
                    "autoApproveEnabled": false,
                    "autoApproveLevel": 7.5,
                    "duplicatePolicy": "warn",
                    "anchor": {"roomId": "123"}
                }
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": {"sessionId": "old", "sung": 2, "totalMs": 7000, "wallMs": 8000},
            "serverTime": 10000
        });
        let snapshot = build_snapshot(&view, &SongLibrary::default());
        assert!(snapshot.is_ended);
        assert_eq!(snapshot.status_key, "ended");
        assert_eq!(
            snapshot.queue[0].detail,
            "歌手：周杰伦 · 作词：周杰伦 · 提示：前奏响起"
        );
        assert_eq!(snapshot.pending[0].badge, "粉丝团 Lv.6");
        assert_eq!(snapshot.pending[0].flags, "队列已满 · 重复点歌");
        assert_eq!(
            snapshot.restore.unwrap().summary,
            "场次 old · 已唱 2 首 · 直播 00:08 · 演唱 00:07"
        );
        assert!(!snapshot.settings.auto_approve_enabled);
        assert_eq!(snapshot.settings.auto_approve_level, "7.5");
        assert_eq!(snapshot.settings.room_id, "123");
    }

    #[test]
    fn statistics_parse_camel_case_payload_and_default_when_missing() {
        let empty = parse_statistics(&Value::Null);
        assert_eq!(empty, StatisticsSnapshot::default());
        assert!(empty.weekly_hottest.is_empty());
        assert!(empty.songs.is_empty());
        assert!(empty.fans.is_empty());

        let statistics = parse_statistics(&json!({
            "generatedAt": 1_800_000_000_000i64,
            "weekStartMs": 1_798_848_000_000i64,
            "weekEndMs": 1_799_452_800_000i64,
            "weekLabel": "2026-12-29 ~ 2027-01-04",
            "sessionCount": 3,
            "totalRequests": 12,
            "totalSung": 9,
            "weeklyRequests": 7,
            "weeklySung": 5,
            "weeklyHottest": [
                {"title": "晴天", "requests": 3, "sung": 2, "weeklyRequests": 3, "weeklySung": 2},
                {"title": "青花瓷", "requests": 2, "sung": 2, "weeklyRequests": 2, "weeklySung": 1}
            ],
            "songs": [
                {"title": "晴天", "requests": 6, "sung": 4, "weeklyRequests": 3, "weeklySung": 2}
            ],
            "fans": [
                {"nick": "小舟", "requests": 5, "sung": 3, "weeklyRequests": 4, "weeklySung": 2}
            ]
        }));
        assert_eq!(statistics.week_label, "2026-12-29 ~ 2027-01-04");
        assert_eq!(statistics.session_count, 3);
        assert_eq!(statistics.total_requests, 12);
        assert_eq!(statistics.total_sung, 9);
        assert_eq!(statistics.weekly_requests, 7);
        assert_eq!(statistics.weekly_sung, 5);
        assert_eq!(statistics.weekly_hottest.len(), 2);
        assert_eq!(statistics.weekly_hottest[0].title, "晴天");
        assert_eq!(statistics.weekly_hottest[0].weekly_requests, 3);
        assert_eq!(statistics.songs[0].requests, 6);
        assert_eq!(statistics.songs[0].sung, 4);
        assert_eq!(statistics.fans[0].nick, "小舟");
        assert_eq!(statistics.fans[0].weekly_requests, 4);
    }

    #[test]
    fn sessions_parse_camel_case_payload_and_ignore_missing_ids() {
        assert!(parse_sessions(&Value::Null).is_empty());
        let sessions = parse_sessions(&json!([
            {
                "sessionId": "2026-12-29_190000",
                "createdAt": 1_800_000_000_000i64,
                "status": "active",
                "current": true,
                "canRestore": false,
                "canDelete": false,
                "eventCount": 5,
                "summary": {"sung": 2, "totalMs": 120000, "wallMs": 600000}
            },
            {
                "sessionId": "2026-12-28_190000",
                "createdAt": 1_799_900_000_000i64,
                "status": "archived",
                "restoredFrom": "2026-12-27_190000",
                "current": false,
                "canRestore": true,
                "canDelete": true,
                "eventCount": 8,
                "summary": {"sung": 4, "totalMs": 300000, "wallMs": 900000}
            },
            {"sessionId": ""}
        ]));
        assert_eq!(sessions.len(), 2);
        assert!(sessions[0].current);
        assert!(!sessions[0].can_delete);
        assert_eq!(sessions[0].sung_count, 2);
        assert_eq!(
            sessions[1].restored_from.as_deref(),
            Some("2026-12-27_190000")
        );
        assert!(sessions[1].can_restore);
        assert!(sessions[1].can_delete);
        assert_eq!(sessions[1].event_count, 8);
    }

    #[test]
    fn snapshot_parses_revision_fields_and_defaults_to_zero() {
        let view = json!({
            "state": {"queue": [], "pending": [], "sung": [], "settings": {}},
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let legacy = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(legacy.revision, 0);
        assert_eq!(legacy.library_revision, 0);

        let revised = json!({
            "revision": 42,
            "libraryRevision": 7,
            "state": {"queue": [], "pending": [], "sung": [], "settings": {}},
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let snapshot = build_snapshot(&revised, &SongLibrary::default());
        assert_eq!(snapshot.revision, 42);
        assert_eq!(snapshot.library_revision, 7);
    }
}
