use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Local, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::broadcast;
use zhouzhou_domain::{
    apply_action, build_walkman_scene, compute_statistics, derive_timers, draw_with_rng, fold, js,
    next_id, parse_bulk, recap_markdown, should_auto_start, ActionContext, ActionOutcome,
    DanmakuInput, DanmakuRouter, Decision, PendingEvent, RandomSource, SessionSlice, Song,
    SongLibrary, State, Statistics, StatsWindow, StoredEvent,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub sung: i64,
    pub total_ms: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub wall_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastSession {
    pub session_id: String,
    pub events: Vec<StoredEvent>,
    pub summary: SessionSummary,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSession {
    pub session_id: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub status: String,
    pub archived_at: Option<i64>,
    pub restored_from: Option<String>,
    pub events: Vec<StoredEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedSession {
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
    pub event_count: usize,
    pub summary: SessionSummary,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionExport {
    pub version: u32,
    pub exported_at: i64,
    pub session: ManagedSession,
    pub recap: String,
    pub events: Vec<StoredEvent>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowItem {
    pub item_id: String,
    pub request_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub value: String,
    pub nick: Option<String>,
    pub source: String,
    pub status: String,
    pub status_label: String,
    pub reason: Option<String>,
    pub requested_at: i64,
    pub accepted_at: Option<i64>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSnapshot {
    pub generated_at: i64,
    pub total_count: usize,
    pub pending_count: usize,
    pub accepted_count: usize,
    pub playing_count: usize,
    pub completed_count: usize,
    pub failed_count: usize,
    pub skipped_count: usize,
    pub items: Vec<WorkflowItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerEvent {
    pub event: String,
    pub data: Value,
}

pub trait RuntimePersistence: Send {
    fn append_events(&mut self, session_id: &str, events: &[StoredEvent]) -> Result<(), String>;
    fn replace_session(&mut self, session_id: &str, events: &[StoredEvent]) -> Result<(), String>;
    fn set_last(&mut self, last: Option<&LastSession>) -> Result<(), String>;
    fn dismiss_last(&mut self, session_id: &str) -> Result<(), String>;
    fn save_settings(&mut self, settings: &Value) -> Result<(), String>;
    fn save_library(&mut self, library: &SongLibrary) -> Result<(), String>;
    fn session_exists(&self, _session_id: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn session_records(&self) -> Result<Vec<StoredSession>, String> {
        Ok(Vec::new())
    }

    fn delete_session_record(&mut self, _session_id: &str) -> Result<bool, String> {
        Err("当前运行环境不支持场次管理".to_string())
    }

    fn history_sessions(&self) -> Result<Vec<SessionSlice>, String> {
        Ok(self
            .session_records()?
            .into_iter()
            .map(|session| SessionSlice {
                session_id: session.session_id,
                events: session.events,
            })
            .collect())
    }
}

pub struct SystemRandom;

impl RandomSource for SystemRandom {
    fn int(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        rand::Rng::random_range(&mut rand::rng(), 0..upper)
    }
}

#[derive(Clone, Debug)]
pub struct SequenceRandom {
    values: Vec<usize>,
    cursor: usize,
}

impl SequenceRandom {
    pub fn new(values: Vec<usize>) -> Self {
        Self { values, cursor: 0 }
    }
}

impl RandomSource for SequenceRandom {
    fn int(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        let value = self.values.get(self.cursor).copied().unwrap_or(0);
        self.cursor += 1;
        value % upper
    }
}

pub struct CoreRuntime {
    settings: Value,
    defaults: Value,
    library: SongLibrary,
    events: Vec<StoredEvent>,
    session_id: String,
    last: Option<LastSession>,
    router: DanmakuRouter,
    random: Box<dyn RandomSource + Send>,
    last_action_at: Option<i64>,
    last_danmaku_at: HashMap<String, i64>,
    danmaku_stats: Map<String, Value>,
    dedup_dropped: u64,
    danmaku_status: Value,
    notifications: broadcast::Sender<ServerEvent>,
    changed: tokio::sync::watch::Sender<()>,
    persistence: Option<Box<dyn RuntimePersistence>>,
}

pub struct ActionResponse {
    pub ok: bool,
    pub body: Value,
}

pub struct LibraryResponse {
    pub ok: bool,
    pub body: Value,
}

pub fn summarize(events: &[StoredEvent]) -> SessionSummary {
    let undone: HashSet<_> = events
        .iter()
        .filter(|e| e.kind == "undo")
        .filter_map(|e| e.p.get("targetSeq").and_then(Value::as_i64))
        .collect();
    let sung = events
        .iter()
        .filter(|event| event.kind == "song_finish" && !undone.contains(&event.seq))
        .count() as i64;
    let total_ms = fold_total_ms(events);
    let started_at = events
        .iter()
        .find(|event| event.kind == "session_start")
        .map(|event| event.t);
    let ended_at = events
        .iter()
        .rev()
        .find(|event| event.kind == "session_end")
        .map(|event| event.t);
    let last_t = events.last().map(|event| event.t);
    let wall_ms = started_at
        .map(|started| (ended_at.or(last_t).unwrap_or(started) - started).max(0))
        .unwrap_or(0);
    SessionSummary {
        sung,
        total_ms,
        started_at,
        ended_at,
        wall_ms,
    }
}

fn restored_from_events(events: &[StoredEvent]) -> Option<String> {
    events
        .iter()
        .rev()
        .find(|event| event.kind == "session_restore")
        .and_then(|event| event.p.get("fromSessionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn workflow_string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn workflow_optional_string(value: &Value, key: &str) -> Option<String> {
    let value = workflow_string(value, key);
    (!value.is_empty()).then_some(value)
}

fn workflow_kind(value: &Value) -> String {
    match workflow_string(value, "kind").as_str() {
        "blindbox" => "blindbox".to_string(),
        _ => "song".to_string(),
    }
}

fn workflow_status_label(status: &str) -> &'static str {
    match status {
        "pending" => "待处理",
        "accepted" => "已接受",
        "playing" => "播放中",
        "completed" => "已完成",
        "failed" => "失败",
        "skipped" => "已跳过",
        _ => "未知",
    }
}

fn workflow_title(value: &Value) -> String {
    let title = workflow_string(value, "title");
    if !title.is_empty() {
        return title;
    }
    workflow_string(value, "value")
}

fn workflow_item_mut<'a>(
    items: &'a mut [WorkflowItem],
    item_id: &str,
) -> Option<&'a mut WorkflowItem> {
    items.iter_mut().find(|item| item.item_id == item_id)
}

fn workflow_item_by_request_mut<'a>(
    items: &'a mut [WorkflowItem],
    request_id: &str,
) -> Option<&'a mut WorkflowItem> {
    items
        .iter_mut()
        .find(|item| item.request_id.as_deref() == Some(request_id))
}

fn workflow_set_status(item: &mut WorkflowItem, status: &str, at: i64, reason: Option<String>) {
    item.status = status.to_string();
    item.status_label = workflow_status_label(status).to_string();
    item.updated_at = at;
    if reason.is_some() || status != "failed" {
        item.reason = reason;
    }
    match status {
        "accepted" => item.accepted_at = Some(at),
        "playing" => item.started_at = Some(at),
        "completed" | "failed" | "skipped" => item.finished_at = Some(at),
        _ => {}
    }
}

fn workflow_item_from_payload(
    item_id: String,
    request_id: Option<String>,
    payload: &Value,
    status: &str,
    at: i64,
) -> WorkflowItem {
    WorkflowItem {
        item_id,
        request_id,
        kind: workflow_kind(payload),
        title: workflow_title(payload),
        value: workflow_string(payload, "value"),
        nick: workflow_optional_string(payload, "nick"),
        source: workflow_string(payload, "source"),
        status: status.to_string(),
        status_label: workflow_status_label(status).to_string(),
        reason: None,
        requested_at: at,
        accepted_at: (status != "pending").then_some(at),
        started_at: (status == "playing").then_some(at),
        finished_at: matches!(status, "completed" | "failed" | "skipped").then_some(at),
        updated_at: at,
    }
}

fn workflow_failure_reason(payload: &Value, fallback: &str) -> String {
    ["reason", "error", "message", "detail"]
        .iter()
        .map(|key| workflow_string(payload, key))
        .find(|value| !value.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

fn workflow_snapshot_from_events(
    events: &[StoredEvent],
    state: &State,
    now: i64,
) -> WorkflowSnapshot {
    let undone: HashSet<i64> = events
        .iter()
        .filter(|event| event.kind == "undo")
        .filter_map(|event| event.p.get("targetSeq").and_then(Value::as_i64))
        .collect();
    let mut items = Vec::<WorkflowItem>::new();

    for event in events {
        if event.kind == "undo" {
            continue;
        }
        let kind = if undone.contains(&event.seq) && event.kind == "request_auto" {
            "request_in"
        } else if undone.contains(&event.seq) {
            continue;
        } else {
            event.kind.as_str()
        };
        let payload = &event.p;
        match kind {
            "request_in" | "request_auto" => {
                let request_id = workflow_optional_string(payload, "requestId")
                    .unwrap_or_else(|| format!("event_{}", event.seq));
                let item_id = if kind == "request_auto" {
                    format!("q_{}", event.seq)
                } else {
                    format!("request_{request_id}")
                };
                let status = if kind == "request_auto" {
                    "accepted"
                } else {
                    "pending"
                };
                items.push(workflow_item_from_payload(
                    item_id,
                    Some(request_id),
                    payload,
                    status,
                    event.t,
                ));
            }
            "request_approve" => {
                let request_id = workflow_string(payload, "requestId");
                if request_id.is_empty() {
                    continue;
                }
                if let Some(item) = workflow_item_by_request_mut(&mut items, &request_id) {
                    item.item_id = format!("q_{}", event.seq);
                    workflow_set_status(item, "accepted", event.t, None);
                } else {
                    let mut item = workflow_item_from_payload(
                        format!("q_{}", event.seq),
                        Some(request_id),
                        payload,
                        "accepted",
                        event.t,
                    );
                    item.reason = Some("缺少原始点歌事件".to_string());
                    items.push(item);
                }
            }
            "request_reject" => {
                let request_id = workflow_string(payload, "requestId");
                if request_id.is_empty() {
                    continue;
                }
                if let Some(item) = workflow_item_by_request_mut(&mut items, &request_id) {
                    workflow_set_status(
                        item,
                        "failed",
                        event.t,
                        Some("主播拒绝了这条点歌".to_string()),
                    );
                } else {
                    let mut item = workflow_item_from_payload(
                        format!("request_{request_id}"),
                        Some(request_id),
                        payload,
                        "failed",
                        event.t,
                    );
                    item.reason = Some("主播拒绝了这条点歌".to_string());
                    items.push(item);
                }
            }
            "queue_add" => {
                let item_id = workflow_optional_string(payload, "itemId")
                    .unwrap_or_else(|| format!("q_{}", event.seq));
                items.push(workflow_item_from_payload(
                    item_id, None, payload, "accepted", event.t,
                ));
            }
            "queue_rename" => {
                let item_id = workflow_string(payload, "itemId");
                if let Some(item) = workflow_item_mut(&mut items, &item_id) {
                    let title = workflow_string(payload, "title");
                    if !title.is_empty() {
                        item.title = title.clone();
                        item.value = title;
                    }
                    item.updated_at = event.t;
                }
            }
            "blindbox_draw" => {
                let item_id = workflow_string(payload, "itemId");
                if let Some(item) = workflow_item_mut(&mut items, &item_id) {
                    let title = workflow_string(payload, "title");
                    if !title.is_empty() {
                        item.title = title;
                    }
                    item.updated_at = event.t;
                }
            }
            "song_start" | "song_resing" => {
                let item_id = workflow_optional_string(payload, "itemId").or_else(|| {
                    items
                        .iter()
                        .rev()
                        .find(|item| item.status == "accepted")
                        .map(|item| item.item_id.clone())
                });
                if let Some(item_id) = item_id {
                    if let Some(item) = workflow_item_mut(&mut items, &item_id) {
                        workflow_set_status(item, "playing", event.t, None);
                    }
                }
            }
            "song_finish" | "song_skip" => {
                let skipping = kind == "song_skip";
                let current = match workflow_optional_string(payload, "itemId") {
                    Some(id) => workflow_item_mut(&mut items, &id),
                    None => items.iter_mut().rev().find(|item| {
                        item.status == "playing" || (skipping && item.status == "accepted")
                    }),
                };
                if let Some(item) = current {
                    let status = if skipping { "skipped" } else { "completed" };
                    workflow_set_status(item, status, event.t, None);
                }
                if let Some(next_id) = payload.get("nextItemId").and_then(Value::as_str) {
                    if let Some(next) = workflow_item_mut(&mut items, next_id) {
                        workflow_set_status(next, "playing", event.t, None);
                    }
                }
            }
            "queue_clear" => {
                if let Some(ids) = payload.get("itemIds").and_then(Value::as_array) {
                    let cleared: HashSet<_> = ids.iter().filter_map(Value::as_str).collect();
                    for item in &mut items {
                        if cleared.contains(item.item_id.as_str()) {
                            workflow_set_status(item, "failed", event.t, Some("已清空队列".into()));
                        }
                    }
                }
            }
            "queue_remove" => {
                let item_id = workflow_string(payload, "itemId");
                if let Some(item) = workflow_item_mut(&mut items, &item_id) {
                    workflow_set_status(item, "failed", event.t, Some("已从队列移除".to_string()));
                }
            }
            "request_failed" | "request_error" | "song_failed" | "song_error"
            | "playback_failed" | "queue_failed" | "workflow_failed" => {
                let request_id = workflow_optional_string(payload, "requestId");
                let item_id = workflow_optional_string(payload, "itemId").or_else(|| {
                    request_id.as_deref().and_then(|request_id| {
                        items
                            .iter()
                            .find(|item| item.request_id.as_deref() == Some(request_id))
                            .map(|item| item.item_id.clone())
                    })
                });
                let item_id = item_id.unwrap_or_else(|| format!("event_{}", event.seq));
                if let Some(item) = workflow_item_mut(&mut items, &item_id) {
                    workflow_set_status(
                        item,
                        "failed",
                        event.t,
                        Some(workflow_failure_reason(payload, "处理失败")),
                    );
                } else {
                    let mut item =
                        workflow_item_from_payload(item_id, request_id, payload, "failed", event.t);
                    item.reason = Some(workflow_failure_reason(payload, "处理失败"));
                    items.push(item);
                }
            }
            _ => {}
        }
    }

    for request in &state.pending {
        if !items
            .iter()
            .any(|item| item.request_id.as_deref() == Some(request.request_id.as_str()))
        {
            let payload = serde_json::to_value(request).unwrap_or_else(|_| json!({}));
            items.push(workflow_item_from_payload(
                format!("request_{}", request.request_id),
                Some(request.request_id.clone()),
                &payload,
                "pending",
                request.at,
            ));
        }
    }

    for (index, queued) in state.queue.iter().enumerate() {
        let item_id = queued.item_id.clone();
        let payload = serde_json::to_value(queued).unwrap_or_else(|_| json!({}));
        if let Some(item) = workflow_item_mut(&mut items, &item_id) {
            if index == 0 && matches!(state.status, zhouzhou_domain::Status::Singing) {
                let started = state.song.started_at.or(item.started_at).unwrap_or(now);
                workflow_set_status(item, "playing", started, None);
            } else if !matches!(item.status.as_str(), "completed" | "failed" | "skipped") {
                workflow_set_status(item, "accepted", item.updated_at, None);
            }
            if item.title.is_empty() {
                item.title = workflow_title(&payload);
            }
        } else {
            let status = if index == 0 && matches!(state.status, zhouzhou_domain::Status::Singing) {
                "playing"
            } else {
                "accepted"
            };
            items.push(workflow_item_from_payload(
                item_id, None, &payload, status, queued.at,
            ));
        }
    }

    for sung in &state.sung {
        if let Some(item) = workflow_item_mut(&mut items, &sung.item_id) {
            if item.status == "completed" {
                continue;
            }
            let finished_at = sung
                .started_at
                .unwrap_or(now)
                .saturating_add(sung.ms.max(0));
            workflow_set_status(item, "completed", finished_at, None);
        } else {
            items.push(WorkflowItem {
                item_id: sung.item_id.clone(),
                request_id: None,
                kind: "song".to_string(),
                title: sung.title.clone(),
                value: sung.title.clone(),
                nick: sung.nick.clone(),
                source: "history".to_string(),
                status: "completed".to_string(),
                status_label: workflow_status_label("completed").to_string(),
                reason: None,
                requested_at: sung.started_at.unwrap_or(now),
                accepted_at: sung.started_at,
                started_at: sung.started_at,
                finished_at: Some(
                    sung.started_at
                        .unwrap_or(now)
                        .saturating_add(sung.ms.max(0)),
                ),
                updated_at: sung.started_at.unwrap_or(now),
            });
        }
    }

    let mut snapshot = WorkflowSnapshot {
        generated_at: now,
        total_count: items.len(),
        pending_count: 0,
        accepted_count: 0,
        playing_count: 0,
        completed_count: 0,
        failed_count: 0,
        skipped_count: 0,
        items,
    };
    for item in &snapshot.items {
        match item.status.as_str() {
            "pending" => snapshot.pending_count += 1,
            "accepted" => snapshot.accepted_count += 1,
            "playing" => snapshot.playing_count += 1,
            "completed" => snapshot.completed_count += 1,
            "failed" => snapshot.failed_count += 1,
            "skipped" => snapshot.skipped_count += 1,
            _ => {}
        }
    }
    snapshot
}

pub fn fold_total_ms(events: &[StoredEvent]) -> i64 {
    let undone: std::collections::HashSet<i64> = events
        .iter()
        .filter(|event| event.kind == "undo")
        .filter_map(|event| event.p.get("targetSeq").and_then(Value::as_i64))
        .collect();
    let mut accumulated = 0i64;
    let mut started_at: Option<i64> = None;
    let mut pause_start: Option<i64> = None;
    let mut paused_acc = 0i64;
    for event in events {
        if undone.contains(&event.seq) {
            continue;
        }
        let t = event.t;
        match event.kind.as_str() {
            "song_start" => {
                started_at = Some(t);
                paused_acc = 0;
                pause_start = None;
            }
            "song_finish" | "song_skip" | "queue_clear" => {
                if event.kind == "song_finish" {
                    if let Some(started) = started_at {
                        accumulated += (pause_start.unwrap_or(t) - started - paused_acc).max(0);
                    }
                }
                started_at = event.p.get("nextItemId").and_then(Value::as_str).map(|_| t);
                paused_acc = 0;
                pause_start = None;
            }
            "song_resing" => {
                if let Some(started) = started_at {
                    accumulated += (pause_start.unwrap_or(t) - started - paused_acc).max(0);
                }
                started_at = Some(t);
                paused_acc = 0;
                pause_start = None;
            }
            "break_start" => pause_start = Some(t),
            "break_end" => {
                if let Some(paused_at) = pause_start {
                    paused_acc += t - paused_at;
                    pause_start = None;
                }
            }
            _ => {}
        }
    }
    accumulated
}

pub fn session_id_for(now: i64) -> String {
    let local = Local
        .timestamp_opt(now / 1000, 0)
        .single()
        .unwrap_or_else(|| Local.timestamp_opt(0, 0).unwrap());
    format!(
        "{:04}-{:02}-{:02}_{:02}{:02}{:02}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute(),
        local.second()
    )
}

fn normalize_title(value: &str) -> String {
    const IGNORED: &[char] = &[
        '·', '・', ',', '，', '.', '。', '!', '！', '?', '？', '\'', '"', '“', '”', '‘', '’', '(',
        ')', '（', '）', '-', '—', '_', '~', '～',
    ];
    value
        .to_lowercase()
        .chars()
        .filter(|character| !character.is_whitespace() && !IGNORED.contains(character))
        .collect()
}

fn local_midnight_ms(date: chrono::NaiveDate) -> Result<i64, String> {
    let naive = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "invalid local week boundary".to_string())?;
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(value) => Ok(value.timestamp_millis()),
        chrono::LocalResult::Ambiguous(first, _) => Ok(first.timestamp_millis()),
        chrono::LocalResult::None => {
            let fallback = naive + chrono::Duration::hours(1);
            Local
                .from_local_datetime(&fallback)
                .single()
                .map(|value| value.timestamp_millis())
                .ok_or_else(|| "invalid local week boundary".to_string())
        }
    }
}

fn statistics_window(now: i64) -> Result<StatsWindow, String> {
    let local = Local
        .timestamp_millis_opt(now)
        .single()
        .ok_or_else(|| "invalid local time".to_string())?;
    let date = local.date_naive();
    let days_from_monday = date.weekday().num_days_from_monday() as i64;
    let monday = date - chrono::Duration::days(days_from_monday);
    let next_monday = monday + chrono::Duration::days(7);
    let sunday = monday + chrono::Duration::days(6);
    let label = if monday.year() == sunday.year() {
        if monday.month() == sunday.month() {
            format!(
                "{}月{}日 – {}日",
                monday.month(),
                monday.day(),
                sunday.day()
            )
        } else {
            format!(
                "{}月{}日 – {}月{}日",
                monday.month(),
                monday.day(),
                sunday.month(),
                sunday.day()
            )
        }
    } else {
        format!(
            "{}年{}月{}日 – {}年{}月{}日",
            monday.year(),
            monday.month(),
            monday.day(),
            sunday.year(),
            sunday.month(),
            sunday.day()
        )
    };
    Ok(StatsWindow {
        start_ms: local_midnight_ms(monday)?,
        end_ms: local_midnight_ms(next_monday)?,
        label,
    })
}

// Patches from either editor contain only the edited fields. Keep opaque metadata,
// including OBS bounds, replacement images and custom theme details. Arrays are atomic.
fn merge_settings(target: &mut Value, patch: &Value) {
    if let (Some(existing), Some(fields)) = (target.as_object_mut(), patch.as_object()) {
        for (field, value) in fields {
            merge_settings(existing.entry(field.clone()).or_insert(Value::Null), value);
        }
    } else {
        *target = patch.clone();
    }
}

impl CoreRuntime {
    pub fn fresh(settings: Value, library: SongLibrary, now: i64) -> Self {
        let session_id = session_id_for(now);
        let initial = StoredEvent {
            seq: 1,
            t: now,
            kind: "session_new".to_string(),
            p: json!({"sessionId": session_id, "startedAt": now}),
        };
        Self::from_parts(
            settings,
            json!({}),
            library,
            vec![initial],
            session_id,
            None,
            Box::new(SystemRandom),
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        settings: Value,
        defaults: Value,
        library: SongLibrary,
        events: Vec<StoredEvent>,
        session_id: String,
        last: Option<LastSession>,
        random: Box<dyn RandomSource + Send>,
        persistence: Option<Box<dyn RuntimePersistence>>,
    ) -> Self {
        let (notifications, _) = broadcast::channel(256);
        let mut danmaku_stats = Map::new();
        for key in [
            "accepted",
            "auto",
            "pending",
            "ignored",
            "duplicate",
            "roomBlocked",
        ] {
            danmaku_stats.insert(key.to_string(), json!(0));
        }
        danmaku_stats.insert("lastDecision".to_string(), Value::Null);
        Self {
            settings,
            defaults,
            library,
            events,
            session_id,
            last,
            router: DanmakuRouter::new(),
            random,
            last_action_at: None,
            last_danmaku_at: HashMap::new(),
            danmaku_stats,
            dedup_dropped: 0,
            danmaku_status: json!({
                "state": "idle",
                "label": "未配置房间",
                "detail": "请在直播设置填写抖音房间号",
                "roomId": "",
                "resolvedRoomId": "",
                "received": 0,
                "lastAt": 0,
                "lastMessage": ""
            }),
            notifications,
            changed: tokio::sync::watch::channel(()).0,
            persistence,
        }
    }

    pub fn set_persistence(&mut self, persistence: Box<dyn RuntimePersistence>) {
        self.persistence = Some(persistence);
    }

    /// Native consumers only need to know that a fresher snapshot exists.
    /// The watch channel coalesces bursts without cloning a full SSE payload.
    pub fn changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.notifications.subscribe()
    }

    fn emit(&self, event: &str, data: Value) {
        let _ = self.notifications.send(ServerEvent {
            event: event.to_string(),
            data,
        });
    }

    pub fn settings(&self) -> &Value {
        &self.settings
    }

    pub fn defaults(&self) -> &Value {
        &self.defaults
    }

    pub fn library(&self) -> &SongLibrary {
        &self.library
    }

    pub fn replace_loaded_state(
        &mut self,
        settings: Value,
        defaults: Value,
        library: SongLibrary,
        events: Vec<StoredEvent>,
        session_id: String,
        last: Option<LastSession>,
    ) {
        self.settings = settings;
        self.defaults = defaults;
        self.library = library;
        self.events = events;
        self.session_id = session_id;
        self.last = last;
    }

    pub fn events(&self) -> &[StoredEvent] {
        &self.events
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn last(&self) -> Option<&LastSession> {
        self.last.as_ref()
    }

    pub fn last_action_at(&self) -> Option<i64> {
        self.last_action_at
    }

    pub fn last_danmaku_at(&self) -> &HashMap<String, i64> {
        &self.last_danmaku_at
    }

    pub fn danmaku_stats(&self) -> Value {
        Value::Object(self.danmaku_stats.clone())
    }

    pub fn danmaku_status(&self) -> &Value {
        &self.danmaku_status
    }

    pub fn set_danmaku_status(&mut self, status: Value, now: i64) {
        self.danmaku_status = status;
        self.push(now);
    }

    pub fn dedup_dropped(&self) -> u64 {
        self.dedup_dropped
    }

    pub fn mark_danmaku_seen(&mut self, source: &str, now: i64) {
        self.last_danmaku_at.insert(source.to_string(), now);
    }

    pub fn record_ignored_danmaku(&mut self) {
        let ignored = self
            .danmaku_stats
            .get("ignored")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        self.danmaku_stats
            .insert("ignored".to_string(), json!(ignored + 1));
    }

    pub fn state(&self) -> State {
        // Live configuration also changes outside the event log (POST /settings,
        // restored backups and the native editor). Older settings_update events
        // must not shadow these newer saved values on every replay.
        let mut state = fold(&self.events, json!({}), Some(&self.library));
        state.settings = self.settings.clone();
        state
    }

    pub fn workflow_status(&self, now: i64) -> WorkflowSnapshot {
        let state = self.state();
        workflow_snapshot_from_events(&self.events, &state, now)
    }

    pub fn view(&self, now: i64) -> Value {
        let state = self.state();
        let timers = derive_timers(&state, now);
        let workflow = workflow_snapshot_from_events(&self.events, &state, now);
        let mut state_value = serde_json::to_value(&state).unwrap_or_else(|_| json!({}));
        self.inject_credits(&mut state_value);
        let layout = state
            .settings
            .get("layout")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let walkman_scene = build_walkman_scene(&layout, &state_value).to_value();
        let last = self.last.as_ref().map(|last| {
            let mut value = serde_json::to_value(&last.summary).unwrap_or_else(|_| json!({}));
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "sessionId".to_string(),
                    Value::String(last.session_id.clone()),
                );
            }
            value
        });
        json!({
            "state": state_value,
            "timers": timers,
            "last": last,
            "danmaku": self.danmaku_status,
            "workflow": workflow,
            "render": {"walkman": walkman_scene},
            "serverTime": now
        })
    }

    fn inject_credits(&self, state_value: &mut Value) {
        if let Some(current) = state_value.get_mut("current") {
            self.inject_credit(current);
        }
        if let Some(queue) = state_value.get_mut("queue").and_then(Value::as_array_mut) {
            for item in queue {
                self.inject_credit(item);
            }
        }
    }

    fn library_song(&self, title: &str) -> Option<&Song> {
        let normalized = normalize_title(title);
        if normalized.is_empty() {
            return None;
        }
        let songs = &self.library.songs;
        songs
            .iter()
            .find(|song| normalize_title(&song.title) == normalized)
            .or_else(|| {
                songs.iter().find(|song| {
                    !song.title.trim().is_empty()
                        && song
                            .aliases()
                            .any(|alias| normalize_title(alias) == normalized)
                })
            })
    }

    fn inject_credit(&self, target: &mut Value) {
        if target.get("kind").and_then(Value::as_str) != Some("song") {
            return;
        }
        let title = target
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if title.is_empty() {
            return;
        }
        let Some(song) = self.library_song(&title) else {
            return;
        };
        let artist = song
            .extra
            .get("artist")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let lyricist = song
            .extra
            .get("lyricist")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let composer = song
            .extra
            .get("composer")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(object) = target.as_object_mut() {
            if !(artist.is_empty() && lyricist.is_empty() && composer.is_empty()) {
                object.insert(
                    "credit".to_string(),
                    json!({"artist": artist, "lyricist": lyricist, "composer": composer}),
                );
            } else {
                object.remove("credit");
            }
            if let Some(cue) = song.extra.get("cue").filter(|cue| js::truthy(Some(cue))) {
                object.insert(
                    "cue".to_string(),
                    Value::String(js::slice_utf16(&js::string(Some(cue)), 200)),
                );
            } else {
                object.remove("cue");
            }
        }
    }

    fn push(&self, now: i64) {
        self.changed.send_replace(());
        if self.notifications.receiver_count() != 0 {
            self.emit("state", self.view(now));
        }
    }

    pub fn recap(&self, now: i64) -> String {
        let state = self.state();
        let timers = derive_timers(&state, now);
        recap_markdown(&state, &timers, &self.session_id)
    }

    pub fn statistics(&self, now: i64) -> Result<Statistics, String> {
        let history = match self.persistence.as_ref() {
            Some(persistence) => persistence.history_sessions()?,
            None => Vec::new(),
        };
        let window = statistics_window(now)?;
        let library_titles: Vec<String> = self
            .library
            .songs
            .iter()
            .map(|song| song.title.clone())
            .collect();
        Ok(compute_statistics(
            &history,
            &self.session_id,
            &self.events,
            &library_titles,
            &window,
            now,
        ))
    }

    pub fn current_session(&self, now: i64) -> ManagedSession {
        let events = self.events.as_slice();
        let summary = summarize(events);
        ManagedSession {
            session_id: self.session_id.clone(),
            created_at: events.first().map(|event| event.t).unwrap_or(now),
            started_at: summary.started_at,
            ended_at: summary.ended_at,
            status: "active".to_string(),
            archived_at: None,
            restored_from: restored_from_events(events),
            current: true,
            can_restore: false,
            can_delete: false,
            event_count: events.len(),
            summary,
        }
    }

    fn session_entries(&self, now: i64) -> Result<Vec<(ManagedSession, Vec<StoredEvent>)>, String> {
        let records = match self.persistence.as_ref() {
            Some(persistence) => persistence.session_records()?,
            None => Vec::new(),
        };
        let mut entries = Vec::with_capacity(records.len() + 1);
        let mut current_seen = false;
        for record in records {
            let is_current = record.session_id == self.session_id;
            let events = if is_current {
                self.events.clone()
            } else {
                record.events
            };
            if is_current {
                current_seen = true;
            }
            let summary = summarize(&events);
            let status = if is_current {
                "active".to_string()
            } else if record.status == "ended" {
                "ended".to_string()
            } else {
                "archived".to_string()
            };
            let created_at = if record.created_at > 0 {
                record.created_at
            } else {
                events.first().map(|event| event.t).unwrap_or(now)
            };
            let restored_from = record
                .restored_from
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .or_else(|| restored_from_events(&events));
            let session = ManagedSession {
                session_id: record.session_id,
                created_at,
                started_at: summary.started_at.or(record.started_at),
                ended_at: summary.ended_at.or(record.ended_at),
                status,
                archived_at: if is_current { None } else { record.archived_at },
                restored_from,
                current: is_current,
                can_restore: !is_current,
                can_delete: !is_current,
                event_count: events.len(),
                summary,
            };
            entries.push((session, events));
        }
        if !current_seen {
            entries.push((self.current_session(now), self.events.clone()));
        }
        entries.sort_by(|(left, _), (right, _)| {
            right
                .current
                .cmp(&left.current)
                .then_with(|| right.created_at.cmp(&left.created_at))
                .then_with(|| right.session_id.cmp(&left.session_id))
        });
        Ok(entries)
    }

    pub fn managed_sessions(&self, now: i64) -> Result<Vec<ManagedSession>, String> {
        Ok(self
            .session_entries(now)?
            .into_iter()
            .map(|(session, _)| session)
            .collect())
    }

    pub fn new_session(&mut self, now: i64) -> Result<String, String> {
        self.reset(now, false)?;
        Ok(self.session_id.clone())
    }

    pub fn restore_session_from(
        &mut self,
        source_session_id: &str,
        now: i64,
    ) -> Result<String, String> {
        let source_id = source_session_id.trim();
        if source_id.is_empty() {
            return Err("场次编号不能为空".to_string());
        }
        if source_id == self.session_id {
            return Err("不能恢复当前正在使用的场次".to_string());
        }
        let Some((_, mut events)) = self
            .session_entries(now)?
            .into_iter()
            .find(|(session, _)| session.session_id == source_id)
        else {
            return Err(format!("场次不存在：{source_id}"));
        };
        if events.is_empty() {
            return Err("该场次没有可恢复的记录".to_string());
        }
        let next_seq = events
            .iter()
            .map(|event| event.seq)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| "事件序号溢出".to_string())?;
        events.push(StoredEvent {
            seq: next_seq,
            t: now,
            kind: "session_restore".to_string(),
            p: json!({"fromSessionId": source_id}),
        });
        let session_id = self.next_session_id(now)?;
        let old_id = self.session_id.clone();
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.replace_session(&session_id, &events)?;
            persistence.set_last(None)?;
            persistence.dismiss_last(&old_id)?;
        }
        self.session_id = session_id.clone();
        self.events = events;
        self.last = None;
        self.push(now);
        Ok(session_id)
    }

    pub fn delete_session(&mut self, session_id: &str, now: i64) -> Result<(), String> {
        let id = session_id.trim();
        if id.is_empty() {
            return Err("场次编号不能为空".to_string());
        }
        if id == self.session_id {
            return Err("不能删除当前正在使用的场次".to_string());
        }
        let last_deleted = self.last.as_ref().is_some_and(|last| last.session_id == id);
        {
            let Some(persistence) = self.persistence.as_mut() else {
                return Err("当前运行环境不支持场次管理".to_string());
            };
            if !persistence.delete_session_record(id)? {
                return Err(format!("场次不存在：{id}"));
            }
            if last_deleted {
                persistence.set_last(None)?;
                persistence.dismiss_last(id)?;
            }
        }
        if last_deleted {
            self.last = None;
        }
        self.push(now);
        Ok(())
    }

    pub fn export_session(&self, session_id: &str, now: i64) -> Result<SessionExport, String> {
        let id = session_id.trim();
        if id.is_empty() {
            return Err("场次编号不能为空".to_string());
        }
        let Some((session, events)) = self
            .session_entries(now)?
            .into_iter()
            .find(|(session, _)| session.session_id == id)
        else {
            return Err(format!("场次不存在：{id}"));
        };
        let state = fold(&events, self.settings.clone(), Some(&self.library));
        let end_at = state
            .ended_at
            .or(session.archived_at)
            .or_else(|| events.last().map(|event| event.t))
            .unwrap_or(now);
        let timers = derive_timers(&state, end_at);
        let recap = recap_markdown(&state, &timers, &session.session_id);
        Ok(SessionExport {
            version: 1,
            exported_at: now,
            session,
            recap,
            events,
        })
    }

    fn persist_settings(&mut self) -> Result<(), String> {
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.save_settings(&self.settings)?;
        }
        Ok(())
    }

    fn persist_library(&mut self) -> Result<(), String> {
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.save_library(&self.library)?;
        }
        Ok(())
    }

    fn next_session_id(&mut self, now: i64) -> Result<String, String> {
        let base = session_id_for(now);
        if base != self.session_id {
            let exists = self
                .persistence
                .as_ref()
                .map(|persistence| persistence.session_exists(&base))
                .transpose()?
                .unwrap_or(false);
            if !exists {
                return Ok(base);
            }
        }
        let mut suffix = 2;
        loop {
            let candidate = format!("{base}_{suffix}");
            if candidate != self.session_id {
                let exists = self
                    .persistence
                    .as_ref()
                    .map(|persistence| persistence.session_exists(&candidate))
                    .transpose()?
                    .unwrap_or(false);
                if !exists {
                    return Ok(candidate);
                }
            }
            suffix += 1;
        }
    }

    pub fn reset(&mut self, now: i64, keep_last: bool) -> Result<(), String> {
        let summary = summarize(&self.events);
        let previous = if summary.sung > 0 || summary.total_ms > 0 {
            Some(LastSession {
                session_id: self.session_id.clone(),
                events: self.events.clone(),
                summary,
            })
        } else {
            None
        };
        let old_id = self.session_id.clone();
        let session_id = self.next_session_id(now)?;
        let event = StoredEvent {
            seq: 1,
            t: now,
            kind: "session_new".to_string(),
            p: json!({"sessionId": session_id, "startedAt": now}),
        };
        self.session_id = session_id;
        self.events = vec![event];
        if keep_last {
            self.last = previous;
        } else {
            self.last = None;
        }
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.replace_session(&self.session_id, &self.events)?;
            persistence.set_last(self.last.as_ref())?;
            if !keep_last {
                persistence.dismiss_last(&old_id)?;
            }
        }
        self.push(now);
        Ok(())
    }

    pub fn restore(&mut self, now: i64) -> Result<bool, String> {
        let Some(last) = self.last.clone() else {
            return Ok(false);
        };
        let session_id = self.next_session_id(now)?;
        let mut events = last.events.clone();
        let event = StoredEvent {
            seq: events.len() as i64 + 1,
            t: now,
            kind: "session_restore".to_string(),
            p: json!({"fromSessionId": last.session_id}),
        };
        events.push(event);
        self.session_id = session_id;
        self.events = events;
        self.last = None;
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.replace_session(&self.session_id, &self.events)?;
            persistence.set_last(None)?;
            persistence.dismiss_last(&last.session_id)?;
        }
        self.push(now);
        Ok(true)
    }

    pub fn dismiss_restore(&mut self, now: i64) -> Result<(), String> {
        let old = self.last.take().map(|last| last.session_id);
        if let Some(session_id) = old {
            if let Some(persistence) = self.persistence.as_mut() {
                persistence.set_last(None)?;
                persistence.dismiss_last(&session_id)?;
            }
        }
        self.push(now);
        Ok(())
    }

    fn append_pending(
        &mut self,
        pending: &[PendingEvent],
        now: i64,
    ) -> Result<Vec<StoredEvent>, String> {
        let mut stored = Vec::with_capacity(pending.len());
        for event in pending {
            let next_seq = self.events.len() as i64 + 1;
            let event = StoredEvent {
                seq: next_seq,
                t: now,
                kind: event.kind.clone(),
                p: event.p.clone(),
            };
            self.events.push(event.clone());
            stored.push(event);
        }
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.append_events(&self.session_id, &stored)?;
        }
        Ok(stored)
    }

    pub fn perform_action(
        &mut self,
        name: &str,
        mut args: Value,
        now: i64,
    ) -> Result<ActionResponse, String> {
        self.last_action_at = Some(now);
        match name {
            "reset" => {
                self.reset(now, false)?;
                return Ok(ActionResponse {
                    ok: true,
                    body: json!({"ok": true, "reset": true}),
                });
            }
            "restore" => {
                if !self.restore(now)? {
                    return Ok(ActionResponse {
                        ok: false,
                        body: json!({"ok": false, "error": "nothing-to-restore"}),
                    });
                }
                return Ok(ActionResponse {
                    ok: true,
                    body: json!({"ok": true, "restored": true}),
                });
            }
            "dismissRestore" => {
                self.dismiss_restore(now)?;
                return Ok(ActionResponse {
                    ok: true,
                    body: json!({"ok": true}),
                });
            }
            _ => {}
        }
        let ended = self.state().ended_at.unwrap_or(0) != 0;
        if ended
            && matches!(
                name,
                "startStream" | "F1" | "consoleNext" | "addSong" | "addBlindbox" | "approve"
            )
        {
            self.reset(now, true)?;
        }
        if name == "addSong" {
            if let Some(song) = args
                .get("value")
                .and_then(Value::as_str)
                .and_then(|title| self.library_song(title))
            {
                args["value"] = Value::String(song.title.clone());
            }
        }
        let outcome = {
            let state = self.state();
            let rng = std::cell::RefCell::new(&mut *self.random);
            let draw = |tag: &str, drawn: &[String], library: &SongLibrary| {
                draw_with_rng(library, tag, drawn, &mut **rng.borrow_mut())
            };
            let context = ActionContext {
                events: &self.events,
                library: Some(&self.library),
                draw: Some(&draw),
            };
            apply_action(&state, name, &args, &context)
        };
        let pending = match outcome {
            ActionOutcome::Ok { events } => events,
            ActionOutcome::Err { error, name } => {
                let mut body = json!({"ok": false, "error": error});
                if let Some(name) = name {
                    body["name"] = Value::String(name);
                }
                return Ok(ActionResponse { ok: false, body });
            }
        };
        let stored = self.append_pending(&pending, now)?;
        if matches!(name, "endStream" | "endSession") {
            if let Some(object) = self.settings.as_object_mut() {
                object.insert("autoStartBlockedAt".to_string(), json!(now));
            }
            self.persist_settings()?;
        }
        self.emit("action", json!({"name": name, "at": now}));
        if name == "updateSettings" {
            if let Some(patch) = args.get("patch").filter(|v| v.is_object()) {
                merge_settings(&mut self.settings, patch);
                self.persist_settings()?;
            }
        }
        self.push(now);
        Ok(ActionResponse {
            ok: true,
            body: json!({"ok": true, "events": stored}),
        })
    }

    pub fn update_settings(&mut self, patch: Value, now: i64) -> Result<Value, String> {
        if !patch.is_object() {
            return Err("invalid settings patch".to_owned());
        }
        let mut updated = self.settings.clone();
        merge_settings(&mut updated, &patch);
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.save_settings(&updated)?;
        }
        self.settings = updated;
        self.push(now);
        Ok(self.settings.clone())
    }

    pub fn replace_backup(&mut self, backup: &Value, now: i64) -> Result<usize, String> {
        let settings = backup
            .get("settings")
            .filter(|settings| js::truthy(Some(settings)))
            .cloned()
            .ok_or_else(|| "bad backup".to_string())?;
        if let Some(target) = self.settings.as_object_mut() {
            if let Some(incoming) = settings.as_object() {
                for (key, value) in incoming {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
        if let Some(library) = backup.get("library").cloned() {
            let parsed: SongLibrary =
                serde_json::from_value(library).map_err(|error| error.to_string())?;
            self.library = parsed;
        }
        self.persist_settings()?;
        self.persist_library()?;
        self.push(now);
        Ok(self.library.songs.len())
    }

    pub fn backup(&self, now: i64) -> Value {
        json!({
            "version": 1,
            "exportedAt": chrono::Utc.timestamp_opt(now / 1000, ((now % 1000) * 1_000_000) as u32).single().map(|date| date.to_rfc3339()).unwrap_or_default(),
            "settings": self.settings,
            "library": self.library
        })
    }

    fn apply_song_metadata(extra: &mut Map<String, Value>, body: &Value) {
        match body.get("durationSec") {
            Some(Value::Null) => {
                extra.remove("durationSec");
            }
            Some(seconds) if seconds.is_u64() => {
                extra.insert("durationSec".into(), seconds.clone());
            }
            _ => {}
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

    pub fn library_op(&mut self, body: &Value, now: i64) -> Result<LibraryResponse, String> {
        let op = body.get("op").and_then(Value::as_str).unwrap_or("");
        let mut changed = false;
        match op {
            "add" => {
                let title = js::string(body.get("title")).trim().to_string();
                if title.is_empty() {
                    return Ok(LibraryResponse {
                        ok: false,
                        body: json!({"ok": false, "error": "empty"}),
                    });
                }
                let mut extra = Map::new();
                for field in ["artist", "lyricist", "composer", "cue"] {
                    extra.insert(
                        field.to_string(),
                        Value::String(js::string(body.get(field)).trim().to_string()),
                    );
                }
                Self::apply_song_metadata(&mut extra, body);
                let tags = body
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|tags| {
                        tags.iter()
                            .map(|tag| js::string(Some(tag)).trim().to_string())
                            .filter(|tag| !tag.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let id = self.new_song_id(now);
                self.library.songs.push(Song {
                    id,
                    title,
                    tags,
                    extra,
                });
                changed = true;
            }
            "update" => {
                let id = body.get("id").and_then(Value::as_str).unwrap_or("");
                let Some(song) = self.library.songs.iter_mut().find(|song| song.id == id) else {
                    return Ok(LibraryResponse {
                        ok: false,
                        body: json!({"ok": false, "error": "not-found"}),
                    });
                };
                if let Some(title) = body.get("title").filter(|value| !value.is_null()) {
                    song.title = js::string(Some(title)).trim().to_string();
                }
                if let Some(tags) = body.get("tags").filter(|value| !value.is_null()) {
                    song.tags = tags
                        .as_array()
                        .map(|tags| {
                            tags.iter()
                                .map(|tag| js::string(Some(tag)).trim().to_string())
                                .filter(|tag| !tag.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                }
                for field in ["artist", "lyricist", "composer", "cue"] {
                    if let Some(value) = body.get(field).filter(|value| !value.is_null()) {
                        song.extra.insert(
                            field.to_string(),
                            Value::String(js::string(Some(value)).trim().to_string()),
                        );
                    }
                }
                Self::apply_song_metadata(&mut song.extra, body);
                changed = true;
            }
            "delete" => {
                let id = body.get("id").and_then(Value::as_str).unwrap_or("");
                let Some(index) = self.library.songs.iter().position(|song| song.id == id) else {
                    return Ok(LibraryResponse {
                        ok: false,
                        body: json!({"ok": false, "error": "not-found"}),
                    });
                };
                self.library.songs.remove(index);
                changed = true;
            }
            "bulk" => {
                let text = js::string(body.get("text"));
                let parsed = parse_bulk(&text, self.library.songs.len() + 1);
                for mut song in parsed {
                    song.id = self.new_song_id(now);
                    self.library.songs.push(song);
                    changed = true;
                }
            }
            _ => {
                return Ok(LibraryResponse {
                    ok: false,
                    body: json!({"ok": false, "error": "unknown-op"}),
                });
            }
        }
        if changed {
            self.persist_library()?;
            self.push(now);
        }
        Ok(LibraryResponse {
            ok: changed,
            body: json!({"ok": changed, "count": self.library.songs.len()}),
        })
    }

    fn new_song_id(&mut self, now: i64) -> String {
        let random = self.random.int(1 << 30);
        next_id(&self.library, now, random)
    }

    pub fn ingest_danmaku(
        &mut self,
        source: &str,
        input: &DanmakuInput,
        now: i64,
    ) -> Result<Value, String> {
        self.last_danmaku_at.insert(source.to_string(), now);
        let state = self.state();
        // Resolve aliases before the router checks duplicate requests. The short
        // song prefix also handles titles ending in 盲盒 without changing their kind.
        let canonical_input = zhouzhou_domain::parse_command(&input.text)
            .filter(|command| command.kind == zhouzhou_domain::danmaku::ItemKindWire::Song)
            .and_then(|command| {
                let song = self.library_song(&command.value)?;
                (song.title != command.value).then(|| DanmakuInput {
                    text: format!("排 {}", song.title),
                    ..input.clone()
                })
            });
        let result = self.router.route(
            canonical_input.as_ref().unwrap_or(input),
            &self.settings,
            &state,
            now,
        );
        let decision = serde_json::to_value(result.decision).unwrap_or(Value::Null);
        self.danmaku_stats
            .insert("lastDecision".to_string(), decision.clone());
        let decision_key = match result.decision {
            Decision::RoomNotAllowed => "roomBlocked",
            Decision::Auto => "auto",
            Decision::Pending => "pending",
            Decision::Ignored => "ignored",
            Decision::Duplicate => "duplicate",
            Decision::Locked => "locked",
            Decision::PerUserCap => "per-user-cap",
            Decision::DuplicateSong => "duplicate-song",
        };
        let current = self
            .danmaku_stats
            .get(decision_key)
            .and_then(Value::as_u64)
            .unwrap_or(0);
        self.danmaku_stats
            .insert(decision_key.to_string(), json!(current + 1));
        if result.decision == Decision::Duplicate {
            self.dedup_dropped += 1;
        }
        if result.events.is_empty() {
            return Ok(json!({"ok": true, "decision": decision}));
        }
        let stored = self.append_pending(&result.events, now)?;
        let accepted = self
            .danmaku_stats
            .get("accepted")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        self.danmaku_stats
            .insert("accepted".to_string(), json!(accepted + 1));
        self.push(now);
        Ok(json!({"ok": true, "decision": decision, "events": stored}))
    }

    pub fn should_auto_start(&self, dyhub: Option<&Value>) -> bool {
        should_auto_start(&self.state(), dyhub, &self.settings)
    }

    pub fn auto_start(&mut self, dyhub: Option<&Value>, now: i64) -> Result<bool, String> {
        if !self.should_auto_start(dyhub) {
            return Ok(false);
        }
        if self.state().ended_at.unwrap_or(0) != 0 {
            self.reset(now, true)?;
        }
        let response = self.perform_action("startStream", json!({}), now)?;
        Ok(response.ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zhouzhou_domain::{Badge, ItemKind};

    #[test]
    fn partial_layout_preserves_nested_fields_and_broadcasts_after_a_legacy_action() {
        let mut core = CoreRuntime::fresh(
            json!({
            "anchor":{"name":"主播"}, "layout":{"deco":[{"img":"star.png"}],
                "bounds":{"w":350}, "panel":{"custom":{"ink":"#fff"},"artImage":"art.png"},
                "ambient":{"speed":1.5}}}),
            SongLibrary::default(),
            1000,
        );
        core.perform_action(
            "updateSettings",
            json!({"patch":{"layout":{"panel":{"theme":"beige"}}}}),
            1100,
        )
        .unwrap();
        let mut rx = core.subscribe();
        let updated=core.update_settings(json!({"layout":{"panel":{"theme":"mint","custom":{"bg":"#abcdef"}},"ambient":{"on":true}},"anchor":{"roomId":"42"}}),1200).unwrap();
        assert_eq!(
            updated["layout"]["panel"],
            json!({"theme":"mint","artImage":"art.png","custom":{"ink":"#fff","bg":"#abcdef"}})
        );
        assert_eq!(updated["layout"]["ambient"], json!({"on":true,"speed":1.5}));
        assert_eq!(updated["layout"]["bounds"]["w"], 350);
        assert_eq!(updated["layout"]["deco"][0]["img"], "star.png");
        assert_eq!(updated["anchor"]["name"], "主播");
        assert_eq!(core.state().settings, updated);
        assert_eq!(rx.try_recv().unwrap().data["state"]["settings"], updated);
        core.update_settings(json!({"layout":{"deco":[]}}), 1300)
            .unwrap();
        assert_eq!(core.settings()["layout"]["deco"], json!([]));
        assert!(core.update_settings(Value::Null, 1400).is_err());
    }

    fn make_runtime() -> CoreRuntime {
        let mut runtime =
            CoreRuntime::fresh(json!({"autoApproveLevel":5}), SongLibrary::default(), 1_000);
        runtime.random = Box::new(SequenceRandom::new(vec![0, 0, 0, 0]));
        runtime
    }

    #[test]
    fn action_flow_updates_view_and_persists_events() {
        let mut runtime = make_runtime();
        assert!(
            runtime
                .perform_action("addSong", json!({"value":"晴天"}), 2_000)
                .unwrap()
                .ok
        );
        assert!(runtime.perform_action("F1", json!({}), 3_000).unwrap().ok);
        let view = runtime.view(10_000);
        assert_eq!(view["state"]["status"], "singing");
        assert_eq!(view["timers"]["wallMs"], 7_000);
        assert_eq!(view["timers"]["songMs"], 7_000);
    }

    #[test]
    fn ended_stream_resets_before_next_song_and_keeps_restore() {
        let mut runtime = make_runtime();
        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 2_000)
            .unwrap();
        runtime.perform_action("F1", json!({}), 3_000).unwrap();
        runtime.perform_action("F1", json!({}), 8_000).unwrap();
        runtime
            .perform_action("endStream", json!({}), 9_000)
            .unwrap();
        assert!(runtime.last().is_none());
        runtime
            .perform_action("addSong", json!({"value":"稻香"}), 10_000)
            .unwrap();
        assert_eq!(runtime.state().queue.len(), 1);
        assert_eq!(runtime.state().queue[0].title, "稻香");
        assert!(runtime.last().is_some());
    }

    #[test]
    fn fan_club_danmaku_is_auto_approved() {
        let mut runtime = make_runtime();
        let input = DanmakuInput {
            nick: Some("小舟".into()),
            badge: Some(Badge {
                name: "粉丝团".into(),
                level: 6.0,
            }),
            text: "排队 晴天".into(),
            ts: Some(4_500),
            source: "dyhub".into(),
            room_id: None,
        };
        let result = runtime.ingest_danmaku("dyhub", &input, 5_000).unwrap();
        assert_eq!(result["decision"], "auto");
        assert_eq!(runtime.state().queue.len(), 1);
        assert_eq!(runtime.state().queue[0].kind, ItemKind::Song);
    }

    #[test]
    fn backup_restore_and_recap_work() {
        let mut runtime = make_runtime();
        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 2_000)
            .unwrap();
        runtime.perform_action("F1", json!({}), 3_000).unwrap();
        runtime.perform_action("F1", json!({}), 13_000).unwrap();
        let recap = runtime.recap(14_000);
        assert!(recap.contains("已唱 1 首"));
        assert!(recap.contains("1. 晴天（10s）"));
        let backup = runtime.backup(14_000);
        let mut restored = make_runtime();
        restored.replace_backup(&backup, 15_000).unwrap();
        assert_eq!(restored.library().songs.len(), 0);
    }

    #[test]
    fn console_transitions_replay_and_undo_as_one_event() {
        for action in ["consoleNext", "consoleSkip", "consoleClear"] {
            let mut runtime = make_runtime();
            for (at, title) in [(2_000, "晴天"), (3_000, "稻香")] {
                runtime
                    .perform_action("addSong", json!({"value": title}), at)
                    .unwrap();
            }
            runtime.perform_action("F1", json!({}), 4_000).unwrap();
            let before = runtime.workflow_status(5_000);
            assert!(runtime.perform_action(action, json!({}), 6_000).unwrap().ok);
            let after = runtime.workflow_status(7_000);
            assert_eq!(
                runtime.current_session(7_000).summary.sung,
                i64::from(action == "consoleNext")
            );
            if action == "consoleClear" {
                assert_eq!(after.failed_count, 2);
                assert_eq!(after.playing_count, 0);
            } else {
                let expected = if action == "consoleNext" {
                    "completed"
                } else {
                    "skipped"
                };
                assert_eq!(after.items[0].status, expected);
                assert_eq!(after.items[1].status, "accepted");
                assert_eq!(after.items[1].started_at, None);
                assert_eq!(after.playing_count, 0);
            }
            assert!(runtime.perform_action("F4", json!({}), 8_000).unwrap().ok);
            assert_eq!(
                runtime.workflow_status(9_000).items,
                before.items,
                "{action}"
            );
        }
    }

    #[test]
    fn aliases_resolve_before_queueing_and_duplicate_checks() {
        let mut runtime = make_runtime();
        runtime.settings["duplicatePolicy"] = json!("reject");
        runtime.settings["reviewEnabled"] = json!(false);
        runtime
            .library_op(
                &json!({"op":"add", "title":"晴天", "aliases":["Sunny"]}),
                1_500,
            )
            .unwrap();
        let input = DanmakuInput {
            text: "排队 SUn-ny".into(),
            ..Default::default()
        };
        runtime.ingest_danmaku("dyhub", &input, 2_000).unwrap();
        assert_eq!(runtime.state().queue[0].title, "晴天");
        let original = DanmakuInput {
            text: "排队 晴天".into(),
            ..input
        };
        let result = runtime.ingest_danmaku("dyhub", &original, 6_000).unwrap();
        assert_eq!(result["decision"], "duplicate-song");
        runtime
            .perform_action("addSong", json!({"value":"sunny"}), 7_000)
            .unwrap();
        assert_eq!(runtime.state().queue[1].title, "晴天");
    }

    #[test]
    fn workflow_status_is_replayed_from_events_without_synthetic_rows() {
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
                p: json!({"itemId":"skip-1","kind":"song","value":"跳过曲"}),
            },
            StoredEvent {
                seq: 3,
                t: 3_000,
                kind: "song_skip".into(),
                p: json!({"itemId":"skip-1"}),
            },
            StoredEvent {
                seq: 4,
                t: 4_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"play-1","kind":"song","value":"播放曲"}),
            },
            StoredEvent {
                seq: 5,
                t: 5_000,
                kind: "song_start".into(),
                p: json!({"itemId":"play-1"}),
            },
            StoredEvent {
                seq: 6,
                t: 6_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"done-1","kind":"song","value":"完成曲"}),
            },
            StoredEvent {
                seq: 7,
                t: 7_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"play-1"}),
            },
            StoredEvent {
                seq: 8,
                t: 8_000,
                kind: "song_start".into(),
                p: json!({"itemId":"done-1"}),
            },
            StoredEvent {
                seq: 9,
                t: 9_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"done-1"}),
            },
            StoredEvent {
                seq: 10,
                t: 10_000,
                kind: "request_in".into(),
                p: json!({"requestId":"r-accepted","kind":"song","value":"已接受曲","nick":"小舟"}),
            },
            StoredEvent {
                seq: 11,
                t: 11_000,
                kind: "request_approve".into(),
                p: json!({"requestId":"r-accepted"}),
            },
            StoredEvent {
                seq: 12,
                t: 12_000,
                kind: "request_in".into(),
                p: json!({"requestId":"r-pending","kind":"song","value":"待处理曲"}),
            },
            StoredEvent {
                seq: 13,
                t: 13_000,
                kind: "request_in".into(),
                p: json!({"requestId":"r-failed","kind":"song","value":"失败曲"}),
            },
            StoredEvent {
                seq: 14,
                t: 14_000,
                kind: "request_reject".into(),
                p: json!({"requestId":"r-failed"}),
            },
        ];
        let runtime = CoreRuntime::from_parts(
            json!({}),
            json!({}),
            SongLibrary::default(),
            events,
            "s1".into(),
            None,
            Box::new(SequenceRandom::new(vec![])),
            None,
        );

        let workflow = runtime.workflow_status(20_000);
        assert_eq!(workflow.pending_count, 1);
        assert_eq!(workflow.accepted_count, 1);
        assert_eq!(workflow.playing_count, 0);
        assert_eq!(workflow.completed_count, 2);
        assert_eq!(workflow.failed_count, 1);
        assert_eq!(workflow.skipped_count, 1);
        assert_eq!(workflow.total_count, 6);
        assert_eq!(
            workflow
                .items
                .iter()
                .find(|item| item.item_id == "skip-1")
                .unwrap()
                .status,
            "skipped"
        );
        assert_eq!(
            workflow
                .items
                .iter()
                .find(|item| item.request_id.as_deref() == Some("r-failed"))
                .unwrap()
                .reason
                .as_deref(),
            Some("主播拒绝了这条点歌")
        );
    }

    #[test]
    fn statistics_window_labels_cover_same_month_cross_month_and_cross_year() {
        let label_for = |year: i32, month: u32, day: u32| {
            let now = Local
                .with_ymd_and_hms(year, month, day, 12, 0, 0)
                .single()
                .unwrap()
                .timestamp_millis();
            statistics_window(now).unwrap()
        };

        let same_month = label_for(2026, 6, 10);
        assert_eq!(same_month.label, "6月8日 – 14日");

        let cross_month = label_for(2026, 6, 30);
        assert_eq!(cross_month.label, "6月29日 – 7月5日");

        let cross_year = label_for(2026, 12, 29);
        assert_eq!(cross_year.label, "2026年12月28日 – 2027年1月3日");
    }
}
