use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{Datelike, Local, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::broadcast;
use zhouzhou_domain::{
    apply_action, build_walkman_scene, compute_statistics, derive_timers, draw_with_rng, fold, js,
    next_id, parse_bulk, recap_markdown, should_auto_start, song_title, ActionContext,
    ActionOutcome, DanmakuInput, DanmakuRouter, Decision, PendingEvent, RandomSource, SessionSlice,
    Song, SongLibrary, State, Statistics, StatsWindow, StoredEvent,
};

mod metadata;
mod playback;
mod queue_binding;
mod request_feedback;
pub use metadata::MetadataResolution;
pub use queue_binding::QueueBindingResolution;
pub mod library_tx;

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
    #[serde(skip)]
    pub encoded: Option<Arc<str>>,
}

#[derive(Clone)]
pub struct ViewParts {
    pub session_id: String,
    pub state: Arc<Value>,
    pub timers: Value,
    pub playback: Value,
    pub last: Value,
    pub danmaku: Arc<Value>,
    pub workflow: Arc<Value>,
    pub walkman: Arc<Value>,
    pub revision: u64,
    pub library_revision: u64,
    pub state_revision: u64,
    pub server_time: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewRef<'a> {
    danmaku: &'a Value,
    last: &'a Value,
    library_revision: u64,
    playback: &'a Value,
    render: ViewRenderRef<'a>,
    revision: u64,
    server_time: i64,
    session_id: &'a str,
    state: &'a Value,
    state_revision: u64,
    timers: &'a Value,
    workflow: &'a Value,
}

#[derive(Serialize)]
struct ViewRenderRef<'a> {
    walkman: &'a Value,
}

struct CachedState {
    data_revision: u64,
    state: Arc<State>,
}

struct CachedStateValue {
    data_revision: u64,
    value: Arc<Value>,
}

struct CachedViewStateValue {
    data_revision: u64,
    library_revision: u64,
    value: Arc<Value>,
}

#[derive(Clone, Debug)]
enum WorkflowNowPatch {
    PlayingStarted { item_index: usize },
    FixedUpdatedAt { item_index: usize, updated_at: i64 },
    SungExisting { item_index: usize, ms: i64 },
    SungNew { item_index: usize, ms: i64 },
}

struct CachedWorkflow {
    data_revision: u64,
    snapshot: WorkflowSnapshot,
    now_patches: Vec<WorkflowNowPatch>,
    base_now: i64,
    value: Arc<Value>,
}

struct CachedWalkmanScene {
    data_revision: u64,
    scene: Arc<Value>,
}

struct CachedStatistics {
    data_revision: u64,
    week_start_ms: i64,
    week_end_ms: i64,
    week_label: String,
    statistics: Statistics,
}

struct CachedManagedSessions {
    data_revision: u64,
    base_now: i64,
    sessions: Vec<ManagedSession>,
    fallback_created: Vec<usize>,
}

struct CachedSessionEntries {
    data_revision: u64,
    base_now: i64,
    entries: Vec<(ManagedSession, Vec<StoredEvent>)>,
    fallback_created: Vec<usize>,
}

pub const IDEMPOTENCY_TTL_MS: i64 = 5 * 60 * 1000;
const IDEMPOTENCY_META_KEY: &str = "_idempotency";
const MAX_IDEMPOTENCY_KEY_CHARS: usize = 128;

#[derive(Clone, Debug)]
struct IdempotencyEntry {
    action: String,
    fingerprint: String,
    at: i64,
    seq: i64,
    response: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct IdempotencyMeta {
    key: String,
    action: String,
    fingerprint: String,
    at: i64,
    session_id: String,
    #[serde(default)]
    event_seqs: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response: Option<Value>,
}

struct BuiltSession {
    session: ManagedSession,
    events: Option<Vec<StoredEvent>>,
    created_from_now: bool,
}

struct LibraryIndex {
    by_id: HashMap<String, usize>,
    by_title: HashMap<String, usize>,
    by_alias: HashMap<String, usize>,
    ambiguous_titles: HashSet<String>,
    ambiguous_aliases: HashSet<String>,
}

struct CachedLibraryIndex {
    library_revision: u64,
    index: Arc<LibraryIndex>,
}

fn lock_cache<T>(cache: &Mutex<T>) -> MutexGuard<'_, T> {
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn sort_managed_sessions(sessions: &mut [ManagedSession]) {
    sessions.sort_by(|left, right| {
        right
            .current
            .cmp(&left.current)
            .then_with(|| right.created_at.cmp(&left.created_at))
            .then_with(|| right.session_id.cmp(&left.session_id))
    });
}

fn apply_managed_sessions_now(
    sessions: &mut [ManagedSession],
    fallback_created: &[usize],
    base_now: i64,
    now: i64,
) {
    if now == base_now || fallback_created.is_empty() {
        return;
    }
    for &index in fallback_created {
        if let Some(session) = sessions.get_mut(index) {
            session.created_at = now;
        }
    }
    sort_managed_sessions(sessions);
}

fn apply_session_entries_now(
    entries: &mut [(ManagedSession, Vec<StoredEvent>)],
    fallback_created: &[usize],
    base_now: i64,
    now: i64,
) {
    if now == base_now || fallback_created.is_empty() {
        return;
    }
    for &index in fallback_created {
        if let Some((session, _)) = entries.get_mut(index) {
            session.created_at = now;
        }
    }
    entries.sort_by(|(left, _), (right, _)| {
        right
            .current
            .cmp(&left.current)
            .then_with(|| right.created_at.cmp(&left.created_at))
            .then_with(|| right.session_id.cmp(&left.session_id))
    });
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
    feedback_history: request_feedback::FeedbackHistory,
    random: Box<dyn RandomSource + Send>,
    last_action_at: Option<i64>,
    last_danmaku_at: HashMap<String, i64>,
    idempotency: HashMap<String, IdempotencyEntry>,
    danmaku_stats: Map<String, Value>,
    dedup_dropped: u64,
    danmaku_status: Arc<Value>,
    revision: u64,
    data_revision: u64,
    library_revision: u64,
    state_cache: Mutex<Option<CachedState>>,
    state_value_cache: Mutex<Option<CachedStateValue>>,
    view_state_value_cache: Mutex<Option<CachedViewStateValue>>,
    workflow_cache: Mutex<Option<CachedWorkflow>>,
    walkman_scene_cache: Mutex<Option<CachedWalkmanScene>>,
    statistics_cache: Mutex<Option<CachedStatistics>>,
    managed_sessions_cache: Mutex<Option<CachedManagedSessions>>,
    session_entries_cache: Mutex<Option<CachedSessionEntries>>,
    library_index_cache: Mutex<Option<CachedLibraryIndex>>,
    notifications: broadcast::Sender<ServerEvent>,
    request_notice: tokio::sync::watch::Sender<Value>,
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

impl LibraryResponse {
    fn error(code: &str) -> Self {
        Self {
            ok: false,
            body: json!({"ok": false, "error": code}),
        }
    }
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

fn normalize_idempotency_key(key: Option<&str>) -> Result<Option<String>, String> {
    let Some(key) = key else {
        return Ok(None);
    };
    let key = key.trim();
    if key.is_empty() {
        return Ok(None);
    }
    if key.chars().count() > MAX_IDEMPOTENCY_KEY_CHARS {
        return Err("idempotency key is too long".to_string());
    }
    Ok(Some(key.to_string()))
}

fn take_idempotency_key_from_args(args: &mut Value) -> Option<String> {
    let object = args.as_object_mut()?;
    match object.remove("idempotencyKey")? {
        Value::String(key) => Some(key),
        _ => None,
    }
}

fn resolve_idempotency_key(
    explicit: Option<&str>,
    from_args: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(key) = normalize_idempotency_key(explicit)? {
        return Ok(Some(key));
    }
    normalize_idempotency_key(from_args)
}

fn write_canonical_json(value: &Value, output: &mut String) {
    match value {
        Value::Null => output.push_str("null"),
        Value::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        Value::Number(value) => output.push_str(&value.to_string()),
        Value::String(value) => {
            output.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string()));
        }
        Value::Array(values) => {
            output.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                write_canonical_json(value, output);
            }
            output.push(']');
        }
        Value::Object(values) => {
            let mut entries: Vec<_> = values.iter().collect();
            entries.sort_by(|left, right| left.0.cmp(right.0));
            output.push('{');
            for (index, (key, value)) in entries.into_iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                output.push_str(&serde_json::to_string(key).unwrap_or_else(|_| "\"\"".to_string()));
                output.push(':');
                write_canonical_json(value, output);
            }
            output.push('}');
        }
    }
}

fn action_fingerprint(name: &str, args: &Value) -> String {
    let mut canonical = String::new();
    write_canonical_json(args, &mut canonical);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in name
        .as_bytes()
        .iter()
        .copied()
        .chain(std::iter::once(0))
        .chain(canonical.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn attach_idempotency_meta(event: &mut StoredEvent, meta: &IdempotencyMeta) {
    if !event.p.is_object() {
        event.p = json!({});
    }
    if let Some(object) = event.p.as_object_mut() {
        object.insert(
            IDEMPOTENCY_META_KEY.to_string(),
            serde_json::to_value(meta).unwrap_or(Value::Null),
        );
    }
}

fn strip_idempotency_meta(mut event: StoredEvent) -> StoredEvent {
    if let Some(object) = event.p.as_object_mut() {
        object.remove(IDEMPOTENCY_META_KEY);
    }
    event
}

fn idempotency_entries_from_events(
    session_id: &str,
    events: &[StoredEvent],
) -> HashMap<String, IdempotencyEntry> {
    let by_seq: HashMap<i64, &StoredEvent> =
        events.iter().map(|event| (event.seq, event)).collect();
    let mut entries: HashMap<String, IdempotencyEntry> = HashMap::new();
    for event in events {
        let Some(raw_meta) = event.p.get(IDEMPOTENCY_META_KEY) else {
            continue;
        };
        let Ok(meta) = serde_json::from_value::<IdempotencyMeta>(raw_meta.clone()) else {
            continue;
        };
        if meta.session_id != session_id {
            continue;
        }
        let response = if let Some(response) = meta.response.clone() {
            response
        } else {
            let mut stored = Vec::with_capacity(meta.event_seqs.len());
            let mut complete = true;
            for seq in &meta.event_seqs {
                if let Some(found) = by_seq.get(seq) {
                    stored.push(strip_idempotency_meta((*found).clone()));
                } else {
                    complete = false;
                    break;
                }
            }
            if !complete {
                continue;
            }
            json!({"ok": true, "events": stored})
        };
        let replace = match entries.get(&meta.key) {
            Some(existing) => (meta.at, event.seq) >= (existing.at, existing.seq),
            None => true,
        };
        if replace {
            entries.insert(
                meta.key.clone(),
                IdempotencyEntry {
                    action: meta.action,
                    fingerprint: meta.fingerprint,
                    at: meta.at,
                    seq: event.seq,
                    response,
                },
            );
        }
    }
    entries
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
        "suspended" => "已挂起",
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

fn workflow_find_item_index(
    items: &[WorkflowItem],
    by_item_id: &HashMap<String, Vec<usize>>,
    item_id: &str,
) -> Option<usize> {
    by_item_id.get(item_id).and_then(|indices| {
        indices
            .iter()
            .copied()
            .filter(|index| {
                items
                    .get(*index)
                    .is_some_and(|item| item.item_id == item_id)
            })
            .min()
    })
}

fn workflow_find_request_index(
    by_request_id: &HashMap<String, usize>,
    request_id: &str,
) -> Option<usize> {
    by_request_id.get(request_id).copied()
}

fn workflow_register_item(
    items: &[WorkflowItem],
    by_item_id: &mut HashMap<String, Vec<usize>>,
    by_request_id: &mut HashMap<String, usize>,
    index: usize,
) {
    let Some(item) = items.get(index) else {
        return;
    };
    by_item_id
        .entry(item.item_id.clone())
        .or_default()
        .push(index);
    if let Some(request_id) = item.request_id.as_deref() {
        by_request_id.entry(request_id.to_string()).or_insert(index);
    }
}

fn workflow_rename_item_id(
    items: &mut [WorkflowItem],
    by_item_id: &mut HashMap<String, Vec<usize>>,
    index: usize,
    new_item_id: String,
) {
    let Some(item) = items.get_mut(index) else {
        return;
    };
    if item.item_id == new_item_id {
        return;
    }
    let old_item_id = std::mem::replace(&mut item.item_id, new_item_id.clone());
    if let Some(indices) = by_item_id.get_mut(&old_item_id) {
        indices.retain(|candidate| *candidate != index);
        if indices.is_empty() {
            by_item_id.remove(&old_item_id);
        }
    }
    by_item_id.entry(new_item_id).or_default().push(index);
}

fn workflow_push_item(
    items: &mut Vec<WorkflowItem>,
    by_item_id: &mut HashMap<String, Vec<usize>>,
    by_request_id: &mut HashMap<String, usize>,
    item: WorkflowItem,
) -> usize {
    let index = items.len();
    items.push(item);
    workflow_register_item(items, by_item_id, by_request_id, index);
    index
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
) -> (WorkflowSnapshot, Vec<WorkflowNowPatch>) {
    let undone: HashSet<i64> = events
        .iter()
        .filter(|event| event.kind == "undo")
        .filter_map(|event| event.p.get("targetSeq").and_then(Value::as_i64))
        .collect();
    let mut items = Vec::<WorkflowItem>::new();
    let mut by_item_id: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_request_id: HashMap<String, usize> = HashMap::new();
    let mut now_patches: Vec<WorkflowNowPatch> = Vec::new();
    let mut playing_fallback_index: Option<usize> = None;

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
                workflow_push_item(
                    &mut items,
                    &mut by_item_id,
                    &mut by_request_id,
                    workflow_item_from_payload(item_id, Some(request_id), payload, status, event.t),
                );
            }
            "request_approve" => {
                let request_id = workflow_string(payload, "requestId");
                if request_id.is_empty() {
                    continue;
                }
                if let Some(index) = workflow_find_request_index(&by_request_id, &request_id) {
                    workflow_rename_item_id(
                        &mut items,
                        &mut by_item_id,
                        index,
                        format!("q_{}", event.seq),
                    );
                    workflow_set_status(&mut items[index], "accepted", event.t, None);
                } else {
                    let mut item = workflow_item_from_payload(
                        format!("q_{}", event.seq),
                        Some(request_id),
                        payload,
                        "accepted",
                        event.t,
                    );
                    item.reason = Some("缺少原始点歌事件".to_string());
                    workflow_push_item(&mut items, &mut by_item_id, &mut by_request_id, item);
                }
            }
            "request_reject" => {
                let request_id = workflow_string(payload, "requestId");
                if request_id.is_empty() {
                    continue;
                }
                if let Some(index) = workflow_find_request_index(&by_request_id, &request_id) {
                    workflow_set_status(
                        &mut items[index],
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
                    workflow_push_item(&mut items, &mut by_item_id, &mut by_request_id, item);
                }
            }
            "queue_add" => {
                let item_id = workflow_optional_string(payload, "itemId")
                    .unwrap_or_else(|| format!("q_{}", event.seq));
                workflow_push_item(
                    &mut items,
                    &mut by_item_id,
                    &mut by_request_id,
                    workflow_item_from_payload(item_id, None, payload, "accepted", event.t),
                );
            }
            "queue_rename" => {
                let item_id = workflow_string(payload, "itemId");
                if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
                    let title = workflow_string(payload, "title");
                    if !title.is_empty() {
                        items[index].title = title.clone();
                        items[index].value = title;
                    }
                    items[index].updated_at = event.t;
                }
            }
            "blindbox_draw" => {
                let item_id = workflow_string(payload, "itemId");
                if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
                    let title = workflow_string(payload, "title");
                    if !title.is_empty() {
                        items[index].title = title;
                    }
                    items[index].updated_at = event.t;
                }
            }
            "song_start" | "song_resing" => {
                let starting = kind == "song_start";
                let item_id = workflow_optional_string(payload, "itemId").or_else(|| {
                    items
                        .iter()
                        .find(|item| item.status == if starting { "accepted" } else { "playing" })
                        .map(|item| item.item_id.clone())
                });
                if let Some(item_id) = item_id {
                    if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
                        let eligible =
                            items[index].status == if starting { "accepted" } else { "playing" };
                        if eligible {
                            workflow_set_status(&mut items[index], "playing", event.t, None);
                        }
                    }
                }
            }
            "song_finish" | "song_skip" => {
                let skipping = kind == "song_skip";
                let current_index = match workflow_optional_string(payload, "itemId") {
                    Some(id) => {
                        workflow_find_item_index(&items, &by_item_id, &id).filter(|index| {
                            let status = items[*index].status.as_str();
                            if skipping {
                                matches!(status, "playing" | "accepted")
                            } else {
                                status == "playing"
                            }
                        })
                    }
                    None => items
                        .iter()
                        .enumerate()
                        .find(|(_, item)| {
                            item.status == "playing" || (skipping && item.status == "accepted")
                        })
                        .map(|(index, _)| index),
                };
                if let Some(index) = current_index {
                    let status = if skipping { "skipped" } else { "completed" };
                    workflow_set_status(&mut items[index], status, event.t, None);
                    if let Some(next_id) = payload.get("nextItemId").and_then(Value::as_str) {
                        if let Some(next_index) =
                            workflow_find_item_index(&items, &by_item_id, next_id)
                        {
                            if next_index != index && items[next_index].status == "accepted" {
                                workflow_set_status(
                                    &mut items[next_index],
                                    "playing",
                                    event.t,
                                    None,
                                );
                            }
                        }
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
                if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
                    workflow_set_status(
                        &mut items[index],
                        "failed",
                        event.t,
                        Some("已从队列移除".to_string()),
                    );
                }
            }
            "queue_suspend" => {
                let item_id = workflow_string(payload, "itemId");
                if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
                    items[index].status = "suspended".to_string();
                    items[index].status_label = workflow_status_label("suspended").to_string();
                    items[index].updated_at = event.t;
                }
            }
            "queue_resume" => {
                let item_id = workflow_string(payload, "itemId");
                if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
                    items[index].status = "accepted".to_string();
                    items[index].status_label = workflow_status_label("accepted").to_string();
                    items[index].updated_at = event.t;
                }
            }
            "request_failed" | "request_error" | "song_failed" | "song_error"
            | "playback_failed" | "queue_failed" | "workflow_failed" => {
                let request_id = workflow_optional_string(payload, "requestId");
                let item_id = workflow_optional_string(payload, "itemId").or_else(|| {
                    request_id.as_deref().and_then(|request_id| {
                        workflow_find_request_index(&by_request_id, request_id)
                            .and_then(|index| items.get(index))
                            .map(|item| item.item_id.clone())
                    })
                });
                let item_id = item_id.unwrap_or_else(|| format!("event_{}", event.seq));
                if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
                    workflow_set_status(
                        &mut items[index],
                        "failed",
                        event.t,
                        Some(workflow_failure_reason(payload, "处理失败")),
                    );
                } else {
                    let mut item =
                        workflow_item_from_payload(item_id, request_id, payload, "failed", event.t);
                    item.reason = Some(workflow_failure_reason(payload, "处理失败"));
                    workflow_push_item(&mut items, &mut by_item_id, &mut by_request_id, item);
                }
            }
            _ => {}
        }
    }

    for request in &state.pending {
        if !by_request_id.contains_key(&request.request_id) {
            let payload = serde_json::to_value(request).unwrap_or_else(|_| json!({}));
            workflow_push_item(
                &mut items,
                &mut by_item_id,
                &mut by_request_id,
                workflow_item_from_payload(
                    format!("request_{}", request.request_id),
                    Some(request.request_id.clone()),
                    &payload,
                    "pending",
                    request.at,
                ),
            );
        }
    }

    for (queue_index, queued) in state.queue.iter().enumerate() {
        let item_id = queued.item_id.clone();
        let payload = serde_json::to_value(queued).unwrap_or_else(|_| json!({}));
        if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
            if queue_index == 0 && matches!(state.status, zhouzhou_domain::Status::Singing) {
                let fallback = state.song.started_at.is_none() && items[index].started_at.is_none();
                let started = state
                    .song
                    .started_at
                    .or(items[index].started_at)
                    .unwrap_or(now);
                workflow_set_status(&mut items[index], "playing", started, None);
                if fallback {
                    now_patches.push(WorkflowNowPatch::PlayingStarted { item_index: index });
                    playing_fallback_index = Some(index);
                }
            } else if !matches!(
                items[index].status.as_str(),
                "completed" | "failed" | "skipped"
            ) {
                let updated_at = items[index].updated_at;
                workflow_set_status(&mut items[index], "accepted", updated_at, None);
            }
            if items[index].title.is_empty() {
                items[index].title = workflow_title(&payload);
            }
        } else {
            let status =
                if queue_index == 0 && matches!(state.status, zhouzhou_domain::Status::Singing) {
                    "playing"
                } else {
                    "accepted"
                };
            workflow_push_item(
                &mut items,
                &mut by_item_id,
                &mut by_request_id,
                workflow_item_from_payload(item_id, None, &payload, status, queued.at),
            );
        }
    }

    for held in &state.suspended {
        let item_id = held.item_id.clone();
        let payload = serde_json::to_value(held).unwrap_or_else(|_| json!({}));
        if let Some(index) = workflow_find_item_index(&items, &by_item_id, &item_id) {
            if items[index].status != "suspended" {
                items[index].status = "suspended".to_string();
                items[index].status_label = workflow_status_label("suspended").to_string();
            }
            if items[index].title.is_empty() {
                items[index].title = workflow_title(&payload);
            }
        } else {
            let mut item =
                workflow_item_from_payload(item_id, None, &payload, "suspended", held.at);
            item.title = workflow_title(&payload);
            workflow_push_item(&mut items, &mut by_item_id, &mut by_request_id, item);
        }
    }

    for sung in &state.sung {
        if let Some(index) = workflow_find_item_index(&items, &by_item_id, &sung.item_id) {
            if items[index].status == "completed" {
                continue;
            }
            let fallback = sung.started_at.is_none();
            let finished_at = sung
                .started_at
                .unwrap_or(now)
                .saturating_add(sung.ms.max(0));
            workflow_set_status(&mut items[index], "completed", finished_at, None);
            if fallback {
                now_patches.push(WorkflowNowPatch::SungExisting {
                    item_index: index,
                    ms: sung.ms.max(0),
                });
            } else if playing_fallback_index == Some(index) {
                now_patches.push(WorkflowNowPatch::FixedUpdatedAt {
                    item_index: index,
                    updated_at: finished_at,
                });
            }
        } else {
            let fallback = sung.started_at.is_none();
            let requested_at = sung.started_at.unwrap_or(now);
            let finished_at = requested_at.saturating_add(sung.ms.max(0));
            let item = WorkflowItem {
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
                requested_at,
                accepted_at: sung.started_at,
                started_at: sung.started_at,
                finished_at: Some(finished_at),
                updated_at: requested_at,
            };
            let index = workflow_push_item(&mut items, &mut by_item_id, &mut by_request_id, item);
            if fallback {
                now_patches.push(WorkflowNowPatch::SungNew {
                    item_index: index,
                    ms: sung.ms.max(0),
                });
            }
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
    (snapshot, now_patches)
}

fn apply_workflow_now_patches(
    snapshot: &mut WorkflowSnapshot,
    now_patches: &[WorkflowNowPatch],
    now: i64,
) {
    for patch in now_patches {
        match *patch {
            WorkflowNowPatch::PlayingStarted { item_index } => {
                if let Some(item) = snapshot.items.get_mut(item_index) {
                    item.started_at = Some(now);
                    item.updated_at = now;
                }
            }
            WorkflowNowPatch::FixedUpdatedAt {
                item_index,
                updated_at,
            } => {
                if let Some(item) = snapshot.items.get_mut(item_index) {
                    item.updated_at = updated_at;
                }
            }
            WorkflowNowPatch::SungExisting { item_index, ms } => {
                if let Some(item) = snapshot.items.get_mut(item_index) {
                    let finished_at = now.saturating_add(ms);
                    item.finished_at = Some(finished_at);
                    item.updated_at = finished_at;
                }
            }
            WorkflowNowPatch::SungNew { item_index, ms } => {
                if let Some(item) = snapshot.items.get_mut(item_index) {
                    item.requested_at = now;
                    item.accepted_at = None;
                    item.started_at = None;
                    item.finished_at = Some(now.saturating_add(ms));
                    item.updated_at = now;
                }
            }
        }
    }
}

fn apply_workflow_value_patches(
    value: &mut Value,
    now_patches: &[WorkflowNowPatch],
    base_now: i64,
    now: i64,
) {
    if base_now == now {
        return;
    }
    let Some(root) = value.as_object_mut() else {
        return;
    };
    root.insert("generatedAt".to_string(), json!(now));
    if now_patches.is_empty() {
        return;
    }
    let Some(items) = root.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for patch in now_patches {
        match *patch {
            WorkflowNowPatch::PlayingStarted { item_index } => {
                if let Some(item) = items.get_mut(item_index).and_then(Value::as_object_mut) {
                    item.insert("startedAt".to_string(), json!(now));
                    item.insert("updatedAt".to_string(), json!(now));
                }
            }
            WorkflowNowPatch::FixedUpdatedAt {
                item_index,
                updated_at,
            } => {
                if let Some(item) = items.get_mut(item_index).and_then(Value::as_object_mut) {
                    item.insert("updatedAt".to_string(), json!(updated_at));
                }
            }
            WorkflowNowPatch::SungExisting { item_index, ms } => {
                if let Some(item) = items.get_mut(item_index).and_then(Value::as_object_mut) {
                    let finished_at = now.saturating_add(ms);
                    item.insert("finishedAt".to_string(), json!(finished_at));
                    item.insert("updatedAt".to_string(), json!(finished_at));
                }
            }
            WorkflowNowPatch::SungNew { item_index, ms } => {
                if let Some(item) = items.get_mut(item_index).and_then(Value::as_object_mut) {
                    item.insert("requestedAt".to_string(), json!(now));
                    item.insert("acceptedAt".to_string(), Value::Null);
                    item.insert("startedAt".to_string(), Value::Null);
                    item.insert("finishedAt".to_string(), json!(now.saturating_add(ms)));
                    item.insert("updatedAt".to_string(), json!(now));
                }
            }
        }
    }
}

pub fn fold_total_ms(events: &[StoredEvent]) -> i64 {
    let undone: std::collections::HashSet<i64> = events
        .iter()
        .filter(|event| event.kind == "undo")
        .filter_map(|event| event.p.get("targetSeq").and_then(Value::as_i64))
        .collect();
    let mut accumulated = 0i64;
    let mut started_at: Option<i64> = None;
    let mut current_item: Option<String> = None;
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
                current_item = event
                    .p
                    .get("itemId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                paused_acc = 0;
                pause_start = None;
            }
            "song_finish" | "song_skip" | "queue_clear" => {
                if event.kind != "queue_clear" {
                    if let (Some(event_item), Some(current)) = (
                        event.p.get("itemId").and_then(Value::as_str),
                        current_item.as_deref(),
                    ) {
                        if event_item != current {
                            continue;
                        }
                    }
                }
                if event.kind == "song_finish" {
                    if let Some(started) = started_at {
                        accumulated += (pause_start.unwrap_or(t) - started - paused_acc).max(0);
                    }
                }
                let next_item = event
                    .p
                    .get("nextItemId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                started_at = next_item.as_ref().map(|_| t);
                current_item = next_item;
                paused_acc = 0;
                pause_start = None;
            }
            "song_resing" => {
                let Some(started) = started_at else {
                    continue;
                };
                if let (Some(event_item), Some(current)) = (
                    event.p.get("itemId").and_then(Value::as_str),
                    current_item.as_deref(),
                ) {
                    if event_item != current {
                        continue;
                    }
                }
                accumulated += (pause_start.unwrap_or(t) - started - paused_acc).max(0);
                started_at = Some(t);
                if let Some(item_id) = event.p.get("itemId").and_then(Value::as_str) {
                    current_item = Some(item_id.to_string());
                }
                paused_acc = 0;
                pause_start = None;
            }
            "queue_remove" | "queue_suspend" => {
                let item_id = event.p.get("itemId").and_then(Value::as_str);
                if item_id.is_some() && item_id == current_item.as_deref() {
                    if let Some(started) = started_at {
                        accumulated += (pause_start.unwrap_or(t) - started - paused_acc).max(0);
                    }
                    started_at = None;
                    current_item = None;
                    paused_acc = 0;
                    pause_start = None;
                }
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

fn build_library_index(library: &SongLibrary) -> LibraryIndex {
    let mut by_id = HashMap::new();
    let mut by_title = HashMap::new();
    let mut by_alias = HashMap::new();
    let mut ambiguous_titles = HashSet::new();
    let mut ambiguous_aliases = HashSet::new();
    for (index, song) in library.songs.iter().enumerate() {
        if !song.id.trim().is_empty() {
            by_id.entry(song.id.clone()).or_insert(index);
        }
        let title_key = normalize_title(&song.title);
        if !title_key.is_empty() {
            match by_title.entry(title_key) {
                Entry::Occupied(entry) => {
                    ambiguous_titles.insert(entry.key().clone());
                }
                Entry::Vacant(entry) => {
                    entry.insert(index);
                }
            }
        }
        if !song.title.trim().is_empty() {
            for alias in song.aliases() {
                let alias_key = normalize_title(alias);
                if !alias_key.is_empty() {
                    match by_alias.entry(alias_key) {
                        Entry::Occupied(entry) => {
                            ambiguous_aliases.insert(entry.key().clone());
                        }
                        Entry::Vacant(entry) => {
                            entry.insert(index);
                        }
                    }
                }
            }
        }
    }
    LibraryIndex {
        by_id,
        by_title,
        by_alias,
        ambiguous_titles,
        ambiguous_aliases,
    }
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
        let idempotency = idempotency_entries_from_events(&session_id, &events);
        Self {
            settings,
            defaults,
            library,
            events,
            session_id,
            last,
            router: DanmakuRouter::new(),
            feedback_history: Default::default(),
            random,
            last_action_at: None,
            last_danmaku_at: HashMap::new(),
            idempotency,
            danmaku_stats,
            dedup_dropped: 0,
            danmaku_status: Arc::new(json!({
                "state": "idle",
                "label": "未配置房间",
                "detail": "请在直播设置填写抖音房间号",
                "roomId": "",
                "resolvedRoomId": "",
                "received": 0,
                "lastAt": 0,
                "lastMessage": ""
            })),
            revision: 0,
            data_revision: 0,
            library_revision: 0,
            state_cache: Mutex::new(None),
            state_value_cache: Mutex::new(None),
            view_state_value_cache: Mutex::new(None),
            workflow_cache: Mutex::new(None),
            walkman_scene_cache: Mutex::new(None),
            statistics_cache: Mutex::new(None),
            managed_sessions_cache: Mutex::new(None),
            session_entries_cache: Mutex::new(None),
            library_index_cache: Mutex::new(None),
            notifications,
            request_notice: tokio::sync::watch::channel(Value::Null).0,
            changed: tokio::sync::watch::channel(()).0,
            persistence,
        }
    }

    fn clear_caches(&mut self, clear_library_index: bool) {
        *lock_cache(&self.state_cache) = None;
        *lock_cache(&self.state_value_cache) = None;
        *lock_cache(&self.view_state_value_cache) = None;
        *lock_cache(&self.workflow_cache) = None;
        *lock_cache(&self.walkman_scene_cache) = None;
        *lock_cache(&self.statistics_cache) = None;
        *lock_cache(&self.managed_sessions_cache) = None;
        *lock_cache(&self.session_entries_cache) = None;
        if clear_library_index {
            *lock_cache(&self.library_index_cache) = None;
        }
    }

    fn mark_dirty(&mut self, library_changed: bool) {
        self.revision = self.revision.saturating_add(1);
        self.data_revision = self.data_revision.saturating_add(1);
        if library_changed {
            self.library_revision = self.library_revision.saturating_add(1);
        }
        self.clear_caches(library_changed);
    }

    fn mark_danmaku_dirty(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn library_revision(&self) -> u64 {
        self.library_revision
    }

    pub fn set_persistence(&mut self, persistence: Box<dyn RuntimePersistence>) {
        self.persistence = Some(persistence);
        self.mark_dirty(false);
    }

    /// Native consumers only need to know that a fresher snapshot exists.
    /// The watch channel coalesces bursts without cloning a full SSE payload.
    pub fn changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.notifications.subscribe()
    }

    pub fn emit_lyrics_update(&self, data: Value) {
        let mut data = data;
        if let Some(object) = data.as_object_mut() {
            object
                .entry("sessionId".to_string())
                .or_insert_with(|| Value::String(self.session_id.clone()));
        }
        self.emit("lyrics", data);
    }

    fn emit(&self, event: &str, data: Value) {
        let _ = self.notifications.send(ServerEvent {
            event: event.to_string(),
            data,
            encoded: None,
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
        self.idempotency = idempotency_entries_from_events(&self.session_id, &self.events);
        self.mark_dirty(true);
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
        self.danmaku_status = Arc::new(status);
        self.mark_danmaku_dirty();
        self.push(now);
    }

    pub fn update_danmaku_status_silent(&mut self, update: impl FnOnce(&mut Map<String, Value>)) {
        let status = Arc::make_mut(&mut self.danmaku_status);
        if let Some(object) = status.as_object_mut() {
            update(object);
        }
        self.mark_danmaku_dirty();
    }

    pub fn update_danmaku_status(
        &mut self,
        now: i64,
        update: impl FnOnce(&mut Map<String, Value>),
    ) {
        self.update_danmaku_status_silent(update);
        self.push(now);
    }

    pub fn flush_danmaku_status(&mut self, now: i64) {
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

    fn state_arc(&self) -> Arc<State> {
        if let Some(cached) = lock_cache(&self.state_cache).as_ref() {
            if cached.data_revision == self.data_revision {
                return Arc::clone(&cached.state);
            }
        }
        // Live configuration also changes outside the event log (POST /settings,
        // restored backups and the native editor). Older settings_update events
        // must not shadow these newer saved values on every replay.
        let mut state = fold(&self.events, json!({}), Some(&self.library));
        state.settings = self.settings.clone();
        let state = Arc::new(state);
        let mut cache = lock_cache(&self.state_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision {
                return Arc::clone(&cached.state);
            }
        }
        *cache = Some(CachedState {
            data_revision: self.data_revision,
            state: Arc::clone(&state),
        });
        state
    }

    fn state_value_arc(&self) -> Arc<Value> {
        if let Some(cached) = lock_cache(&self.state_value_cache).as_ref() {
            if cached.data_revision == self.data_revision {
                return Arc::clone(&cached.value);
            }
        }
        let state = self.state_arc();
        let value = Arc::new(serde_json::to_value(&*state).unwrap_or_else(|_| json!({})));
        let mut cache = lock_cache(&self.state_value_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision {
                return Arc::clone(&cached.value);
            }
        }
        *cache = Some(CachedStateValue {
            data_revision: self.data_revision,
            value: Arc::clone(&value),
        });
        value
    }

    fn view_state_value_arc(&self) -> Arc<Value> {
        if let Some(cached) = lock_cache(&self.view_state_value_cache).as_ref() {
            if cached.data_revision == self.data_revision
                && cached.library_revision == self.library_revision
            {
                return Arc::clone(&cached.value);
            }
        }
        let base = self.state_value_arc();
        let mut value = (*base).clone();
        self.inject_credits(&mut value);
        let value = Arc::new(value);
        let mut cache = lock_cache(&self.view_state_value_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision
                && cached.library_revision == self.library_revision
            {
                return Arc::clone(&cached.value);
            }
        }
        *cache = Some(CachedViewStateValue {
            data_revision: self.data_revision,
            library_revision: self.library_revision,
            value: Arc::clone(&value),
        });
        value
    }

    pub fn state(&self) -> State {
        (*self.state_arc()).clone()
    }

    pub fn undo_target(&self) -> Option<&StoredEvent> {
        zhouzhou_domain::reducer::undo_target(&self.state_arc(), &self.events)
    }

    fn workflow_at(&self, now: i64) {
        if let Some(cached) = lock_cache(&self.workflow_cache).as_ref() {
            if cached.data_revision == self.data_revision && cached.base_now == now {
                return;
            }
        }
        let state = self.state_arc();
        let mut cache = lock_cache(&self.workflow_cache);
        if let Some(cached) = cache.as_mut() {
            if cached.data_revision == self.data_revision {
                cached.snapshot.generated_at = now;
                apply_workflow_now_patches(&mut cached.snapshot, &cached.now_patches, now);
                let value = Arc::make_mut(&mut cached.value);
                apply_workflow_value_patches(value, &cached.now_patches, cached.base_now, now);
                cached.base_now = now;
                return;
            }
        }
        let (snapshot, now_patches) = workflow_snapshot_from_events(&self.events, &state, now);
        let value = Arc::new(serde_json::to_value(&snapshot).unwrap_or_else(|_| json!({})));
        *cache = Some(CachedWorkflow {
            data_revision: self.data_revision,
            snapshot,
            now_patches,
            base_now: now,
            value,
        });
    }

    pub fn workflow_status(&self, now: i64) -> WorkflowSnapshot {
        self.workflow_at(now);
        let cache = lock_cache(&self.workflow_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision {
                if cached.base_now == now {
                    return cached.snapshot.clone();
                }
                let mut snapshot = cached.snapshot.clone();
                snapshot.generated_at = now;
                apply_workflow_now_patches(&mut snapshot, &cached.now_patches, now);
                return snapshot;
            }
        }
        drop(cache);
        let state = self.state_arc();
        workflow_snapshot_from_events(&self.events, &state, now).0
    }

    fn workflow_value_arc(&self, now: i64) -> Arc<Value> {
        self.workflow_at(now);
        let cache = lock_cache(&self.workflow_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision && cached.base_now == now {
                return Arc::clone(&cached.value);
            }
        }
        drop(cache);
        let snapshot = self.workflow_status(now);
        Arc::new(serde_json::to_value(&snapshot).unwrap_or_else(|_| json!({})))
    }

    fn walkman_scene_arc(&self, layout: &Value, state_value: &Value) -> Arc<Value> {
        if let Some(cached) = lock_cache(&self.walkman_scene_cache).as_ref() {
            if cached.data_revision == self.data_revision {
                return Arc::clone(&cached.scene);
            }
        }
        let scene = Arc::new(build_walkman_scene(layout, state_value).to_value());
        let mut cache = lock_cache(&self.walkman_scene_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision {
                return Arc::clone(&cached.scene);
            }
        }
        *cache = Some(CachedWalkmanScene {
            data_revision: self.data_revision,
            scene: Arc::clone(&scene),
        });
        scene
    }

    fn last_value(&self) -> Value {
        self.last
            .as_ref()
            .map(|last| {
                let mut value = serde_json::to_value(&last.summary).unwrap_or_else(|_| json!({}));
                if let Some(object) = value.as_object_mut() {
                    object.insert(
                        "sessionId".to_string(),
                        Value::String(last.session_id.clone()),
                    );
                }
                value
            })
            .unwrap_or(Value::Null)
    }

    fn playback_value(state: &State, state_value: &Value, now: i64) -> Value {
        crate::playback::playback_value(state, state_value, now)
    }

    pub fn view_parts(&self, now: i64) -> ViewParts {
        let state = self.state_arc();
        let timers = serde_json::to_value(derive_timers(&state, now)).unwrap_or(Value::Null);
        let state_value = self.view_state_value_arc();
        let playback = Self::playback_value(&state, &state_value, now);
        let empty_layout = json!({});
        let layout = state.settings.get("layout").unwrap_or(&empty_layout);
        let walkman = self.walkman_scene_arc(layout, &state_value);
        let workflow = self.workflow_value_arc(now);
        ViewParts {
            session_id: self.session_id.clone(),
            state: state_value,
            timers,
            playback,
            last: self.last_value(),
            danmaku: Arc::clone(&self.danmaku_status),
            workflow,
            walkman,
            revision: self.revision,
            library_revision: self.library_revision,
            state_revision: self.data_revision,
            server_time: now,
        }
    }

    pub fn view(&self, now: i64) -> Value {
        let parts = self.view_parts(now);
        let mut render = Map::with_capacity(1);
        render.insert("walkman".to_string(), (*parts.walkman).clone());
        let mut view = Map::with_capacity(10);
        view.insert("state".to_string(), (*parts.state).clone());
        view.insert("timers".to_string(), parts.timers);
        view.insert("playback".to_string(), parts.playback);
        view.insert("last".to_string(), parts.last);
        view.insert("danmaku".to_string(), (*parts.danmaku).clone());
        view.insert("workflow".to_string(), (*parts.workflow).clone());
        view.insert("render".to_string(), Value::Object(render));
        view.insert("revision".to_string(), json!(parts.revision));
        view.insert("libraryRevision".to_string(), json!(parts.library_revision));
        view.insert("serverTime".to_string(), json!(parts.server_time));
        view.insert("sessionId".to_string(), Value::String(parts.session_id));
        view.insert("stateRevision".to_string(), json!(parts.state_revision));
        Value::Object(view)
    }

    fn view_json(&self, now: i64) -> String {
        let parts = self.view_parts(now);
        let view = ViewRef {
            danmaku: &parts.danmaku,
            last: &parts.last,
            library_revision: parts.library_revision,
            playback: &parts.playback,
            render: ViewRenderRef {
                walkman: &parts.walkman,
            },
            revision: parts.revision,
            server_time: parts.server_time,
            session_id: &parts.session_id,
            state: &parts.state,
            state_revision: parts.state_revision,
            timers: &parts.timers,
            workflow: &parts.workflow,
        };
        serde_json::to_string(&view).unwrap_or_else(|_| "null".to_string())
    }

    pub fn render_view(&self, now: i64) -> Value {
        let state = self.state_arc();
        let timers = serde_json::to_value(derive_timers(&state, now)).unwrap_or(Value::Null);
        let mut state_value = (*self.state_value_arc()).clone();
        self.inject_current_credit(&mut state_value);
        let playback = Self::playback_value(&state, &state_value, now);
        let mut view = Map::with_capacity(3);
        view.insert("state".to_string(), state_value);
        view.insert("timers".to_string(), timers);
        view.insert("playback".to_string(), playback);
        Value::Object(view)
    }

    fn inject_credits(&self, state_value: &mut Value) {
        let is_song = |value: &Value| value.get("kind").and_then(Value::as_str) == Some("song");
        let has_song = state_value.get("current").is_some_and(is_song)
            || state_value
                .get("queue")
                .and_then(Value::as_array)
                .is_some_and(|queue| queue.iter().any(is_song))
            || state_value
                .get("suspended")
                .and_then(Value::as_array)
                .is_some_and(|suspended| suspended.iter().any(is_song));
        if !has_song {
            return;
        }
        let index = self.library_index();
        if let Some(current) = state_value.get_mut("current") {
            self.inject_credit_with_index(current, &index);
        }
        if let Some(queue) = state_value.get_mut("queue").and_then(Value::as_array_mut) {
            for item in queue {
                self.inject_credit_with_index(item, &index);
            }
        }
        if let Some(suspended) = state_value
            .get_mut("suspended")
            .and_then(Value::as_array_mut)
        {
            for item in suspended {
                self.inject_credit_with_index(item, &index);
            }
        }
    }

    fn inject_current_credit(&self, state_value: &mut Value) {
        if let Some(current) = state_value.get_mut("current") {
            self.inject_credit(current);
        }
    }

    fn library_index(&self) -> Arc<LibraryIndex> {
        if let Some(cached) = lock_cache(&self.library_index_cache).as_ref() {
            if cached.library_revision == self.library_revision {
                return Arc::clone(&cached.index);
            }
        }
        let index = Arc::new(build_library_index(&self.library));
        let mut cache = lock_cache(&self.library_index_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.library_revision == self.library_revision {
                return Arc::clone(&cached.index);
            }
        }
        *cache = Some(CachedLibraryIndex {
            library_revision: self.library_revision,
            index: Arc::clone(&index),
        });
        index
    }

    #[cfg(test)]
    fn library_song_with_index<'a>(
        &'a self,
        index: &LibraryIndex,
        title: &str,
    ) -> Option<&'a Song> {
        let normalized = normalize_title(title);
        if normalized.is_empty() {
            return None;
        }
        let song_index = index
            .by_title
            .get(&normalized)
            .or_else(|| index.by_alias.get(&normalized))
            .copied()?;
        self.library.songs.get(song_index)
    }

    #[cfg(test)]
    fn library_song(&self, title: &str) -> Option<&Song> {
        let index = self.library_index();
        self.library_song_with_index(&index, title)
    }

    fn inject_credit(&self, target: &mut Value) {
        if target.get("kind").and_then(Value::as_str) != Some("song") {
            return;
        }
        let has_song_id = target
            .get("songId")
            .and_then(Value::as_str)
            .is_some_and(|song_id| !song_id.trim().is_empty());
        let has_title = target
            .get("title")
            .and_then(Value::as_str)
            .is_some_and(|title| !title.trim().is_empty());
        if !has_song_id && !has_title {
            return;
        }
        let index = self.library_index();
        self.inject_credit_with_index(target, &index);
    }

    fn inject_credit_with_index(&self, target: &mut Value, library_index: &LibraryIndex) {
        if target.get("kind").and_then(Value::as_str) != Some("song") {
            return;
        }
        let song_id = target
            .get("songId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|song_id| !song_id.is_empty())
            .map(str::to_string);
        let title = target
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if song_id.is_none() && title.is_empty() {
            return;
        }
        let song = if let Some(song_id) = song_id.as_deref() {
            library_index
                .by_id
                .get(song_id)
                .and_then(|index| self.library.songs.get(*index))
        } else {
            let normalized = normalize_title(&title);
            if normalized.is_empty() {
                return;
            }
            let (index, ambiguous) = if let Some(index) = library_index.by_title.get(&normalized) {
                (
                    Some(*index),
                    library_index.ambiguous_titles.contains(&normalized),
                )
            } else if let Some(index) = library_index.by_alias.get(&normalized) {
                (
                    Some(*index),
                    library_index.ambiguous_aliases.contains(&normalized),
                )
            } else {
                (None, false)
            };
            if ambiguous {
                return;
            }
            index.and_then(|index| self.library.songs.get(index))
        };
        let Some(song) = song else {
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
        let cue = song
            .extra
            .get("cue")
            .filter(|cue| js::truthy(Some(cue)))
            .map(|cue| js::slice_utf16(&js::string(Some(cue)), 200));
        let duration_ms = song.duration_ms();
        let duration_source = song.duration_source().to_string();
        let ncm_id = song.ncm_id().map(str::to_string);
        if let Some(object) = target.as_object_mut() {
            if !(artist.is_empty() && lyricist.is_empty() && composer.is_empty()) {
                object.insert(
                    "credit".to_string(),
                    json!({"artist": artist, "lyricist": lyricist, "composer": composer}),
                );
            } else {
                object.remove("credit");
            }
            if let Some(cue) = cue {
                object.insert("cue".to_string(), Value::String(cue));
            } else {
                object.remove("cue");
            }
            if let Some(duration_ms) = duration_ms {
                object.insert("durationMs".to_string(), json!(duration_ms));
            } else {
                object.remove("durationMs");
            }
            object.insert("durationSource".to_string(), Value::String(duration_source));
            if let Some(ncm_id) = ncm_id {
                object.insert("ncmId".to_string(), Value::String(ncm_id));
            } else {
                object.remove("ncmId");
            }
        }
    }

    fn push(&self, now: i64) {
        self.changed.send_replace(());
        if self.notifications.receiver_count() != 0 {
            let encoded: Arc<str> = Arc::from(self.view_json(now));
            let _ = self.notifications.send(ServerEvent {
                event: "state".to_string(),
                data: Value::Null,
                encoded: Some(encoded),
            });
        }
    }

    pub fn recap(&self, now: i64) -> String {
        let state = self.state_arc();
        let timers = derive_timers(&state, now);
        recap_markdown(&state, &timers, &self.session_id)
    }

    pub fn statistics(&self, now: i64) -> Result<Statistics, String> {
        let window = statistics_window(now)?;
        if let Some(cached) = lock_cache(&self.statistics_cache).as_ref() {
            if cached.data_revision == self.data_revision
                && cached.week_start_ms == window.start_ms
                && cached.week_end_ms == window.end_ms
                && cached.week_label == window.label
            {
                let mut statistics = cached.statistics.clone();
                statistics.generated_at = now;
                return Ok(statistics);
            }
        }
        let history = match self.persistence.as_ref() {
            Some(persistence) => persistence.history_sessions()?,
            None => Vec::new(),
        };
        let library_titles: Vec<String> = self
            .library
            .songs
            .iter()
            .map(|song| song.title.clone())
            .collect();
        let statistics = compute_statistics(
            &history,
            &self.session_id,
            &self.events,
            &library_titles,
            &window,
            now,
        );
        let mut cache = lock_cache(&self.statistics_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision
                && cached.week_start_ms == window.start_ms
                && cached.week_end_ms == window.end_ms
                && cached.week_label == window.label
            {
                let mut hit = cached.statistics.clone();
                hit.generated_at = now;
                return Ok(hit);
            }
        }
        *cache = Some(CachedStatistics {
            data_revision: self.data_revision,
            week_start_ms: window.start_ms,
            week_end_ms: window.end_ms,
            week_label: window.label.clone(),
            statistics: statistics.clone(),
        });
        Ok(statistics)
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

    fn build_sessions(&self, now: i64, include_events: bool) -> Result<Vec<BuiltSession>, String> {
        let records = match self.persistence.as_ref() {
            Some(persistence) => persistence.session_records()?,
            None => Vec::new(),
        };
        let mut entries = Vec::with_capacity(records.len() + 1);
        let mut current_seen = false;
        for record in records {
            let StoredSession {
                session_id,
                created_at,
                started_at,
                ended_at,
                status,
                archived_at,
                restored_from,
                events,
            } = record;
            let is_current = session_id == self.session_id;
            if is_current {
                current_seen = true;
            }
            let (summary, event_count, first_at, events_restored_from) = if is_current {
                (
                    summarize(&self.events),
                    self.events.len(),
                    self.events.first().map(|event| event.t),
                    restored_from_events(&self.events),
                )
            } else {
                (
                    summarize(&events),
                    events.len(),
                    events.first().map(|event| event.t),
                    restored_from_events(&events),
                )
            };
            let (created_at, created_from_now) = if created_at > 0 {
                (created_at, false)
            } else if let Some(first_at) = first_at {
                (first_at, false)
            } else {
                (now, true)
            };
            let restored_from = restored_from
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .or(events_restored_from);
            let status = if is_current {
                "active".to_string()
            } else if status == "ended" {
                "ended".to_string()
            } else {
                "archived".to_string()
            };
            let session = ManagedSession {
                session_id,
                created_at,
                started_at: summary.started_at.or(started_at),
                ended_at: summary.ended_at.or(ended_at),
                status,
                archived_at: if is_current { None } else { archived_at },
                restored_from,
                current: is_current,
                can_restore: !is_current,
                can_delete: !is_current,
                event_count,
                summary,
            };
            let stored_events = if include_events {
                Some(if is_current {
                    self.events.clone()
                } else {
                    events
                })
            } else {
                None
            };
            entries.push(BuiltSession {
                session,
                events: stored_events,
                created_from_now,
            });
        }
        if !current_seen {
            let summary = summarize(&self.events);
            let (created_at, created_from_now) = match self.events.first().map(|event| event.t) {
                Some(first_at) => (first_at, false),
                None => (now, true),
            };
            let session = ManagedSession {
                session_id: self.session_id.clone(),
                created_at,
                started_at: summary.started_at,
                ended_at: summary.ended_at,
                status: "active".to_string(),
                archived_at: None,
                restored_from: restored_from_events(&self.events),
                current: true,
                can_restore: false,
                can_delete: false,
                event_count: self.events.len(),
                summary,
            };
            let stored_events = if include_events {
                Some(self.events.clone())
            } else {
                None
            };
            entries.push(BuiltSession {
                session,
                events: stored_events,
                created_from_now,
            });
        }
        entries.sort_by(|left, right| {
            right
                .session
                .current
                .cmp(&left.session.current)
                .then_with(|| right.session.created_at.cmp(&left.session.created_at))
                .then_with(|| right.session.session_id.cmp(&left.session.session_id))
        });
        Ok(entries)
    }

    fn session_entries(&self, now: i64) -> Result<Vec<(ManagedSession, Vec<StoredEvent>)>, String> {
        if let Some(cached) = lock_cache(&self.session_entries_cache).as_ref() {
            if cached.data_revision == self.data_revision {
                let mut entries = cached.entries.clone();
                apply_session_entries_now(
                    &mut entries,
                    &cached.fallback_created,
                    cached.base_now,
                    now,
                );
                return Ok(entries);
            }
        }
        let built = self.build_sessions(now, true)?;
        let mut entries = Vec::with_capacity(built.len());
        let mut fallback_created = Vec::new();
        for (index, item) in built.into_iter().enumerate() {
            if item.created_from_now {
                fallback_created.push(index);
            }
            entries.push((item.session, item.events.unwrap_or_default()));
        }
        let mut cache = lock_cache(&self.session_entries_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision {
                let mut hit = cached.entries.clone();
                apply_session_entries_now(&mut hit, &cached.fallback_created, cached.base_now, now);
                return Ok(hit);
            }
        }
        *cache = Some(CachedSessionEntries {
            data_revision: self.data_revision,
            base_now: now,
            entries: entries.clone(),
            fallback_created,
        });
        Ok(entries)
    }

    pub fn managed_sessions(&self, now: i64) -> Result<Vec<ManagedSession>, String> {
        if let Some(cached) = lock_cache(&self.managed_sessions_cache).as_ref() {
            if cached.data_revision == self.data_revision {
                let mut sessions = cached.sessions.clone();
                apply_managed_sessions_now(
                    &mut sessions,
                    &cached.fallback_created,
                    cached.base_now,
                    now,
                );
                return Ok(sessions);
            }
        }
        let built = self.build_sessions(now, false)?;
        let mut sessions = Vec::with_capacity(built.len());
        let mut fallback_created = Vec::new();
        for (index, item) in built.into_iter().enumerate() {
            if item.created_from_now {
                fallback_created.push(index);
            }
            sessions.push(item.session);
        }
        let mut cache = lock_cache(&self.managed_sessions_cache);
        if let Some(cached) = cache.as_ref() {
            if cached.data_revision == self.data_revision {
                let mut hit = cached.sessions.clone();
                apply_managed_sessions_now(
                    &mut hit,
                    &cached.fallback_created,
                    cached.base_now,
                    now,
                );
                return Ok(hit);
            }
        }
        *cache = Some(CachedManagedSessions {
            data_revision: self.data_revision,
            base_now: now,
            sessions: sessions.clone(),
            fallback_created,
        });
        Ok(sessions)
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
        let Some((_, events)) = self
            .session_entries(now)?
            .into_iter()
            .find(|(session, _)| session.session_id == source_id)
        else {
            return Err(format!("场次不存在：{source_id}"));
        };
        let mut events: Vec<StoredEvent> = events.into_iter().map(strip_idempotency_meta).collect();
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
        self.mark_dirty(false);
        self.session_id = session_id.clone();
        self.events = events;
        self.last = None;
        self.idempotency.clear();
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
        let deleted = {
            let Some(persistence) = self.persistence.as_mut() else {
                return Err("当前运行环境不支持场次管理".to_string());
            };
            persistence.delete_session_record(id)?
        };
        if !deleted {
            return Err(format!("场次不存在：{id}"));
        }
        self.mark_dirty(false);
        if last_deleted {
            let Some(persistence) = self.persistence.as_mut() else {
                return Err("当前运行环境不支持场次管理".to_string());
            };
            persistence.set_last(None)?;
            persistence.dismiss_last(id)?;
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
        let events = vec![event];
        let next_last = if keep_last { previous } else { None };
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.replace_session(&session_id, &events)?;
            persistence.set_last(next_last.as_ref())?;
            if !keep_last {
                persistence.dismiss_last(&old_id)?;
            }
        }
        self.mark_dirty(false);
        self.session_id = session_id;
        self.events = events;
        self.last = next_last;
        self.idempotency.clear();
        self.push(now);
        Ok(())
    }

    pub fn restore(&mut self, now: i64) -> Result<bool, String> {
        let Some(last) = self.last.clone() else {
            return Ok(false);
        };
        let session_id = self.next_session_id(now)?;
        let mut events: Vec<StoredEvent> = last
            .events
            .iter()
            .cloned()
            .map(strip_idempotency_meta)
            .collect();
        let next_seq = events
            .iter()
            .map(|event| event.seq)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| "事件序号溢出".to_string())?;
        let event = StoredEvent {
            seq: next_seq,
            t: now,
            kind: "session_restore".to_string(),
            p: json!({"fromSessionId": last.session_id}),
        };
        events.push(event);
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.replace_session(&session_id, &events)?;
            persistence.set_last(None)?;
            persistence.dismiss_last(&last.session_id)?;
        }
        self.mark_dirty(false);
        self.session_id = session_id;
        self.events = events;
        self.last = None;
        self.idempotency.clear();
        self.push(now);
        Ok(true)
    }

    pub fn dismiss_restore(&mut self, now: i64) -> Result<(), String> {
        let old = self.last.as_ref().map(|last| last.session_id.clone());
        if let Some(session_id) = old {
            if let Some(persistence) = self.persistence.as_mut() {
                persistence.set_last(None)?;
                persistence.dismiss_last(&session_id)?;
            }
            self.mark_dirty(false);
            self.last = None;
        }
        self.push(now);
        Ok(())
    }

    fn append_pending(
        &mut self,
        pending: &[PendingEvent],
        now: i64,
        idempotency: Option<IdempotencyMeta>,
    ) -> Result<Vec<StoredEvent>, String> {
        if pending.is_empty() {
            return Ok(Vec::new());
        }
        let first_seq = self
            .events
            .iter()
            .map(|event| event.seq)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| "事件序号溢出".to_string())?;
        let mut stored = Vec::with_capacity(pending.len());
        for (offset, event) in pending.iter().enumerate() {
            let seq = first_seq
                .checked_add(offset as i64)
                .ok_or_else(|| "事件序号溢出".to_string())?;
            stored.push(StoredEvent {
                seq,
                t: now,
                kind: event.kind.clone(),
                p: event.p.clone(),
            });
        }
        if let Some(mut meta) = idempotency {
            meta.event_seqs = stored.iter().map(|event| event.seq).collect();
            if let Some(first) = stored.first_mut() {
                attach_idempotency_meta(first, &meta);
            }
        }
        if let Some(persistence) = self.persistence.as_mut() {
            persistence.append_events(&self.session_id, &stored)?;
        }
        self.events.extend(stored.iter().cloned());
        Ok(stored.into_iter().map(strip_idempotency_meta).collect())
    }

    fn prepare_add_song(&self, args: &mut Value) -> Result<Option<String>, &'static str> {
        let title = args
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let selected = args.get("songId");
        let candidates = if let Some(id) = selected {
            let id = id.as_str().ok_or("not-found")?;
            self.library_song_candidates(Some(id), title, None)
        } else {
            // Validate manual input before normalization or alias expansion.
            song_title::validate(title)?;
            self.library_song_candidates_by_title(title)
        };
        let [song] = candidates.as_slice() else {
            return if selected.is_some() {
                Err("not-found")
            } else {
                Ok(None)
            };
        };

        // A library pick carries the original title, a sung item its queue title.
        let queued = song_title::clip(&song.title);
        if selected.is_some() && title != song.title.trim() && title != queued {
            return Err("not-found");
        }
        song_title::validate(&queued)?;
        args["value"] = Value::String(queued);
        let id = song.id.trim();
        Ok((!id.is_empty()).then(|| id.to_owned()))
    }

    pub fn perform_action(
        &mut self,
        name: &str,
        args: Value,
        now: i64,
    ) -> Result<ActionResponse, String> {
        self.perform_action_with_idempotency_key(name, args, now, None)
    }

    pub fn perform_action_with_idempotency_key(
        &mut self,
        name: &str,
        mut args: Value,
        now: i64,
        idempotency_key: Option<&str>,
    ) -> Result<ActionResponse, String> {
        self.last_action_at = Some(now);
        let args_key = take_idempotency_key_from_args(&mut args);
        let key = match resolve_idempotency_key(idempotency_key, args_key.as_deref()) {
            Ok(key) => key,
            Err(_) => {
                return Ok(ActionResponse {
                    ok: false,
                    body: json!({"ok": false, "error": "invalid-idempotency-key"}),
                });
            }
        };
        let fingerprint = action_fingerprint(name, &args);
        if let Some(key) = key.as_deref() {
            if let Some(existing) = self.idempotency.get(key) {
                if now.saturating_sub(existing.at) < IDEMPOTENCY_TTL_MS {
                    if existing.action == name && existing.fingerprint == fingerprint {
                        return Ok(ActionResponse {
                            ok: true,
                            body: existing.response.clone(),
                        });
                    }
                    return Ok(ActionResponse {
                        ok: false,
                        body: json!({"ok": false, "error": "idempotency-conflict"}),
                    });
                }
            }
        }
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
        // Reject invalid additions before archiving a just-finished session.
        let add_song_id = if name == "addSong" {
            match self.prepare_add_song(&mut args) {
                Ok(id) => id,
                Err(code) => {
                    return Ok(ActionResponse {
                        ok: false,
                        body: json!({"ok": false, "error": code}),
                    });
                }
            }
        } else {
            None
        };
        let mut state = self.state_arc();
        let ended = state.ended_at.unwrap_or(0) != 0;
        if ended
            && matches!(
                name,
                "startStream" | "F1" | "consoleNext" | "addSong" | "addBlindbox" | "approve"
            )
        {
            self.reset(now, true)?;
            state = self.state_arc();
        }
        let outcome = {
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
        let mut pending = match outcome {
            ActionOutcome::Ok { events } => events,
            ActionOutcome::Err { error, name } => {
                let mut body = json!({"ok": false, "error": error});
                if let Some(name) = name {
                    body["name"] = Value::String(name);
                }
                return Ok(ActionResponse { ok: false, body });
            }
        };
        // The reducer may infer another recording from the clipped title.
        if let Some(song_id) = add_song_id {
            for event in &mut pending {
                if event.kind == "queue_add" && event.p["kind"] == "song" {
                    event.p["songId"] = Value::String(song_id.clone());
                }
            }
        }
        let meta = if pending.is_empty() {
            None
        } else {
            key.as_deref().map(|key| IdempotencyMeta {
                key: key.to_string(),
                action: name.to_string(),
                fingerprint: fingerprint.clone(),
                at: now,
                session_id: self.session_id.clone(),
                event_seqs: Vec::new(),
                response: None,
            })
        };
        let stored = self.append_pending(&pending, now, meta)?;
        let events_changed = !stored.is_empty();
        if events_changed {
            self.mark_dirty(false);
        }
        let first_seq = stored.first().map(|event| event.seq).unwrap_or(0);
        let response_body = json!({"ok": true, "events": stored});
        if events_changed {
            if let Some(key) = key.as_deref() {
                self.idempotency
                    .retain(|_, entry| now.saturating_sub(entry.at) < IDEMPOTENCY_TTL_MS);
                self.idempotency.insert(
                    key.to_string(),
                    IdempotencyEntry {
                        action: name.to_string(),
                        fingerprint,
                        at: now,
                        seq: first_seq,
                        response: response_body.clone(),
                    },
                );
            }
        }
        if matches!(name, "endStream" | "endSession") {
            if let Some(object) = self.settings.as_object_mut() {
                object.insert("autoStartBlockedAt".to_string(), json!(now));
            }
            if !events_changed {
                self.mark_dirty(false);
            }
            self.persist_settings()?;
        }
        self.emit("action", json!({"name": name, "at": now}));
        if name == "updateSettings" {
            if let Some(patch) = args.get("patch").filter(|v| v.is_object()) {
                merge_settings(&mut self.settings, patch);
                if !events_changed {
                    self.mark_dirty(false);
                }
                self.persist_settings()?;
            }
        }
        self.push(now);
        self.emit_review_feedback(&state, &stored);
        Ok(ActionResponse {
            ok: true,
            body: response_body,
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
        self.mark_dirty(false);
        self.push(now);
        Ok(self.settings.clone())
    }

    pub fn replace_backup(&mut self, backup: &Value, now: i64) -> Result<usize, String> {
        let settings = backup
            .get("settings")
            .filter(|settings| js::truthy(Some(settings)))
            .cloned()
            .ok_or_else(|| "bad backup".to_string())?;
        let library_present = backup.get("library").is_some();
        if let Some(target) = self.settings.as_object_mut() {
            if let Some(incoming) = settings.as_object() {
                for (key, value) in incoming {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
        if let Some(library) = backup.get("library").cloned() {
            let parsed: SongLibrary = match serde_json::from_value(library) {
                Ok(parsed) => parsed,
                Err(error) => {
                    self.mark_dirty(false);
                    return Err(error.to_string());
                }
            };
            self.library = parsed;
        }
        self.mark_dirty(library_present);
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
        metadata::apply_song_metadata_fields(extra, body);
    }

    pub fn library_op(&mut self, body: &Value, now: i64) -> Result<LibraryResponse, String> {
        let op = body.get("op").and_then(Value::as_str).unwrap_or("");
        let mut changed = false;
        match op {
            "add" => {
                let title = js::string(body.get("title")).trim().to_string();
                if let Err(code) = song_title::validate(&title) {
                    return Ok(LibraryResponse::error(code));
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
                    let title = js::string(Some(title)).trim().to_string();
                    if title != song.title {
                        if let Err(code) = song_title::validate(&title) {
                            return Ok(LibraryResponse::error(code));
                        }
                        song.title = title;
                    }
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
                for (index, song) in parsed.iter().enumerate() {
                    if let Err(code) = song_title::validate(&song.title) {
                        let mut error = LibraryResponse::error(code);
                        error.body["songIndex"] = json!(index + 1);
                        return Ok(error);
                    }
                }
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
            self.mark_dirty(true);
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
        let state = self.state_arc();
        // Resolve the full title before clipping so an old recording cannot
        // be mistaken for another song with the same first 20 characters.
        let mut command = zhouzhou_domain::danmaku::parse_command_for_lookup(&input.text);
        let matched_song_id = command
            .as_mut()
            .filter(|command| command.kind == zhouzhou_domain::danmaku::ItemKindWire::Song)
            .and_then(|command| {
                let candidates = self.library_song_candidates_by_title(&command.value);
                let [song] = candidates.as_slice() else {
                    command.value = song_title::clip(&command.value);
                    return None;
                };
                command.value = song_title::clip(&song.title);
                Some(song.id.trim().to_string())
            });
        let feedback_command = command.clone();
        let mut result = self
            .router
            .route_parsed(input, command, &self.settings, &state, now);
        // The router checks the lock before discarding ordinary chat.
        if result.decision == Decision::Locked && feedback_command.is_none() {
            result.decision = Decision::Ignored;
        }
        for event in &mut result.events {
            if !matches!(
                event.kind.as_str(),
                "queue_add" | "request_in" | "request_auto"
            ) {
                continue;
            }
            if event.p.get("kind").and_then(Value::as_str) != Some("song") {
                continue;
            }
            let has_song_id = event
                .p
                .get("songId")
                .and_then(Value::as_str)
                .is_some_and(|song_id| !song_id.trim().is_empty());
            if has_song_id {
                continue;
            }
            if let Some(song_id) = matched_song_id.as_ref().filter(|id| !id.is_empty()) {
                if let Some(object) = event.p.as_object_mut() {
                    object.insert("songId".to_string(), Value::String(song_id.clone()));
                }
            }
        }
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
            Decision::Suspended => "suspended",
            Decision::Resumed => "resumed",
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
        let mut response = json!({"ok": true, "decision": decision});
        if !result.events.is_empty() {
            let stored = self.append_pending(&result.events, now, None)?;
            self.mark_dirty(false);
            let accepted = self
                .danmaku_stats
                .get("accepted")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            self.danmaku_stats
                .insert("accepted".to_string(), json!(accepted + 1));
            self.push(now);
            response["events"] = json!(stored);
        }
        if let Some(command) = feedback_command {
            if let Some(notice) = self.emit_danmaku_feedback(source, input, command, &result, now) {
                response["feedback"] = notice;
            }
        }
        Ok(response)
    }

    pub fn should_auto_start(&self, dyhub: Option<&Value>) -> bool {
        let state = self.state_arc();
        should_auto_start(&state, dyhub, &self.settings)
    }

    pub fn auto_start(&mut self, dyhub: Option<&Value>, now: i64) -> Result<bool, String> {
        if !self.should_auto_start(dyhub) {
            return Ok(false);
        }
        let state = self.state_arc();
        if state.ended_at.unwrap_or(0) != 0 {
            self.reset(now, true)?;
        }
        let response = self.perform_action("startStream", json!({}), now)?;
        Ok(response.ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zhouzhou_domain::{Badge, ItemKind, Status};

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
        let event = rx.try_recv().unwrap();
        let decoded: Value =
            serde_json::from_str(event.encoded.as_deref().expect("encoded state")).unwrap();
        assert_eq!(decoded["state"]["settings"], updated);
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

    fn runtime_with_library(library: SongLibrary) -> CoreRuntime {
        let mut runtime = CoreRuntime::fresh(json!({"autoApproveLevel":5}), library, 1_000);
        runtime.random = Box::new(SequenceRandom::new(vec![0, 0, 0, 0]));
        runtime
    }

    fn library_with_songs(songs: &[(&str, Option<u64>)]) -> SongLibrary {
        SongLibrary {
            songs: songs
                .iter()
                .enumerate()
                .map(|(index, (title, duration_ms))| {
                    let mut extra = Map::new();
                    extra.insert("artist".to_string(), json!("测试歌手"));
                    if let Some(duration_ms) = duration_ms {
                        extra.insert("durationMs".to_string(), json!(duration_ms));
                        extra.insert("durationSource".to_string(), json!("netease"));
                    }
                    Song {
                        id: format!("s{}", index + 1),
                        title: (*title).to_string(),
                        tags: Vec::new(),
                        extra,
                    }
                })
                .collect(),
            extra: Map::new(),
        }
    }

    #[test]
    fn playback_clock_exposes_canonical_position_pause_and_seek_boundary() {
        let mut runtime = runtime_with_library(library_with_songs(&[("晴天", Some(269_000))]));
        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 2_000)
            .unwrap();
        let queued = runtime.view(2_500);
        assert_eq!(queued["playback"]["confirmed"], false);
        assert_eq!(queued["playback"]["paused"], false);
        assert_eq!(queued["playback"]["currentTimeMs"], 0);
        assert_eq!(queued["playback"]["durationMs"], 269_000);
        assert_eq!(queued["playback"]["positionSource"], "unknown");
        assert_eq!(queued["playback"]["seekSupported"], false);
        assert_eq!(
            queued["playback"]["seekReason"],
            "no-audio-player-integration"
        );

        runtime.perform_action("F1", json!({}), 3_000).unwrap();
        let singing = runtime.view(8_000);
        assert_eq!(singing["playback"]["confirmed"], true);
        assert_eq!(singing["playback"]["paused"], false);
        assert_eq!(singing["playback"]["currentTimeMs"], 5_000);
        assert_eq!(singing["playback"]["durationMs"], 269_000);
        assert_eq!(singing["playback"]["positionSource"], "host-clock");
        assert_eq!(singing["playback"]["observedAtMs"], 8_000);
        assert_eq!(singing["playback"]["seekSupported"], false);
        assert_eq!(singing["timers"]["songMs"], 5_000);
        let encoded: Value = serde_json::from_str(&runtime.view_json(8_000)).unwrap();
        assert_eq!(encoded["playback"]["currentTimeMs"], 5_000);
        assert_eq!(encoded["playback"]["positionSource"], "host-clock");
        assert_eq!(encoded["playback"]["seekSupported"], false);

        runtime.perform_action("F2", json!({}), 9_000).unwrap();
        let paused = runtime.view(15_000);
        assert_eq!(paused["playback"]["confirmed"], true);
        assert_eq!(paused["playback"]["paused"], true);
        assert_eq!(paused["playback"]["currentTimeMs"], 6_000);
        assert_eq!(paused["playback"]["positionSource"], "host-clock");
        assert_eq!(paused["timers"]["songMs"], 6_000);

        runtime.perform_action("F2", json!({}), 16_000).unwrap();
        let resumed = runtime.view(18_000);
        assert_eq!(resumed["playback"]["confirmed"], true);
        assert_eq!(resumed["playback"]["paused"], false);
        assert_eq!(resumed["playback"]["currentTimeMs"], 8_000);
        assert_eq!(resumed["timers"]["songMs"], 8_000);
        let rendered = runtime.render_view(18_000);
        assert_eq!(rendered["playback"]["currentTimeMs"], 8_000);
        assert_eq!(rendered["playback"]["durationMs"], 269_000);
        assert_eq!(rendered["playback"]["seekSupported"], false);

        runtime
            .perform_action("endStream", json!({}), 19_000)
            .unwrap();
        let ended = runtime.view(25_000);
        assert_eq!(ended["playback"]["confirmed"], false);
        assert_eq!(ended["playback"]["paused"], false);
        assert_eq!(ended["playback"]["currentTimeMs"], 0);
        assert_eq!(ended["playback"]["positionSource"], "unknown");
    }

    #[test]
    fn playback_clock_keeps_unknown_duration_unknown_and_clamps_only_known_duration() {
        let mut unknown = runtime_with_library(library_with_songs(&[("无时长", None)]));
        unknown
            .perform_action("addSong", json!({"value":"无时长"}), 2_000)
            .unwrap();
        unknown.perform_action("F1", json!({}), 3_000).unwrap();
        let view = unknown.view(300_000);
        assert_eq!(view["playback"]["durationMs"], Value::Null);
        assert_eq!(view["playback"]["currentTimeMs"], 297_000);
        assert_eq!(view["playback"]["positionSource"], "host-clock");
        assert_eq!(
            unknown.render_view(300_000)["playback"]["durationMs"],
            Value::Null
        );

        let mut known = runtime_with_library(library_with_songs(&[("短歌", Some(6_000))]));
        known
            .perform_action("addSong", json!({"value":"短歌"}), 2_000)
            .unwrap();
        known.perform_action("F1", json!({}), 3_000).unwrap();
        let view = known.view(20_000);
        assert_eq!(view["playback"]["durationMs"], 6_000);
        assert_eq!(view["playback"]["currentTimeMs"], 6_000);
        assert_eq!(view["timers"]["songMs"], 17_000);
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
    fn danmaku_hold_and_resume_suspend_viewer_songs_and_update_workflow() {
        let mut runtime = make_runtime();
        runtime.settings["reviewEnabled"] = json!(false);
        let request = DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 晴天".into(),
            source: "dyhub".into(),
            ..Default::default()
        };
        runtime.ingest_danmaku("dyhub", &request, 2_000).unwrap();
        assert_eq!(runtime.state().queue.len(), 1);

        let hold = DanmakuInput {
            nick: Some("小舟".into()),
            text: "我先暂离一下".into(),
            source: "dyhub".into(),
            ..Default::default()
        };
        let result = runtime.ingest_danmaku("dyhub", &hold, 3_000).unwrap();
        assert_eq!(result["decision"], "suspended");
        assert!(runtime.state().queue.is_empty());
        assert_eq!(runtime.state().suspended.len(), 1);
        let workflow = runtime.workflow_status(3_500);
        assert_eq!(workflow.items[0].status, "suspended");
        assert_eq!(workflow.items[0].status_label, "已挂起");

        let back = DanmakuInput {
            nick: Some("小舟".into()),
            text: "我回来了".into(),
            source: "dyhub".into(),
            ..Default::default()
        };
        let result = runtime.ingest_danmaku("dyhub", &back, 4_000).unwrap();
        assert_eq!(result["decision"], "resumed");
        assert_eq!(runtime.state().queue.len(), 1);
        assert!(runtime.state().suspended.is_empty());
        let workflow = runtime.workflow_status(4_500);
        assert_eq!(workflow.items[0].status, "accepted");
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
    fn song_title_limit_applies_before_mutating_the_queue_or_library() {
        let mut runtime = make_runtime();
        let exact = "𠮷".repeat(20);
        let long = format!("{exact}字");
        let added = runtime
            .perform_action("addSong", json!({"value":exact}), 1_100)
            .unwrap();
        assert!(added.ok);
        let current = runtime.state().current.unwrap();
        assert_eq!(current.title, exact);
        let refused = runtime
            .perform_action(
                "renameItem",
                json!({"itemId":current.item_id, "title":long}),
                1_200,
            )
            .unwrap();
        assert_eq!(refused.body["error"], "title-too-long");
        assert_eq!(runtime.state().current.unwrap().title, exact);
        runtime
            .perform_action("startStream", json!({}), 1_300)
            .unwrap();
        runtime
            .perform_action("endStream", json!({}), 1_400)
            .unwrap();
        let session = runtime.session_id().to_string();
        let refused = runtime
            .perform_action("addSong", json!({"value":long}), 1_500)
            .unwrap();
        assert_eq!(refused.body["error"], "title-too-long");
        assert_eq!(runtime.session_id(), session);
        assert_eq!(runtime.state().current.unwrap().title, exact);
        let bulk = runtime
            .library_op(
                &json!({"op":"bulk","text":format!("短歌|标签\n{long}")}),
                1_600,
            )
            .unwrap();
        assert_eq!(bulk.body["error"], "title-too-long");
        assert_eq!(bulk.body["songIndex"], 2);
        assert!(runtime.library().songs.is_empty());
        assert!(
            !runtime
                .library_op(&json!({"op":"add", "title":long}), 1_700)
                .unwrap()
                .ok
        );
        assert!(
            runtime
                .library_op(&json!({"op":"add", "title":exact}), 1_800)
                .unwrap()
                .ok
        );
        let id = runtime.library().songs[0].id.clone();
        let edited = runtime
            .library_op(&json!({"op":"update", "id":id,"title":long}), 1_900)
            .unwrap();
        assert_eq!(edited.body["error"], "title-too-long");
        assert_eq!(runtime.library().songs[0].title, exact);
    }

    #[test]
    fn legacy_song_pick_and_sung_requeue_keep_the_selected_recording() {
        let short = format!("{}👩‍🎤", "𠮷".repeat(19));
        let original = format!("{short}现场版");
        let mut runtime = runtime_with_library(library_with_songs(&[
            (&short, None),
            (&original, Some(123_000)),
        ]));
        let added = runtime
            .perform_action("addSong", json!({"songId":"s2", "value":original}), 2_000)
            .unwrap();
        assert!(added.ok, "{}", added.body);
        assert_eq!(runtime.events().last().unwrap().p["value"], short);
        runtime.perform_action("F1", json!({}), 3_000).unwrap();
        runtime.perform_action("F1", json!({}), 8_000).unwrap();
        let sung = &runtime.state().sung[0];
        assert_eq!(sung.title, short);
        assert_eq!(sung.song_id.as_deref(), Some("s2"));
        runtime
            .perform_action("endStream", json!({}), 9_000)
            .unwrap();
        let requeued = runtime
            .perform_action(
                "addSong",
                json!({"songId":sung.song_id, "value":sung.title}),
                10_000,
            )
            .unwrap();
        assert!(requeued.ok, "{}", requeued.body);
        assert!(runtime.last().is_some());
        let event = runtime.events().last().unwrap();
        assert_eq!(event.p["value"], short);
        assert_eq!(event.p["songId"], "s2");
        assert_eq!(
            runtime.view(10_100)["state"]["current"]["durationMs"],
            123_000
        );
        assert_eq!(runtime.library().songs[1].title, original);
    }

    #[test]
    fn legacy_song_alias_wins_over_a_different_song_named_like_the_clipped_title() {
        let short = "歌".repeat(20);
        let original = format!("{short}录音版");
        let mut library = library_with_songs(&[(&short, None), (&original, None)]);
        library.songs[1]
            .extra
            .insert("aliases".into(), json!(["录音版"]));
        let mut runtime = runtime_with_library(library);
        let added = runtime
            .perform_action("addSong", json!({"value":"录音版"}), 2_000)
            .unwrap();
        assert!(added.ok, "{}", added.body);
        let event = runtime.events().last().unwrap();
        assert_eq!(event.p["value"], short);
        assert_eq!(event.p["songId"], "s2");
        assert_eq!(runtime.library().songs[1].title, original);
    }

    #[test]
    fn danmaku_matches_the_complete_legacy_title_before_clipping() {
        let short = "晚".repeat(20);
        let original = format!("{short}现场版");
        let mut runtime =
            runtime_with_library(library_with_songs(&[(&short, None), (&original, None)]));
        for (title, expected_id) in [(original, Some("s2")), (format!("{short}其他"), None)] {
            let input = DanmakuInput {
                text: format!("点一首《{title}》"),
                nick: Some(title),
                ..Default::default()
            };
            let result = runtime.ingest_danmaku("dyhub", &input, 2_000).unwrap();
            let payload = &result["events"][0]["p"];
            assert_eq!(payload["value"], short);
            assert_eq!(payload["songId"].as_str(), expected_id);
        }
        runtime.perform_action("F6", json!({}), 3_000).unwrap();
        assert_eq!(runtime.state().queue[0].song_id.as_deref(), Some("s2"));
    }

    #[test]
    fn invalid_legacy_song_inputs_preserve_the_ended_session() {
        let short = "歌".repeat(20);
        let original = format!("{short}新版");
        let mut runtime =
            runtime_with_library(library_with_songs(&[(&short, None), (&original, None)]));
        runtime
            .perform_action("startStream", json!({}), 2_000)
            .unwrap();
        runtime
            .perform_action("endStream", json!({}), 3_000)
            .unwrap();
        let session = runtime.session_id().to_owned();
        let events = runtime.events().to_vec();
        for (args, error) in [
            (json!({"value":original}), "title-too-long"),
            (json!({"value":format!("{short}！")}), "title-too-long"),
            (
                json!({"songId":"s2", "value":format!("{short}旧版")}),
                "not-found",
            ),
            (json!({"songId":"s2", "value":"歌"}), "not-found"),
            (json!({"songId":"deleted", "value":short}), "not-found"),
            (json!({"songId":" ", "value":short}), "not-found"),
            (json!({"songId":2, "value":short}), "not-found"),
        ] {
            let rejected = runtime.perform_action("addSong", args, 4_000).unwrap();
            assert_eq!(rejected.body["error"], error, "{}", rejected.body);
            assert_eq!(runtime.session_id(), session);
            assert_eq!(runtime.events(), events);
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
            text: "点一首：《SUn-ny》".into(),
            ..Default::default()
        };
        runtime.ingest_danmaku("dyhub", &input, 2_000).unwrap();
        assert_eq!(runtime.state().queue[0].title, "晴天");
        let original = DanmakuInput {
            text: "排一首 晴天".into(),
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
    fn a_resolved_song_title_is_never_reparsed_as_a_request() {
        let mut runtime = make_runtime();
        runtime
            .library_op(
                &json!({"op":"add", "title":"排一首盲盒", "aliases":["小盒"]}),
                1_500,
            )
            .unwrap();
        let input = DanmakuInput {
            nick: Some("小舟".into()),
            text: "点歌 小盒".into(),
            ..Default::default()
        };
        let result = runtime.ingest_danmaku("dyhub", &input, 2_000).unwrap();
        let event = &result["events"][0]["p"];
        assert_eq!(event["kind"], "song");
        assert_eq!(event["value"], "排一首盲盒");
        assert_eq!(event["nick"], "小舟");
        assert!(event["songId"].is_string());
        let original = DanmakuInput {
            text: "排队《排一首盲盒》".into(),
            ..input
        };
        let retry = runtime.ingest_danmaku("dyhub", &original, 2_100).unwrap();
        assert_eq!(retry["decision"], "duplicate");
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

    #[derive(Clone, Default)]
    struct CountingPersistence {
        history_calls: std::sync::Arc<AtomicUsize>,
        record_calls: std::sync::Arc<AtomicUsize>,
        sessions: Vec<StoredSession>,
        history: Vec<SessionSlice>,
    }

    impl RuntimePersistence for CountingPersistence {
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
            Ok(())
        }

        fn session_records(&self) -> Result<Vec<StoredSession>, String> {
            self.record_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.sessions.clone())
        }

        fn history_sessions(&self) -> Result<Vec<SessionSlice>, String> {
            self.history_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.history.clone())
        }

        fn delete_session_record(&mut self, session_id: &str) -> Result<bool, String> {
            let before = self.sessions.len();
            self.sessions
                .retain(|session| session.session_id != session_id);
            Ok(self.sessions.len() != before)
        }
    }

    fn runtime_with_persistence(persistence: impl RuntimePersistence + 'static) -> CoreRuntime {
        CoreRuntime::from_parts(
            json!({}),
            json!({}),
            SongLibrary::default(),
            vec![StoredEvent {
                seq: 1,
                t: 1_000,
                kind: "session_new".into(),
                p: json!({"sessionId": "s1", "startedAt": 1_000}),
            }],
            "s1".into(),
            None,
            Box::new(SequenceRandom::new(vec![0, 0, 0, 0])),
            Some(Box::new(persistence)),
        )
    }

    #[test]
    fn revisions_track_state_settings_library_and_session_mutations() {
        let mut runtime = make_runtime();
        assert_eq!(runtime.revision(), 0);
        assert_eq!(runtime.library_revision(), 0);
        let initial = runtime.view(1_000);
        assert_eq!(initial["revision"], 0);
        assert_eq!(initial["libraryRevision"], 0);

        runtime
            .update_settings(json!({"anchor":{"name":"主播"}}), 2_000)
            .unwrap();
        assert_eq!(runtime.revision(), 1);
        assert_eq!(runtime.library_revision(), 0);
        assert_eq!(runtime.view(2_000)["revision"], 1);

        runtime
            .library_op(&json!({"op":"add","title":"晴天"}), 3_000)
            .unwrap();
        assert_eq!(runtime.revision(), 2);
        assert_eq!(runtime.library_revision(), 1);

        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 4_000)
            .unwrap();
        assert_eq!(runtime.revision(), 3);
        assert_eq!(runtime.library_revision(), 1);

        runtime.new_session(5_000).unwrap();
        assert_eq!(runtime.revision(), 4);
        assert_eq!(runtime.library_revision(), 1);

        runtime.replace_loaded_state(
            json!({}),
            json!({}),
            SongLibrary::default(),
            vec![StoredEvent {
                seq: 1,
                t: 6_000,
                kind: "session_new".into(),
                p: json!({"sessionId":"s2","startedAt":6_000}),
            }],
            "s2".into(),
            None,
        );
        assert_eq!(runtime.revision(), 5);
        assert_eq!(runtime.library_revision(), 2);

        runtime
            .replace_backup(
                &json!({"settings":{"anchor":{"name":"新主播"}},"library":{"songs":[]}}),
                7_000,
            )
            .unwrap();
        assert_eq!(runtime.revision(), 6);
        assert_eq!(runtime.library_revision(), 3);
        assert_eq!(runtime.state().settings["anchor"]["name"], "新主播");
    }

    #[test]
    fn cached_state_refreshes_after_mutations() {
        let mut runtime = make_runtime();
        assert!(runtime.state().queue.is_empty());
        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 2_000)
            .unwrap();
        assert_eq!(runtime.state().queue.len(), 1);
        runtime
            .update_settings(json!({"anchor":{"name":"新主播"}}), 3_000)
            .unwrap();
        assert_eq!(runtime.state().settings["anchor"]["name"], "新主播");
        runtime
            .library_op(&json!({"op":"add","title":"稻香"}), 4_000)
            .unwrap();
        assert_eq!(runtime.state().queue[0].title, "晴天");
        runtime.new_session(5_000).unwrap();
        assert!(runtime.state().queue.is_empty());
    }

    #[test]
    fn ambiguous_same_title_does_not_inject_first_song_credit() {
        let mut runtime = runtime_with_library(SongLibrary {
            songs: vec![
                Song {
                    id: "s1".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: json!({"artist": "周杰伦"}).as_object().unwrap().clone(),
                },
                Song {
                    id: "s2".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: json!({"artist": "RyaVocal"}).as_object().unwrap().clone(),
                },
            ],
            extra: Map::new(),
        });
        runtime
            .perform_action("addSong", json!({"value": "晴天"}), 2_000)
            .unwrap();
        let view = runtime.view(2_500);
        assert!(view["state"]["current"].get("credit").is_none());
        assert!(view["state"]["queue"][0].get("credit").is_none());

        // Choosing a specific recording from the console must survive replay.
        let selected = runtime
            .perform_action("addSong", json!({"value": "晴天", "songId": "s2"}), 3_000)
            .unwrap();
        assert!(selected.ok);
        assert_eq!(runtime.events().last().unwrap().p["songId"], "s2");
        let view = runtime.view(3_500);
        assert_eq!(view["state"]["queue"][1]["credit"]["artist"], "RyaVocal");
        let previous_count = runtime.events().len();
        for args in [
            json!({"value": "晴天", "songId": "deleted"}),
            json!({"value": "已改名", "songId": "s2"}),
        ] {
            let stale = runtime.perform_action("addSong", args, 4_000).unwrap();
            assert!(!stale.ok);
            assert_eq!(stale.body["error"], "not-found");
            assert_eq!(runtime.events().len(), previous_count);
        }
    }

    #[test]
    fn unique_alias_binds_song_id_even_when_canonical_title_is_ambiguous() {
        let mut runtime = runtime_with_library(SongLibrary {
            songs: vec![
                Song {
                    id: "s1".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: json!({"artist": "周杰伦", "aliases": ["Sunny"]})
                        .as_object()
                        .unwrap()
                        .clone(),
                },
                Song {
                    id: "s2".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: json!({"artist": "RyaVocal"}).as_object().unwrap().clone(),
                },
            ],
            extra: Map::new(),
        });
        runtime.settings["reviewEnabled"] = json!(true);

        let added = runtime
            .perform_action("addSong", json!({"value": "sunny"}), 2_000)
            .unwrap();
        assert!(added.ok);
        assert_eq!(runtime.state().queue[0].title, "晴天");
        assert_eq!(runtime.state().queue[0].song_id.as_deref(), Some("s1"));
        assert_eq!(runtime.events().last().unwrap().p["songId"], json!("s1"));

        let request = DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 sunny".into(),
            ..Default::default()
        };
        let response = runtime.ingest_danmaku("dyhub", &request, 5_000).unwrap();
        assert_eq!(response["decision"], "pending");
        let request_event = runtime.events().last().unwrap().clone();
        assert_eq!(request_event.kind, "request_in");
        assert_eq!(request_event.p["value"], json!("晴天"));
        assert_eq!(request_event.p["songId"], json!("s1"));

        let approved = runtime.perform_action("approve", json!({}), 6_000).unwrap();
        assert!(approved.ok);
        let state = runtime.state();
        assert_eq!(state.queue.last().unwrap().title, "晴天");
        assert_eq!(state.queue.last().unwrap().song_id.as_deref(), Some("s1"));
    }

    #[test]
    fn ambiguous_alias_does_not_rewrite_or_bind_first_match() {
        let mut runtime = runtime_with_library(SongLibrary {
            songs: vec![
                Song {
                    id: "s1".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: json!({"artist": "周杰伦", "aliases": ["Sunny"]})
                        .as_object()
                        .unwrap()
                        .clone(),
                },
                Song {
                    id: "s2".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: json!({"artist": "RyaVocal", "aliases": ["Sunny"]})
                        .as_object()
                        .unwrap()
                        .clone(),
                },
            ],
            extra: Map::new(),
        });
        runtime.settings["reviewEnabled"] = json!(false);

        runtime
            .perform_action("addSong", json!({"value": "sunny"}), 2_000)
            .unwrap();
        assert_eq!(runtime.state().queue[0].title, "sunny");
        assert_eq!(runtime.state().queue[0].song_id, None);
        assert!(runtime.events().last().unwrap().p.get("songId").is_none());

        let request = DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 sunny".into(),
            ..Default::default()
        };
        runtime.ingest_danmaku("dyhub", &request, 5_000).unwrap();
        let queued = runtime.state().queue.last().unwrap().clone();
        assert_eq!(queued.title, "sunny");
        assert_eq!(queued.song_id, None);
    }

    #[test]
    fn library_index_and_credits_refresh_across_library_mutations() {
        let mut runtime = make_runtime();
        runtime
            .library_op(
                &json!({"op":"add","title":"晴天","artist":"周杰伦","aliases":["Sunny"]}),
                1_500,
            )
            .unwrap();
        assert_eq!(runtime.library_song("晴 天").unwrap().title, "晴天");
        assert_eq!(runtime.library_song("sun-ny").unwrap().title, "晴天");
        let song_id = runtime.library().songs[0].id.clone();

        runtime
            .perform_action("addSong", json!({"value":"sunny"}), 2_000)
            .unwrap();
        let full = runtime.view(2_500);
        assert_eq!(full["state"]["current"]["credit"]["artist"], "周杰伦");
        assert_eq!(full["state"]["queue"][0]["credit"]["artist"], "周杰伦");

        let rendered = runtime.render_view(2_500);
        assert_eq!(rendered.as_object().unwrap().len(), 3);
        assert_eq!(rendered["playback"]["confirmed"], false);
        assert_eq!(rendered["playback"]["state"], "idle");
        assert_eq!(rendered["state"]["current"]["credit"]["artist"], "周杰伦");
        assert!(rendered["state"]["queue"][0].get("credit").is_none());
        assert!(rendered.get("workflow").is_none());
        assert!(rendered.get("last").is_none());
        assert!(rendered.get("danmaku").is_none());
        assert!(rendered.get("render").is_none());
        assert!(rendered.get("serverTime").is_none());
        assert_eq!(rendered["timers"], full["timers"]);

        runtime
            .library_op(
                &json!({"op":"update","id":song_id,"artist":"新署名","aliases":["Clear"]}),
                3_000,
            )
            .unwrap();
        assert!(runtime.library_song("sunny").is_none());
        assert_eq!(runtime.library_song("clear").unwrap().title, "晴天");
        let updated = runtime.view(3_500);
        assert_eq!(updated["state"]["current"]["credit"]["artist"], "新署名");
        assert_eq!(updated["state"]["queue"][0]["credit"]["artist"], "新署名");

        runtime
            .library_op(&json!({"op":"delete","id":song_id}), 4_000)
            .unwrap();
        assert!(runtime.library_song("晴天").is_none());
        let deleted = runtime.view(4_500);
        assert!(deleted["state"]["current"].get("credit").is_none());
        assert!(deleted["state"]["queue"][0].get("credit").is_none());
    }

    #[test]
    fn workflow_cache_tracks_confirmed_completion_and_invalidates_on_new_session() {
        let events = vec![
            StoredEvent {
                seq: 1,
                t: 1_000,
                kind: "session_new".into(),
                p: json!({"sessionId":"s1","startedAt":1_000}),
            },
            StoredEvent {
                seq: 2,
                t: 2_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"q_2","kind":"song","value":"歌"}),
            },
            StoredEvent {
                seq: 3,
                t: 2_500,
                kind: "song_start".into(),
                p: json!({"itemId":"q_2"}),
            },
            StoredEvent {
                seq: 4,
                t: 3_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"q_2"}),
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
        let first = runtime.workflow_status(10_000);
        let first_item = first
            .items
            .iter()
            .find(|item| item.item_id == "q_2")
            .unwrap();
        assert_eq!(first.generated_at, 10_000);
        assert_eq!(first_item.status, "completed");
        assert_eq!(first_item.started_at, Some(2_500));
        assert_eq!(first_item.finished_at, Some(3_000));
        assert_eq!(first_item.updated_at, 3_000);

        let second = runtime.workflow_status(20_000);
        let second_item = second
            .items
            .iter()
            .find(|item| item.item_id == "q_2")
            .unwrap();
        assert_eq!(second.generated_at, 20_000);
        assert_eq!(second_item.finished_at, Some(3_000));
        assert_eq!(second_item.updated_at, 3_000);

        let mut runtime = make_runtime();
        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 2_000)
            .unwrap();
        assert_eq!(runtime.workflow_status(3_000).accepted_count, 1);
        runtime.perform_action("F1", json!({}), 4_000).unwrap();
        let playing = runtime.workflow_status(5_000);
        assert_eq!(playing.playing_count, 1);
        assert_eq!(playing.completed_count, 0);
        runtime.new_session(6_000).unwrap();
        assert!(runtime.workflow_status(7_000).items.is_empty());
    }

    #[test]
    fn unconfirmed_finish_keeps_workflow_accepted_and_state_idle() {
        let events = vec![
            StoredEvent {
                seq: 1,
                t: 1_000,
                kind: "session_new".into(),
                p: json!({"sessionId":"s1","startedAt":1_000}),
            },
            StoredEvent {
                seq: 2,
                t: 2_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"q_2","kind":"song","value":"歌"}),
            },
            StoredEvent {
                seq: 3,
                t: 3_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"q_2"}),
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
        let workflow = runtime.workflow_status(10_000);
        let item = workflow
            .items
            .iter()
            .find(|item| item.item_id == "q_2")
            .unwrap();
        assert_eq!(item.status, "accepted");
        assert_eq!(item.finished_at, None);
        assert_eq!(workflow.accepted_count, 1);
        assert_eq!(workflow.completed_count, 0);
        let state = runtime.state();
        assert_eq!(state.status, Status::Idle);
        assert!(state.sung.is_empty());
        assert_eq!(runtime.view(10_000)["playback"]["confirmed"], false);
    }

    #[test]
    fn workflow_cache_matches_uncached_replay_across_now_values() {
        let events = vec![
            StoredEvent {
                seq: 1,
                t: 1_000,
                kind: "session_new".into(),
                p: json!({"sessionId":"s1","startedAt":1_000}),
            },
            StoredEvent {
                seq: 2,
                t: 2_000,
                kind: "request_in".into(),
                p: json!({"requestId":"r1","kind":"song","value":"A","nick":"n","source":"danmaku"}),
            },
            StoredEvent {
                seq: 3,
                t: 2_500,
                kind: "request_approve".into(),
                p: json!({"requestId":"r1"}),
            },
            StoredEvent {
                seq: 4,
                t: 3_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"q_4","kind":"song","value":"B"}),
            },
            StoredEvent {
                seq: 5,
                t: 4_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"q_3"}),
            },
            StoredEvent {
                seq: 6,
                t: 5_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"q_4"}),
            },
            StoredEvent {
                seq: 7,
                t: 6_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"q_4","kind":"song","value":"B2"}),
            },
            StoredEvent {
                seq: 8,
                t: 7_000,
                kind: "queue_rename".into(),
                p: json!({"itemId":"q_4","title":"B3"}),
            },
            StoredEvent {
                seq: 9,
                t: 8_000,
                kind: "queue_remove".into(),
                p: json!({"itemId":"q_4"}),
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
        let state = runtime.state_arc();
        for now in [20_000, 500, 10_000, 30_000] {
            let (expected, _) = workflow_snapshot_from_events(&runtime.events, &state, now);
            assert_eq!(runtime.workflow_status(now), expected, "now={now}");
        }
    }

    #[test]
    fn view_workflow_value_matches_workflow_status_across_now_values() {
        let events = vec![
            StoredEvent {
                seq: 1,
                t: 1_000,
                kind: "session_new".into(),
                p: json!({"sessionId":"s1","startedAt":1_000}),
            },
            StoredEvent {
                seq: 2,
                t: 2_000,
                kind: "request_in".into(),
                p: json!({"requestId":"r1","kind":"song","value":"A","nick":"n","source":"danmaku"}),
            },
            StoredEvent {
                seq: 3,
                t: 2_500,
                kind: "request_approve".into(),
                p: json!({"requestId":"r1"}),
            },
            StoredEvent {
                seq: 4,
                t: 3_000,
                kind: "queue_add".into(),
                p: json!({"itemId":"q_4","kind":"song","value":"B"}),
            },
            StoredEvent {
                seq: 5,
                t: 4_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"q_3"}),
            },
            StoredEvent {
                seq: 6,
                t: 5_000,
                kind: "song_finish".into(),
                p: json!({"itemId":"q_4"}),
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
        let _ = runtime.view(20_000);
        for now in [20_000, 500, 10_000, 30_000, 500] {
            let expected = serde_json::to_value(runtime.workflow_status(now)).unwrap();
            assert_eq!(runtime.view(now)["workflow"], expected, "now={now}");
        }
    }

    #[test]
    fn danmaku_status_updates_keep_data_caches_warm() {
        let record_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let history_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let persistence = CountingPersistence {
            record_calls: record_calls.clone(),
            history_calls: history_calls.clone(),
            ..Default::default()
        };
        let mut runtime = runtime_with_persistence(persistence);
        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 2_000)
            .unwrap();
        let _ = runtime.managed_sessions(10_000).unwrap();
        let _ = runtime.statistics(10_000).unwrap();
        let record_before = record_calls.load(Ordering::SeqCst);
        let history_before = history_calls.load(Ordering::SeqCst);

        for index in 0..5 {
            runtime.set_danmaku_status(
                json!({"label":"已连接","recentEvents":[{"at":index,"text":"晚上好"}]}),
                11_000 + index,
            );
        }
        let _ = runtime.managed_sessions(12_000).unwrap();
        let _ = runtime.statistics(12_000).unwrap();
        assert_eq!(record_calls.load(Ordering::SeqCst), record_before);
        assert_eq!(history_calls.load(Ordering::SeqCst), history_before);
        assert_eq!(runtime.view(12_000)["revision"], 6);

        runtime
            .perform_action("addSong", json!({"value":"月光"}), 13_000)
            .unwrap();
        let _ = runtime.managed_sessions(14_000).unwrap();
        assert!(record_calls.load(Ordering::SeqCst) > record_before);
    }

    #[test]
    fn library_index_and_render_credit_refresh_after_loaded_state_backup_and_bulk() {
        let mut runtime = make_runtime();
        runtime
            .library_op(
                &json!({"op":"add","title":"晴天","artist":"A","aliases":["Sunny"]}),
                1_500,
            )
            .unwrap();
        assert_eq!(runtime.library_song("sunny").unwrap().title, "晴天");

        let loaded_library: SongLibrary = serde_json::from_value(json!({"songs":[{
            "id":"moon","title":"月光","artist":"B","aliases":["Moon"]
        }]}))
        .unwrap();
        runtime.replace_loaded_state(
            json!({}),
            json!({}),
            loaded_library,
            vec![StoredEvent {
                seq: 1,
                t: 1_600,
                kind: "session_new".into(),
                p: json!({"sessionId":"s2","startedAt":1_600}),
            }],
            "s2".into(),
            None,
        );
        assert!(runtime.library_song("晴天").is_none());
        assert_eq!(runtime.library_song("moon").unwrap().title, "月光");
        runtime
            .perform_action("addSong", json!({"value":"Moon"}), 2_000)
            .unwrap();
        let view = runtime.view(2_100);
        assert_eq!(view["state"]["current"]["credit"]["artist"], "B");
        let rendered = runtime.render_view(2_100);
        assert_eq!(rendered["state"]["current"]["credit"]["artist"], "B");

        let library_revision = runtime.library_revision();
        runtime
            .library_op(&json!({"op":"bulk","text":"稻香 | 流行\n"}), 3_000)
            .unwrap();
        assert!(runtime.library_revision() > library_revision);
        assert_eq!(runtime.library_song("稻香").unwrap().title, "稻香");

        let library_revision = runtime.library_revision();
        runtime
            .replace_backup(
                &json!({
                    "settings":{"anchor":{"name":"新主播"}},
                    "library":{"songs":[{
                        "id":"nocturne","title":"夜曲","artist":"C","aliases":["Nocturne"]
                    }]}
                }),
                4_000,
            )
            .unwrap();
        assert!(runtime.library_revision() > library_revision);
        assert_eq!(runtime.library_song("nocturne").unwrap().title, "夜曲");
        assert!(runtime.library_song("稻香").is_none());
        assert!(runtime.view(4_100)["state"]["current"]
            .get("credit")
            .is_none());
    }

    #[test]
    fn statistics_cache_reuses_results_and_invalidates_on_mutations() {
        let history_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let persistence = CountingPersistence {
            history_calls: history_calls.clone(),
            ..Default::default()
        };
        let mut runtime = runtime_with_persistence(persistence);

        let first = runtime.statistics(10_000).unwrap();
        assert_eq!(history_calls.load(Ordering::SeqCst), 1);
        let second = runtime.statistics(11_000).unwrap();
        assert_eq!(history_calls.load(Ordering::SeqCst), 1);
        assert_eq!(first.generated_at, 10_000);
        assert_eq!(second.generated_at, 11_000);

        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 12_000)
            .unwrap();
        runtime.statistics(13_000).unwrap();
        assert_eq!(history_calls.load(Ordering::SeqCst), 2);

        runtime
            .update_settings(json!({"anchor":{"name":"主播"}}), 14_000)
            .unwrap();
        runtime.statistics(15_000).unwrap();
        assert_eq!(history_calls.load(Ordering::SeqCst), 3);

        runtime
            .library_op(&json!({"op":"add","title":"晴天"}), 16_000)
            .unwrap();
        runtime.statistics(17_000).unwrap();
        assert_eq!(history_calls.load(Ordering::SeqCst), 4);

        runtime.new_session(18_000).unwrap();
        runtime.statistics(19_000).unwrap();
        assert_eq!(history_calls.load(Ordering::SeqCst), 5);

        runtime
            .statistics(19_000 + 8 * 24 * 60 * 60 * 1_000)
            .unwrap();
        assert_eq!(history_calls.load(Ordering::SeqCst), 6);

        let replacement_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let replacement = CountingPersistence {
            history_calls: replacement_calls.clone(),
            ..Default::default()
        };
        runtime.set_persistence(Box::new(replacement));
        runtime.statistics(20_000).unwrap();
        assert_eq!(replacement_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn managed_sessions_and_exports_reuse_revision_caches() {
        let record_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let persistence = CountingPersistence {
            record_calls: record_calls.clone(),
            sessions: vec![StoredSession {
                session_id: "old".into(),
                created_at: 500,
                started_at: None,
                ended_at: None,
                status: "archived".into(),
                archived_at: Some(600),
                restored_from: None,
                events: vec![
                    StoredEvent {
                        seq: 1,
                        t: 500,
                        kind: "session_new".into(),
                        p: json!({}),
                    },
                    StoredEvent {
                        seq: 2,
                        t: 550,
                        kind: "queue_add".into(),
                        p: json!({"itemId":"q_2","kind":"song","value":"旧歌"}),
                    },
                ],
            }],
            ..Default::default()
        };
        let mut runtime = runtime_with_persistence(persistence);

        let first = runtime.managed_sessions(10_000).unwrap();
        assert_eq!(record_calls.load(Ordering::SeqCst), 1);
        let second = runtime.managed_sessions(11_000).unwrap();
        assert_eq!(record_calls.load(Ordering::SeqCst), 1);
        assert_eq!(first, second);
        let old = first
            .iter()
            .find(|session| session.session_id == "old")
            .unwrap();
        assert_eq!(old.event_count, 2);
        assert_eq!(old.status, "archived");
        assert!(old.can_restore);

        let export = runtime.export_session("old", 10_500).unwrap();
        assert_eq!(record_calls.load(Ordering::SeqCst), 2);
        let export_again = runtime.export_session("old", 11_500).unwrap();
        assert_eq!(record_calls.load(Ordering::SeqCst), 2);
        assert_eq!(export.events, export_again.events);
        assert_eq!(export.exported_at, 10_500);
        assert_eq!(export_again.exported_at, 11_500);

        runtime.new_session(12_000).unwrap();
        runtime.managed_sessions(13_000).unwrap();
        assert_eq!(record_calls.load(Ordering::SeqCst), 3);

        runtime.delete_session("old", 14_000).unwrap();
        let after_delete = runtime.managed_sessions(15_000).unwrap();
        assert_eq!(record_calls.load(Ordering::SeqCst), 4);
        assert!(after_delete
            .iter()
            .all(|session| session.session_id != "old"));
    }

    #[test]
    fn session_summary_cache_refreshes_fallback_creation_time() {
        let record_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let persistence = CountingPersistence {
            record_calls: record_calls.clone(),
            ..Default::default()
        };
        let runtime = CoreRuntime::from_parts(
            json!({}),
            json!({}),
            SongLibrary::default(),
            Vec::new(),
            "s1".into(),
            None,
            Box::new(SequenceRandom::new(vec![])),
            Some(Box::new(persistence)),
        );

        let first = runtime.managed_sessions(10_000).unwrap();
        assert_eq!(first[0].created_at, 10_000);
        let second = runtime.managed_sessions(20_000).unwrap();
        assert_eq!(second[0].created_at, 20_000);
        assert_eq!(record_calls.load(Ordering::SeqCst), 1);

        let export = runtime.export_session("s1", 30_000).unwrap();
        assert_eq!(export.session.created_at, 30_000);
        assert_eq!(record_calls.load(Ordering::SeqCst), 2);
        let export_again = runtime.export_session("s1", 40_000).unwrap();
        assert_eq!(export_again.session.created_at, 40_000);
        assert_eq!(record_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn state_broadcast_includes_encoded_json_and_actions_do_not() {
        let mut runtime = make_runtime();
        let mut receiver = runtime.subscribe();
        runtime
            .perform_action("addSong", json!({"value":"晴天"}), 2_000)
            .unwrap();
        let action = receiver.try_recv().unwrap();
        assert_eq!(action.event, "action");
        assert!(action.encoded.is_none());

        let state = receiver.try_recv().unwrap();
        assert_eq!(state.event, "state");
        let encoded = state.encoded.as_deref().expect("encoded state");
        assert_eq!(
            encoded,
            serde_json::to_string(&runtime.view(2_000)).unwrap()
        );
        let decoded: Value = serde_json::from_str(encoded).unwrap();
        assert_eq!(decoded["revision"], runtime.revision());
        assert_eq!(decoded["libraryRevision"], runtime.library_revision());
        assert_eq!(
            decoded["state"]["queue"],
            runtime.view(2_000)["state"]["queue"]
        );
    }

    #[test]
    fn idempotent_actions_dedupe_conflict_expire_and_survive_restart() {
        let mut runtime = make_runtime();
        let add_args = json!({"value":"晴天"});
        let first = runtime
            .perform_action_with_idempotency_key(
                "addSong",
                add_args.clone(),
                2_000,
                Some("enqueue-1"),
            )
            .unwrap();
        assert!(first.ok);
        assert_eq!(first.body["events"].as_array().unwrap().len(), 1);
        assert_eq!(first.body["events"][0]["type"], "queue_add");
        assert!(first.body["events"][0]["p"].get("_idempotency").is_none());
        assert!(runtime.events()[1].p.get("_idempotency").is_some());
        assert_eq!(runtime.state().queue.len(), 1);
        assert_eq!(runtime.events().len(), 2);

        let duplicate = runtime
            .perform_action_with_idempotency_key(
                "addSong",
                add_args.clone(),
                2_100,
                Some("enqueue-1"),
            )
            .unwrap();
        assert!(duplicate.ok);
        assert_eq!(duplicate.body, first.body);
        assert_eq!(runtime.state().queue.len(), 1);
        assert_eq!(runtime.events().len(), 2);

        let conflict = runtime
            .perform_action_with_idempotency_key(
                "addSong",
                json!({"value":"稻香"}),
                2_200,
                Some("enqueue-1"),
            )
            .unwrap();
        assert!(!conflict.ok);
        assert_eq!(conflict.body["error"], "idempotency-conflict");
        assert_eq!(runtime.state().queue.len(), 1);

        let conflict_action = runtime
            .perform_action_with_idempotency_key(
                "addBlindbox",
                add_args.clone(),
                2_200,
                Some("enqueue-1"),
            )
            .unwrap();
        assert!(!conflict_action.ok);
        assert_eq!(conflict_action.body["error"], "idempotency-conflict");

        let started = runtime
            .perform_action_with_idempotency_key("F1", json!({}), 3_000, Some("start-1"))
            .unwrap();
        assert!(started.ok);
        assert_eq!(started.body["events"].as_array().unwrap().len(), 2);
        assert_eq!(runtime.state().status, Status::Singing);
        assert_eq!(runtime.state().song.started_at, Some(3_000));
        let events_after_start = runtime.events().len();

        let duplicate_start = runtime
            .perform_action_with_idempotency_key("F1", json!({}), 3_100, Some("start-1"))
            .unwrap();
        assert!(duplicate_start.ok);
        assert_eq!(duplicate_start.body, started.body);
        assert_eq!(runtime.state().status, Status::Singing);
        assert_eq!(runtime.state().song.started_at, Some(3_000));
        assert_eq!(runtime.events().len(), events_after_start);

        let encoded = serde_json::to_string(runtime.events()).unwrap();
        let decoded: Vec<StoredEvent> = serde_json::from_str(&encoded).unwrap();
        let mut restarted = CoreRuntime::from_parts(
            json!({"autoApproveLevel":5}),
            json!({}),
            SongLibrary::default(),
            decoded,
            runtime.session_id().to_string(),
            None,
            Box::new(SequenceRandom::new(vec![0, 0, 0, 0])),
            None,
        );
        assert_eq!(restarted.state().status, Status::Singing);
        assert_eq!(restarted.state().song.started_at, Some(3_000));
        assert_eq!(restarted.view(4_000)["playback"]["confirmed"], true);

        let duplicate_after_restart = restarted
            .perform_action_with_idempotency_key(
                "addSong",
                add_args.clone(),
                3_200,
                Some("enqueue-1"),
            )
            .unwrap();
        assert!(duplicate_after_restart.ok);
        assert_eq!(duplicate_after_restart.body, first.body);
        assert_eq!(restarted.state().queue.len(), 1);
        assert_eq!(restarted.events().len(), events_after_start);

        let duplicate_start_after_restart = restarted
            .perform_action_with_idempotency_key("F1", json!({}), 3_300, Some("start-1"))
            .unwrap();
        assert!(duplicate_start_after_restart.ok);
        assert_eq!(duplicate_start_after_restart.body, started.body);
        assert_eq!(restarted.state().status, Status::Singing);
        assert_eq!(restarted.events().len(), events_after_start);

        let expired_at = 3_000 + IDEMPOTENCY_TTL_MS;
        let replayed = restarted
            .perform_action_with_idempotency_key("addSong", add_args, expired_at, Some("enqueue-1"))
            .unwrap();
        assert!(replayed.ok);
        assert_eq!(restarted.state().queue.len(), 2);
        assert!(restarted.events().len() > events_after_start);
        assert_ne!(replayed.body, first.body);
    }

    #[test]
    fn idempotency_key_inside_args_is_stripped_before_fingerprinting() {
        let mut runtime = make_runtime();
        let first = runtime
            .perform_action(
                "addSong",
                json!({"value":"晴天","idempotencyKey":"args-key"}),
                2_000,
            )
            .unwrap();
        assert!(first.ok);
        assert!(first.body["events"][0]["p"].get("idempotencyKey").is_none());
        let duplicate = runtime
            .perform_action(
                "addSong",
                json!({"idempotencyKey":"args-key","value":"晴天"}),
                2_100,
            )
            .unwrap();
        assert!(duplicate.ok);
        assert_eq!(duplicate.body, first.body);
        assert_eq!(runtime.state().queue.len(), 1);
        assert_eq!(runtime.events().len(), 2);
    }

    #[test]
    fn restart_replay_preserves_live_singing_queue_suspended_pending_and_timers() {
        let mut runtime = make_runtime();
        runtime
            .perform_action("startStream", json!({}), 2_000)
            .unwrap();
        runtime
            .perform_action("addSong", json!({"value":"甲"}), 3_000)
            .unwrap();
        runtime
            .perform_action("addSong", json!({"value":"乙"}), 3_100)
            .unwrap();
        runtime
            .perform_action("addSong", json!({"value":"丙"}), 3_200)
            .unwrap();
        let request = DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 丁".into(),
            source: "dyhub".into(),
            ..Default::default()
        };
        runtime.ingest_danmaku("dyhub", &request, 4_000).unwrap();
        runtime.perform_action("F1", json!({}), 5_000).unwrap();
        runtime.perform_action("F2", json!({}), 8_000).unwrap();
        let current_id = runtime.state().current.as_ref().unwrap().item_id.clone();
        let suspended_id = runtime.state().queue[1].item_id.clone();
        runtime
            .perform_action("suspendItem", json!({"itemId": suspended_id}), 9_000)
            .unwrap();
        assert_eq!(runtime.state().status, Status::Break);
        assert_eq!(runtime.state().pending.len(), 1);
        assert_eq!(runtime.state().suspended.len(), 1);

        let encoded = serde_json::to_string(runtime.events()).unwrap();
        let decoded: Vec<StoredEvent> = serde_json::from_str(&encoded).unwrap();
        let restarted = CoreRuntime::from_parts(
            json!({"autoApproveLevel":5}),
            json!({}),
            SongLibrary::default(),
            decoded,
            runtime.session_id().to_string(),
            None,
            Box::new(SequenceRandom::new(vec![0, 0, 0, 0])),
            None,
        );

        assert_eq!(
            serde_json::to_value(restarted.state()).unwrap(),
            serde_json::to_value(runtime.state()).unwrap()
        );
        for now in [12_000, 20_000] {
            let before = runtime.view(now);
            let after = restarted.view(now);
            assert_eq!(after["state"], before["state"], "now={now}");
            assert_eq!(after["timers"], before["timers"], "now={now}");
            assert_eq!(after["playback"], before["playback"], "now={now}");
            assert_eq!(after["workflow"], before["workflow"], "now={now}");
        }
        let state = restarted.state();
        assert_eq!(state.status, Status::Break);
        assert_eq!(state.current.as_ref().unwrap().item_id, current_id);
        assert_eq!(state.song.started_at, Some(5_000));
        assert_eq!(state.song.pause_start, Some(8_000));
        assert_eq!(state.queue.len(), 2);
        assert_eq!(state.suspended[0].item_id, suspended_id);
        assert_eq!(state.pending.len(), 1);
        let view = restarted.view(20_000);
        assert_eq!(view["timers"]["songMs"], 3_000);
        assert_eq!(view["timers"]["breakMs"], 12_000);
        assert_eq!(view["playback"]["confirmed"], true);
        assert_eq!(view["playback"]["state"], "break");
        assert_eq!(view["playback"]["itemId"], current_id);
        assert_eq!(view["playback"]["startedAt"], 5_000);

        let mut restarted = restarted;
        restarted.perform_action("F2", json!({}), 21_000).unwrap();
        let resumed = restarted.state();
        assert_eq!(resumed.status, Status::Singing);
        assert_eq!(resumed.song.pause_start, None);
        assert_eq!(resumed.song.paused_acc, 13_000);
        let view = restarted.view(25_000);
        assert_eq!(view["timers"]["songMs"], 7_000);
        assert_eq!(view["timers"]["totalMs"], 7_000);
        assert_eq!(view["playback"]["confirmed"], true);
        assert_eq!(view["playback"]["state"], "singing");
    }

    #[derive(Default)]
    struct FailingPersistence {
        fail_append: bool,
    }

    impl RuntimePersistence for FailingPersistence {
        fn append_events(
            &mut self,
            _session_id: &str,
            _events: &[StoredEvent],
        ) -> Result<(), String> {
            if self.fail_append {
                Err("disk full".to_string())
            } else {
                Ok(())
            }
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
            Ok(())
        }
    }

    #[test]
    fn failed_persistence_leaves_events_state_and_idempotency_unchanged() {
        let mut runtime = runtime_with_persistence(FailingPersistence { fail_append: true });
        let events_before = runtime.events().len();
        let result = runtime.perform_action_with_idempotency_key(
            "addSong",
            json!({"value":"晴天"}),
            2_000,
            Some("enqueue-1"),
        );
        assert!(result.is_err());
        assert_eq!(runtime.events().len(), events_before);
        assert!(runtime.state().queue.is_empty());

        runtime.set_persistence(Box::new(CountingPersistence::default()));
        let retried = runtime
            .perform_action_with_idempotency_key(
                "addSong",
                json!({"value":"晴天"}),
                2_100,
                Some("enqueue-1"),
            )
            .unwrap();
        assert!(retried.ok);
        assert_eq!(runtime.state().queue.len(), 1);
        assert_eq!(runtime.events().len(), events_before + 1);
    }

    #[test]
    fn restored_sessions_do_not_inherit_idempotency_keys() {
        let old_events = vec![
            StoredEvent {
                seq: 1,
                t: 500,
                kind: "session_new".into(),
                p: json!({"sessionId":"old","startedAt":500}),
            },
            StoredEvent {
                seq: 2,
                t: 600,
                kind: "queue_add".into(),
                p: json!({"itemId":"q_2","kind":"song","value":"旧歌"}),
            },
        ];
        let persistence = CountingPersistence {
            sessions: vec![StoredSession {
                session_id: "old".into(),
                created_at: 500,
                started_at: None,
                ended_at: None,
                status: "archived".into(),
                archived_at: Some(700),
                restored_from: None,
                events: old_events,
            }],
            ..Default::default()
        };
        let mut runtime = runtime_with_persistence(persistence);
        let first = runtime
            .perform_action_with_idempotency_key(
                "addSong",
                json!({"value":"晴天"}),
                2_000,
                Some("same-key"),
            )
            .unwrap();
        assert!(first.ok);
        let restored = runtime.restore_session_from("old", 3_000).unwrap();
        assert_ne!(restored, "s1");
        let second = runtime
            .perform_action_with_idempotency_key(
                "addSong",
                json!({"value":"晴天"}),
                3_100,
                Some("same-key"),
            )
            .unwrap();
        assert!(second.ok);
        assert_ne!(second.body, first.body);
        assert_eq!(runtime.state().queue.len(), 2);
    }
}
