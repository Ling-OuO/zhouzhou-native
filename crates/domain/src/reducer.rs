use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{
    blindbox::{DrawOutcome, RandomSource},
    js,
    state::{
        Badge, BreakState, Item, ItemKind, Request, Reveal, SongLibrary, SongTimer, State, Status,
        Sung,
    },
};

pub const UNDOABLE: &[&str] = &[
    "request_in",
    "request_auto",
    "request_approve",
    "request_reject",
    "queue_add",
    "queue_remove",
    "queue_clear",
    "queue_move",
    "queue_rename",
    "queue_suspend",
    "queue_resume",
    "song_start",
    "song_finish",
    "song_skip",
    "song_resing",
    "blindbox_draw",
    "settings_update",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct StoredEvent {
    pub seq: i64,
    pub t: i64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub p: Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PendingEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub p: Value,
}

impl PendingEvent {
    fn new(kind: &str, p: Value) -> Self {
        Self {
            kind: kind.to_string(),
            p,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timers {
    pub break_ms: i64,
    pub is_empty: bool,
    pub song_ms: i64,
    pub total_ms: i64,
    pub wall_ms: i64,
}

pub type DrawFn<'a> = dyn Fn(&str, &[String], &SongLibrary) -> DrawOutcome + 'a;

pub struct ActionContext<'a> {
    pub events: &'a [StoredEvent],
    pub library: Option<&'a SongLibrary>,
    pub draw: Option<&'a DrawFn<'a>>,
}

impl<'a> ActionContext<'a> {
    pub fn new(events: &'a [StoredEvent]) -> Self {
        Self {
            events,
            library: None,
            draw: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionOutcome {
    Ok { events: Vec<PendingEvent> },
    Err { error: String, name: Option<String> },
}

impl ActionOutcome {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object().and_then(|object| object.get(key))
}

fn nullable_number(value: Option<&Value>, fallback: i64) -> i64 {
    match value {
        None | Some(Value::Null) => fallback,
        Some(value) => js::number(Some(value)) as i64,
    }
}

fn nullable_string(value: Option<&Value>) -> Option<String> {
    match value {
        None | Some(Value::Null) => None,
        Some(value) => Some(js::string(Some(value))),
    }
}

fn normalized_song_id(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|song_id| !song_id.is_empty())
        .map(str::to_string)
}

fn parse_badge(value: Option<&Value>) -> Option<Badge> {
    let object = value?.as_object()?;
    let level = object.get("level")?.as_f64()?;
    Some(Badge {
        name: object
            .get("name")
            .map(|name| js::string(Some(name)))
            .unwrap_or_default(),
        level,
    })
}

fn song_ms_at(state: &State, now: i64) -> i64 {
    let Some(started_at) = state.song.started_at else {
        return 0;
    };
    let end = state.song.pause_start.unwrap_or(now);
    (end - started_at - state.song.paused_acc).max(0)
}

fn make_item(
    item_id: String,
    kind: ItemKind,
    value: String,
    nick: Option<String>,
    source: &str,
    at: i64,
    song_id: Option<String>,
) -> Item {
    let title = if kind == ItemKind::Song {
        value.clone()
    } else {
        String::new()
    };
    Item {
        item_id,
        kind,
        value,
        title,
        nick,
        source: source.to_string(),
        at,
        song_id,
        suspended_at: None,
    }
}

fn approve(
    state: &mut State,
    request_id: &str,
    item_id: String,
    t: i64,
    song_id: Option<String>,
) -> bool {
    let Some(index) = state
        .pending
        .iter()
        .position(|request| request.request_id == request_id)
    else {
        return false;
    };
    let request = state.pending.remove(index);
    state.queue.push(make_item(
        item_id,
        request.kind,
        request.value,
        request.nick,
        "danmaku",
        t,
        song_id,
    ));
    state.n += 1;
    state.sync_current();
    true
}

fn return_to_pool(state: &mut State, item: &Item) {
    if let Some(song_id) = &item.song_id {
        if !song_id.is_empty() {
            state.pool.drawn.retain(|drawn| drawn != song_id);
        }
    }
}

fn parse_request_payload(event: &StoredEvent, auto: bool) -> Request {
    let p = &event.p;
    let kind = if field(p, "kind").and_then(Value::as_str) == Some("blindbox") {
        ItemKind::Blindbox
    } else {
        ItemKind::Song
    };
    Request {
        request_id: js::string(field(p, "requestId")),
        nick: nullable_string(field(p, "nick")),
        badge: parse_badge(field(p, "badge")),
        kind,
        value: js::string(field(p, "value")),
        source: js::string(field(p, "source")),
        ts: nullable_number(field(p, "ts"), 0),
        full: if auto {
            false
        } else {
            js::truthy(field(p, "full"))
        },
        at: event.t,
        dup: if auto {
            None
        } else {
            js::truthy(field(p, "dup")).then_some(true)
        },
    }
}

fn start_song(state: &mut State, t: i64) {
    state.status = Status::Singing;
    state.x += 1;
    state.song = SongTimer {
        started_at: Some(t),
        ..SongTimer::default()
    };
}

fn playback_confirmed(state: &State) -> bool {
    state.status == Status::Singing && state.current.is_some() && state.song.started_at.is_some()
}

fn event_targets_current(state: &State, p: &Value) -> bool {
    match field(p, "itemId") {
        None | Some(Value::Null) => true,
        Some(Value::String(item_id)) if item_id.is_empty() => true,
        Some(Value::String(item_id)) => state
            .current
            .as_ref()
            .is_some_and(|current| current.item_id == *item_id),
        Some(_) => false,
    }
}

fn advance_queue(state: &mut State, event: &StoredEvent) {
    if !state.queue.is_empty() {
        state.queue.remove(0);
    }
    let next_id = event.p.get("nextItemId").and_then(Value::as_str);
    if state
        .queue
        .first()
        .is_some_and(|item| Some(item.item_id.as_str()) == next_id)
    {
        start_song(state, event.t);
    } else {
        state.status = Status::Idle;
        state.song = SongTimer::default();
    }
}

/// Applies one event, including any automatic transition covered by the same undo.
pub fn apply_event(state: &mut State, event: &StoredEvent) {
    let t = event.t;
    let p = &event.p;
    match event.kind.as_str() {
        "session_new" => {
            if let Some(session_id) = nullable_string(field(p, "sessionId")) {
                state.session_id = Some(session_id);
            }
            state.started_at = None;
            state.ended_at = None;
        }
        "overlay_hidden" => {
            state.hidden = js::truthy(field(p, "hidden"));
        }
        "session_start" => {
            if state.started_at.unwrap_or(0) == 0 {
                state.started_at = Some(nullable_number(field(p, "at"), t));
            }
            state.ended_at = None;
            state.locked = false;
        }
        "session_end" => {
            if state.started_at.unwrap_or(0) != 0 && state.ended_at.unwrap_or(0) == 0 {
                state.ended_at = Some(nullable_number(field(p, "at"), t));
            }
        }
        "request_in" => {
            state.pending.push(parse_request_payload(event, false));
        }
        "request_auto" => {
            state.pending.push(parse_request_payload(event, true));
            let request_id = js::string(field(p, "requestId"));
            approve(
                state,
                &request_id,
                format!("q_{}", event.seq),
                t,
                normalized_song_id(field(p, "songId")),
            );
        }
        "request_approve" => {
            let request_id = js::string(field(p, "requestId"));
            approve(
                state,
                &request_id,
                format!("q_{}", event.seq),
                t,
                normalized_song_id(field(p, "songId")),
            );
        }
        "request_reject" => {
            let request_id = field(p, "requestId").map(|value| js::string(Some(value)));
            state
                .pending
                .retain(|request| Some(&request.request_id) != request_id.as_ref());
        }
        "queue_add" => {
            let item_id = if js::truthy(field(p, "itemId")) {
                js::string(field(p, "itemId"))
            } else {
                format!("q_{}", event.seq)
            };
            let kind = if field(p, "kind").and_then(Value::as_str) == Some("blindbox") {
                ItemKind::Blindbox
            } else {
                ItemKind::Song
            };
            let value = js::string(field(p, "value")).trim().to_string();
            let song_id = normalized_song_id(field(p, "songId"));
            state.queue.push(make_item(
                item_id,
                kind,
                value,
                nullable_string(field(p, "nick")),
                "manual",
                t,
                song_id,
            ));
            state.n += 1;
        }
        "queue_rename" => {
            let item_id = js::string(field(p, "itemId"));
            if let Some(item) = state
                .queue
                .iter_mut()
                .chain(state.suspended.iter_mut())
                .find(|item| item.item_id == item_id)
            {
                // Preserve stored titles on replay. Validation happens at submission.
                item.title = js::string(field(p, "title"));
                if item.kind == ItemKind::Song {
                    item.value = item.title.clone();
                }
            }
        }
        "queue_remove" => {
            let item_id = js::string(field(p, "itemId"));
            let was_current = state
                .current
                .as_ref()
                .is_some_and(|current| current.item_id == item_id);
            let before = state.queue.len();
            state.queue.retain(|item| item.item_id != item_id);
            let before_suspended = state.suspended.len();
            state.suspended.retain(|item| item.item_id != item_id);
            let removed_from_queue = state.queue.len() < before;
            let removed_from_suspended = state.suspended.len() < before_suspended;
            if removed_from_queue || removed_from_suspended {
                state.n = (state.n - 1).max(0);
            }
            if removed_from_queue && was_current {
                if state.song.started_at.is_some() {
                    state.total.acc += song_ms_at(state, t);
                }
                if state.status == Status::Break {
                    state.break_state.resume_to = Status::Idle;
                } else {
                    state.status = Status::Idle;
                }
                state.song = SongTimer::default();
            }
        }
        "queue_clear" => {
            state.n = (state.n - state.queue.len() as i64 - state.suspended.len() as i64).max(0);
            for item in std::mem::take(&mut state.queue) {
                return_to_pool(state, &item);
            }
            for item in std::mem::take(&mut state.suspended) {
                return_to_pool(state, &item);
            }
            if state.status == Status::Singing {
                state.x = (state.x - 1).max(0);
            }
            state.status = Status::Idle;
            state.song = SongTimer::default();
            state.reveal = None;
        }
        "queue_suspend" => {
            let item_id = js::string(field(p, "itemId"));
            if let Some(index) = state.queue.iter().position(|item| item.item_id == item_id) {
                let was_current = index == 0;
                let mut item = state.queue.remove(index);
                if was_current {
                    if state.song.started_at.is_some() {
                        state.total.acc += song_ms_at(state, t);
                    }
                    if state.status == Status::Break {
                        state.break_state.resume_to = Status::Idle;
                    } else {
                        state.status = Status::Idle;
                    }
                    state.song = SongTimer::default();
                }
                item.suspended_at = Some(t);
                state.suspended.push(item);
            }
        }
        "queue_resume" => {
            let item_id = js::string(field(p, "itemId"));
            if let Some(index) = state
                .suspended
                .iter()
                .position(|item| item.item_id == item_id)
            {
                let mut item = state.suspended.remove(index);
                item.suspended_at = None;
                state.queue.push(item);
            }
        }
        "queue_move" => {
            let item_id = js::string(field(p, "itemId"));
            if let Some(index) = state.queue.iter().position(|item| item.item_id == item_id) {
                let item = state.queue.remove(index);
                let number = js::number(field(p, "toIndex"));
                let raw = if number.is_finite() && number != 0.0 {
                    number.trunc() as i64
                } else {
                    0
                };
                let target = raw.clamp(0, state.queue.len() as i64) as usize;
                state.queue.insert(target, item);
            }
        }
        "queue_bind_song" => {
            let item_id = js::string(field(p, "itemId"));
            if let Some(song_id) = normalized_song_id(field(p, "songId")) {
                if let Some(item) = state
                    .queue
                    .iter_mut()
                    .chain(state.suspended.iter_mut())
                    .find(|item| item.item_id == item_id)
                {
                    item.song_id = Some(song_id);
                }
            }
        }
        "song_start" => {
            if state.status != Status::Break
                && state.status != Status::Singing
                && state.current.is_some()
                && event_targets_current(state, p)
            {
                start_song(state, t);
            }
        }
        "song_finish" => {
            if playback_confirmed(state) && event_targets_current(state, p) {
                if let Some(current) = state.current.clone() {
                    let ms = song_ms_at(state, t);
                    state.sung.push(Sung {
                        item_id: current.item_id,
                        song_id: current.song_id,
                        title: current.title,
                        nick: current.nick,
                        started_at: state.song.started_at,
                        ms,
                    });
                    state.total.acc += ms;
                    advance_queue(state, event);
                }
            }
        }
        "song_skip" => {
            let skip_allowed = state.status == Status::Idle
                || (state.status == Status::Singing && playback_confirmed(state));
            if skip_allowed && event_targets_current(state, p) {
                if let Some(current) = state.current.clone() {
                    if state.status == Status::Singing && p.get("nextItemId").is_some() {
                        state.x = (state.x - 1).max(0);
                    }
                    return_to_pool(state, &current);
                    state.n = (state.n - 1).max(0);
                    advance_queue(state, event);
                }
            }
        }
        "song_resing" => {
            if playback_confirmed(state) && event_targets_current(state, p) {
                if let Some(current) = state.current.clone() {
                    state.total.acc += song_ms_at(state, t);
                    return_to_pool(state, &current);
                    state.song = SongTimer {
                        started_at: Some(t),
                        paused_acc: 0,
                        pause_start: None,
                    };
                    state.status = Status::Singing;
                }
            }
        }
        "blindbox_draw" => {
            let title = js::string(field(p, "title"));
            let song_id = normalized_song_id(field(p, "songId"));
            if state.current.is_some() {
                if let Some(current) = state.queue.first_mut() {
                    current.title = title.clone();
                    current.song_id = song_id.clone();
                }
            }
            if let Some(song_id) = &song_id {
                if !song_id.is_empty() && !state.pool.drawn.contains(song_id) {
                    state.pool.drawn.push(song_id.clone());
                }
            }
            let roll = field(p, "roll")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            state.reveal = Some(Reveal {
                title,
                tag: js::string(field(p, "tag")),
                at: t,
                roll,
            });
        }
        "break_start" => {
            state.break_state = BreakState {
                started_at: Some(t),
                resume_to: if state.status == Status::Singing {
                    Status::Singing
                } else {
                    Status::Idle
                },
            };
            state.song.pause_start = Some(t);
            state.status = Status::Break;
        }
        "break_end" => {
            if let Some(pause_start) = state.song.pause_start {
                state.song.paused_acc += t - pause_start;
                state.song.pause_start = None;
            }
            state.status = state.break_state.resume_to;
            state.break_state.started_at = None;
        }
        "settings_update" => {
            if let (Some(target), Some(patch)) = (
                state.settings.as_object_mut(),
                field(p, "patch").and_then(Value::as_object),
            ) {
                for (key, value) in patch {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
        "playback_position" | "playback_seek" => {
            crate::playback::apply_event(state, event);
        }
        _ => {}
    }
    state.sync_current();
    state.sync_playback_position();
}

pub fn fold(events: &[StoredEvent], settings: Value, _library: Option<&SongLibrary>) -> State {
    let mut undone = Vec::new();
    let mut undone_set = HashSet::new();
    for event in events {
        if event.kind == "undo" {
            if let Some(target) = field(&event.p, "targetSeq").and_then(Value::as_i64) {
                if undone_set.insert(target) {
                    undone.push(target);
                }
            }
        }
    }
    let mut state = State::initial(settings);
    for event in events {
        if event.seq > state.last_seq {
            state.last_seq = event.seq;
        }
        if undone_set.contains(&event.seq) {
            if event.kind == "request_auto" {
                let mut converted = event.clone();
                converted.kind = "request_in".to_string();
                apply_event(&mut state, &converted);
            }
            continue;
        }
        apply_event(&mut state, event);
    }
    state.undone = undone;
    state
}

pub fn derive_timers(state: &State, now: i64) -> Timers {
    let now = if state
        .ended_at
        .is_some_and(|ended| ended != 0 && now > ended)
    {
        state.ended_at.unwrap()
    } else {
        now
    };
    let song_ms = song_ms_at(state, now);
    let singing_now = state.status == Status::Singing;
    let frozen_singing =
        state.status == Status::Break && state.break_state.resume_to == Status::Singing;
    let active_singing = singing_now || frozen_singing;
    Timers {
        song_ms: if active_singing { song_ms } else { 0 },
        total_ms: state.total.acc + if active_singing { song_ms } else { 0 },
        wall_ms: state
            .started_at
            .filter(|started| *started != 0)
            .map(|started| (now - started).max(0))
            .unwrap_or(0),
        break_ms: state
            .break_state
            .started_at
            .filter(|started| *started != 0)
            .map(|started| (now - started).max(0))
            .unwrap_or(0),
        is_empty: state.status == Status::Idle && state.queue.is_empty(),
    }
}

fn err(error: &str) -> ActionOutcome {
    ActionOutcome::Err {
        error: error.to_string(),
        name: None,
    }
}

fn ok(events: Vec<PendingEvent>) -> ActionOutcome {
    ActionOutcome::Ok { events }
}

fn action_event(kind: &str) -> ActionOutcome {
    ok(vec![PendingEvent::new(kind, json!({}))])
}

fn request_id_field(args: &Value) -> Option<&str> {
    args.get("requestId").and_then(Value::as_str)
}

fn truthy_request_id(args: &Value) -> bool {
    js::truthy(args.get("requestId"))
}

fn find_request<'a>(state: &'a State, args: &Value) -> Option<&'a Request> {
    if truthy_request_id(args) {
        let request_id = request_id_field(args)?;
        state
            .pending
            .iter()
            .find(|request| request.request_id == request_id)
    } else {
        state.pending.first()
    }
}

fn request_song_id(events: &[StoredEvent], request_id: &str) -> Option<String> {
    events
        .iter()
        .rev()
        .find(|event| {
            event.kind == "request_in" && js::string(field(&event.p, "requestId")) == request_id
        })
        .and_then(|event| normalized_song_id(field(&event.p, "songId")))
}

fn unique_library_song_id(library: Option<&SongLibrary>, title: &str) -> Option<String> {
    let library = library?;
    let normalized = crate::stats::normalize_song_title(title);
    if normalized.is_empty() {
        return None;
    }
    let mut matches = library.songs.iter().filter(|song| {
        crate::stats::normalize_song_title(&song.title) == normalized
            || song
                .aliases()
                .any(|alias| crate::stats::normalize_song_title(alias) == normalized)
    });
    let song = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let song_id = song.id.trim();
    (!song_id.is_empty()).then(|| song_id.to_string())
}

/// The console preview and F4 must use the same event, including consecutive undo limits.
pub fn undo_target<'a>(state: &State, events: &'a [StoredEvent]) -> Option<&'a StoredEvent> {
    if state.status == Status::Break {
        return None;
    }
    let mut history = events.iter().rev().peekable();
    let mut trailing_undos = 0usize;
    while history.next_if(|event| event.kind == "undo").is_some() {
        trailing_undos += 1;
    }
    let configured = match state.settings.get("undoLevels") {
        None | Some(Value::Null) => 1.0,
        value => js::number(value),
    };
    if trailing_undos as f64 >= configured {
        return None;
    }
    history
        .take_while(|event| event.kind != "undo")
        .find(|event| UNDOABLE.contains(&event.kind.as_str()) && !state.undone.contains(&event.seq))
}

pub fn apply_action(
    state: &State,
    name: &str,
    args: &Value,
    context: &ActionContext<'_>,
) -> ActionOutcome {
    match name {
        "renameItem" => {
            let value = js::string(args.get("title")).trim().to_string();
            if let Err(code) = crate::song_title::validate(&value) {
                return err(code);
            }
            let item_id = args.get("itemId").and_then(Value::as_str).unwrap_or("");
            if !state
                .queue
                .iter()
                .chain(state.suspended.iter())
                .any(|item| item.item_id == item_id)
            {
                return err("not-found");
            }
            ok(vec![PendingEvent::new(
                "queue_rename",
                json!({"itemId": item_id, "title": value}),
            )])
        }
        "toggleHidden" => ok(vec![PendingEvent::new(
            "overlay_hidden",
            json!({"hidden": !state.hidden}),
        )]),
        "startStream" => action_event("session_start"),
        "endStream" => {
            if state.started_at.unwrap_or(0) == 0 || state.ended_at.unwrap_or(0) != 0 {
                err("not-live")
            } else {
                action_event("session_end")
            }
        }
        "consoleSkip" if state.status == Status::Singing => {
            let Some(current) = &state.current else {
                return err("queue-empty");
            };
            // Null marks a live skip without starting another performance.
            ok(vec![PendingEvent::new(
                "song_skip",
                json!({"itemId": current.item_id, "nextItemId": null}),
            )])
        }
        "consoleClear" => {
            if state.status == Status::Break {
                return err("break");
            }
            if state.queue.is_empty() && state.suspended.is_empty() {
                return err("queue-empty");
            }
            let ids: Vec<_> = state
                .queue
                .iter()
                .chain(state.suspended.iter())
                .map(|item| &item.item_id)
                .collect();
            ok(vec![PendingEvent::new(
                "queue_clear",
                json!({"itemIds": ids}),
            )])
        }
        "suspendItem" => {
            let item_id = args.get("itemId").and_then(Value::as_str).unwrap_or("");
            if !state.queue.iter().any(|item| item.item_id == item_id) {
                return err("not-found");
            }
            ok(vec![PendingEvent::new(
                "queue_suspend",
                json!({"itemId": item_id}),
            )])
        }
        "resumeItem" => {
            let item_id = args.get("itemId").and_then(Value::as_str).unwrap_or("");
            if !state.suspended.iter().any(|item| item.item_id == item_id) {
                return err("not-found");
            }
            ok(vec![PendingEvent::new(
                "queue_resume",
                json!({"itemId": item_id}),
            )])
        }
        "F1" | "consoleNext" => {
            if state.status == Status::Break {
                return err("break");
            }
            if state.status == Status::Singing {
                let mut payload = Map::new();
                if let Some(current) = &state.current {
                    payload.insert("itemId".to_string(), Value::String(current.item_id.clone()));
                }
                return ok(vec![PendingEvent::new(
                    "song_finish",
                    Value::Object(payload),
                )]);
            }
            let Some(current) = &state.current else {
                return err("queue-empty");
            };
            if name == "consoleNext"
                && current.kind == ItemKind::Blindbox
                && current.song_id.is_none()
            {
                return err("draw-first");
            }
            let mut events = Vec::new();
            if state.started_at.unwrap_or(0) == 0 || state.ended_at.unwrap_or(0) != 0 {
                events.push(PendingEvent::new("session_start", json!({})));
            }
            events.push(PendingEvent::new(
                "song_start",
                json!({"itemId": current.item_id}),
            ));
            ok(events)
        }
        "F2" => action_event(if state.status == Status::Break {
            "break_end"
        } else {
            "break_start"
        }),
        "F3" => {
            if state.status != Status::Idle {
                return err("not-idle");
            }
            let Some(current) = &state.current else {
                return err("not-blindbox");
            };
            if current.kind != ItemKind::Blindbox {
                return err("not-blindbox");
            }
            if current.song_id.is_some() {
                return err("already-drawn");
            }
            let empty_library = SongLibrary::default();
            let library = context.library.unwrap_or(&empty_library);
            let outcome = context
                .draw
                .map(|draw| draw(&current.value, &state.pool.drawn, library))
                .unwrap_or(DrawOutcome::Err {
                    reason: "no-match".to_string(),
                });
            match outcome {
                DrawOutcome::Ok { song, roll } => ok(vec![PendingEvent::new(
                    "blindbox_draw",
                    json!({
                        "itemId": current.item_id,
                        "tag": current.value,
                        "songId": song.id,
                        "title": crate::song_title::clip(&song.title),
                        "roll": roll
                    }),
                )]),
                DrawOutcome::Err { reason } => err(if reason.is_empty() {
                    "no-match"
                } else {
                    &reason
                }),
            }
        }
        "F4" => {
            if state.status == Status::Break {
                return err("break");
            }
            let Some(event) = undo_target(state, context.events) else {
                return err("nothing-to-undo");
            };
            ok(vec![PendingEvent::new(
                "undo",
                json!({"targetSeq": event.seq}),
            )])
        }
        "F5" | "consoleSkip" => {
            if state.status == Status::Singing {
                let mut payload = Map::new();
                if let Some(current) = &state.current {
                    payload.insert("itemId".to_string(), Value::String(current.item_id.clone()));
                }
                ok(vec![PendingEvent::new(
                    "song_resing",
                    Value::Object(payload),
                )])
            } else if state.status == Status::Idle && state.current.is_some() {
                let current = state.current.as_ref().unwrap();
                ok(vec![PendingEvent::new(
                    "song_skip",
                    json!({"itemId": current.item_id}),
                )])
            } else {
                err(if state.status == Status::Break {
                    "break"
                } else {
                    "queue-empty"
                })
            }
        }
        "F6" | "approve" => {
            let Some(request) = find_request(state, args) else {
                return err("no-pending");
            };
            let mut payload = Map::new();
            payload.insert(
                "requestId".to_string(),
                Value::String(request.request_id.clone()),
            );
            if let Some(song_id) = request_song_id(context.events, &request.request_id) {
                payload.insert("songId".to_string(), Value::String(song_id));
            }
            ok(vec![PendingEvent::new(
                "request_approve",
                Value::Object(payload),
            )])
        }
        "F7" | "reject" => {
            let Some(request) = find_request(state, args) else {
                return err("no-pending");
            };
            ok(vec![PendingEvent::new(
                "request_reject",
                json!({"requestId": request.request_id}),
            )])
        }
        "addSong" | "addBlindbox" => {
            let value = js::string(args.get("value")).trim().to_string();
            if name == "addSong" {
                if let Err(code) = crate::song_title::validate(&value) {
                    return err(code);
                }
            } else if value.is_empty() {
                return err("empty");
            }
            let mut payload = Map::new();
            payload.insert(
                "kind".to_string(),
                Value::String(
                    if name == "addBlindbox" {
                        "blindbox"
                    } else {
                        "song"
                    }
                    .to_string(),
                ),
            );
            if name == "addSong" {
                if let Some(song_id) = unique_library_song_id(context.library, &value) {
                    payload.insert("songId".to_string(), Value::String(song_id));
                }
                payload.insert("value".to_string(), Value::String(value));
            } else {
                payload.insert(
                    "value".to_string(),
                    Value::String(js::slice_utf16(&value, 40)),
                );
            }
            ok(vec![PendingEvent::new("queue_add", Value::Object(payload))])
        }
        "removeItem" => {
            let mut payload = Map::new();
            if let Some(item_id) = args.get("itemId") {
                payload.insert("itemId".to_string(), item_id.clone());
            }
            ok(vec![PendingEvent::new(
                "queue_remove",
                Value::Object(payload),
            )])
        }
        "moveItem" => {
            let number = js::number(args.get("toIndex"));
            let target = if number.is_finite() && number != 0.0 {
                number.trunc() as i64
            } else {
                0
            };
            let mut payload = Map::new();
            if let Some(item_id) = args.get("itemId") {
                payload.insert("itemId".to_string(), item_id.clone());
            }
            payload.insert("toIndex".to_string(), json!(target));
            ok(vec![PendingEvent::new(
                "queue_move",
                Value::Object(payload),
            )])
        }
        "endSession" => action_event("session_end"),
        "updateSettings" => {
            let patch = match args.get("patch") {
                None | Some(Value::Null) | Some(Value::Bool(false)) => json!({}),
                Some(value) => value.clone(),
            };
            ok(vec![PendingEvent::new(
                "settings_update",
                json!({"patch": patch}),
            )])
        }
        _ => ActionOutcome::Err {
            error: "unknown-action".to_string(),
            name: Some(name.to_string()),
        },
    }
}

pub fn draw_from_random<R: RandomSource>(
    rng: &mut R,
) -> impl Fn(&str, &[String], &SongLibrary) -> DrawOutcome + '_ {
    let rng = std::cell::RefCell::new(rng);
    move |tag, drawn, library| {
        crate::blindbox::draw_with_rng(library, tag, drawn, &mut **rng.borrow_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Song;

    fn event(seq: i64, t: i64, kind: &str, p: Value) -> StoredEvent {
        StoredEvent {
            seq,
            t,
            kind: kind.to_string(),
            p,
        }
    }

    #[test]
    fn console_actions_restore_the_entire_performance_with_one_undo() {
        for (action, kind) in [
            ("consoleNext", "song_finish"),
            ("consoleSkip", "song_skip"),
            ("consoleClear", "queue_clear"),
        ] {
            let mut events = vec![
                event(1, 100, "session_start", json!({})),
                event(
                    2,
                    200,
                    "queue_add",
                    json!({"kind":"blindbox","value":"流行"}),
                ),
                event(3, 300, "blindbox_draw", json!({"songId":"s1","title":"A"})),
                event(4, 400, "queue_add", json!({"kind":"song","value":"B"})),
                event(5, 500, "request_in", json!({"requestId":"r1","value":"C"})),
                event(6, 600, "song_start", json!({"itemId":"q_2"})),
                event(7, 700, "break_start", json!({})),
                event(8, 800, "break_end", json!({})),
            ];
            let mut before = fold(&events, json!({}), None);
            let result = apply_action(&before, action, &json!({}), &ActionContext::new(&events));
            let ActionOutcome::Ok { events: pending } = result else {
                panic!("{action} failed");
            };
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].kind, kind);
            events.push(event(9, 1000, kind, pending[0].p.clone()));
            let after = fold(&events, json!({}), None);
            assert_eq!(after.pending, before.pending);
            if action == "consoleClear" {
                assert_eq!(pending[0].p["itemIds"], json!(["q_2", "q_4"]));
                assert!(derive_timers(&after, 1100).is_empty);
                assert!(after.current.is_none());
                assert_eq!((after.x, after.n), (0, 0));
            } else {
                assert_eq!(pending[0].p["itemId"], "q_2");
                assert!(pending[0].p["nextItemId"].is_null());
                assert_eq!(after.current.as_ref().unwrap().item_id, "q_4");
                assert_eq!(after.status, Status::Idle);
                assert_eq!(after.song, SongTimer::default());
                assert_eq!(derive_timers(&after, 61000).song_ms, 0);
                assert_eq!(derive_timers(&after, 61000).total_ms, after.total.acc);
                assert_eq!(after.x + 1, after.n);
            }
            if action == "consoleNext" {
                assert_eq!(after.sung.len(), 1);
                assert_eq!(after.sung[0].ms, 300);
                assert_eq!(after.total.acc, 300);
                assert_eq!(after.pool, before.pool);
            } else {
                assert!(after.sung.is_empty());
                assert_eq!(after.total.acc, 0);
                assert!(after.pool.drawn.is_empty());
            }

            let undo = apply_action(&after, "F4", &json!({}), &ActionContext::new(&events));
            let ActionOutcome::Ok { events: undo } = undo else {
                panic!("cannot undo {action}");
            };
            assert_eq!(
                undo,
                vec![PendingEvent::new("undo", json!({"targetSeq":9}))]
            );
            events.push(event(10, 1100, &undo[0].kind, undo[0].p.clone()));
            before.last_seq = 10;
            before.undone.push(9);
            assert_eq!(fold(&events, json!({}), None), before, "{action}");
        }
    }

    #[test]
    fn console_advance_stops_at_end_or_unopened_blindbox() {
        let mut events = vec![
            event(1, 100, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 200, "song_start", json!({"itemId":"q_1"})),
        ];
        for remaining in 0..=1 {
            if remaining == 1 {
                events.push(event(3, 300, "queue_add", json!({"kind":"blindbox"})));
            }
            for action in ["consoleNext", "consoleSkip"] {
                let mut state = fold(&events, json!({}), None);
                let result = apply_action(&state, action, &json!({}), &ActionContext::new(&events));
                let ActionOutcome::Ok { events: pending } = result else {
                    panic!("{action} failed");
                };
                apply_event(
                    &mut state,
                    &event(4, 400, &pending[0].kind, pending[0].p.clone()),
                );
                assert_eq!(state.queue.len(), remaining);
                assert_eq!(state.status, Status::Idle);
                assert_eq!(state.song, SongTimer::default());
            }
        }
    }

    #[test]
    fn request_auto_undo_returns_to_pending() {
        let events = vec![
            event(
                1,
                100,
                "request_auto",
                json!({
                    "requestId":"r1","nick":"小舟","badge":{"name":"粉丝团","level":6},
                    "kind":"song","value":"晴天","source":"dyhub","ts":99
                }),
            ),
            event(2, 200, "undo", json!({"targetSeq":1})),
        ];
        let state = fold(&events, json!({}), None);
        assert!(state.queue.is_empty());
        assert_eq!(state.pending.len(), 1);
        assert_eq!(state.pending[0].nick.as_deref(), Some("小舟"));
        assert_eq!(state.n, 0);
    }

    #[test]
    fn full_song_flow_tracks_timers_and_history() {
        let events = vec![
            event(1, 1_000, "session_start", json!({})),
            event(
                2,
                2_000,
                "queue_add",
                json!({"kind":"song","value":"晴天","nick":"主播"}),
            ),
            event(3, 3_000, "song_start", json!({"itemId":"q_2"})),
            event(4, 10_000, "break_start", json!({})),
            event(5, 15_000, "break_end", json!({})),
            event(6, 23_000, "song_finish", json!({"itemId":"q_2"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.sung.len(), 1);
        assert_eq!(state.sung[0].ms, 15_000);
        assert_eq!(state.total.acc, 15_000);
        let timers = derive_timers(&state, 30_000);
        assert_eq!(timers.wall_ms, 29_000);
        assert_eq!(timers.total_ms, 15_000);
        assert!(timers.is_empty);
    }

    #[test]
    fn end_session_keeps_pinned_original_unlock_quirk() {
        let events = vec![
            event(1, 1_000, "session_start", json!({})),
            event(2, 2_000, "session_end", json!({})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.ended_at, Some(2_000));
        assert!(!state.locked);
    }

    #[test]
    fn f1_auto_starts_stream_and_song() {
        let events = vec![event(
            1,
            100,
            "queue_add",
            json!({"kind":"song","value":"稻香"}),
        )];
        let state = fold(&events, json!({}), None);
        let outcome = apply_action(&state, "F1", &json!({}), &ActionContext::new(&events));
        let ActionOutcome::Ok { events: pending } = outcome else {
            panic!("expected success");
        };
        assert_eq!(pending[0].kind, "session_start");
        assert_eq!(pending[1].kind, "song_start");
    }

    #[test]
    fn undo_scans_only_before_previous_undo() {
        let events = vec![
            event(1, 1, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2, "undo", json!({"targetSeq":1})),
            event(3, 3, "queue_add", json!({"kind":"song","value":"B"})),
        ];
        let state = fold(&events, json!({"undoLevels":2}), None);
        let outcome = apply_action(&state, "F4", &json!({}), &ActionContext::new(&events));
        let ActionOutcome::Ok { events: pending } = outcome else {
            panic!("expected success");
        };
        assert_eq!(pending[0].p["targetSeq"], 3);
    }

    #[test]
    fn queue_suspend_moves_current_song_and_resets_timer() {
        let events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "song_start", json!({"itemId":"q_1"})),
            event(4, 10_000, "queue_suspend", json!({"itemId":"q_1"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.queue[0].item_id, "q_2");
        assert_eq!(state.suspended.len(), 1);
        assert_eq!(state.suspended[0].item_id, "q_1");
        assert_eq!(state.suspended[0].suspended_at, Some(10_000));
        assert_eq!(state.status, Status::Idle);
        assert_eq!(state.song, SongTimer::default());
        assert_eq!(state.total.acc, 7_000);
        assert_eq!(state.n, 2);
        assert_eq!(
            state.current.as_ref().map(|item| item.item_id.as_str()),
            Some("q_2")
        );

        let mut resumed = events.clone();
        resumed.push(event(5, 20_000, "queue_resume", json!({"itemId":"q_1"})));
        let state = fold(&resumed, json!({}), None);
        assert!(state.suspended.is_empty());
        assert_eq!(
            state
                .queue
                .iter()
                .map(|item| item.item_id.as_str())
                .collect::<Vec<_>>(),
            vec!["q_2", "q_1"]
        );
        assert_eq!(state.queue[1].suspended_at, None);
    }

    #[test]
    fn suspending_non_current_item_keeps_performance_running() {
        let events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "song_start", json!({"itemId":"q_1"})),
            event(4, 8_000, "queue_suspend", json!({"itemId":"q_2"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Singing);
        assert_eq!(state.song.started_at, Some(3_000));
        assert_eq!(state.total.acc, 0);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.suspended[0].item_id, "q_2");
        assert_eq!(state.suspended[0].suspended_at, Some(8_000));
    }

    #[test]
    fn suspending_current_song_during_break_resumes_to_idle() {
        let events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "song_start", json!({"itemId":"q_1"})),
            event(3, 5_000, "break_start", json!({})),
            event(4, 7_000, "queue_suspend", json!({"itemId":"q_1"})),
            event(5, 9_000, "break_end", json!({})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Idle);
        assert_eq!(state.total.acc, 3_000);
        assert_eq!(state.song, SongTimer::default());
        assert!(state.queue.is_empty());
        assert_eq!(state.suspended[0].item_id, "q_1");
    }

    #[test]
    fn suspended_items_support_remove_clear_rename_and_undo() {
        let base = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "queue_suspend", json!({"itemId":"q_1"})),
        ];
        let state = fold(&base, json!({}), None);
        let outcome = apply_action(
            &state,
            "renameItem",
            &json!({"itemId":"q_1","title":"新标题"}),
            &ActionContext::new(&base),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let outcome = apply_action(
            &state,
            "resumeItem",
            &json!({"itemId":"q_1"}),
            &ActionContext::new(&base),
        );
        let ActionOutcome::Ok { events: pending } = outcome else {
            panic!("resumeItem failed");
        };
        assert_eq!(pending[0].kind, "queue_resume");
        assert_eq!(pending[0].p["itemId"], "q_1");
        let outcome = apply_action(
            &state,
            "resumeItem",
            &json!({"itemId":"q_2"}),
            &ActionContext::new(&base),
        );
        assert!(!outcome.is_ok());

        let mut removed = base.clone();
        removed.push(event(4, 4_000, "queue_remove", json!({"itemId":"q_1"})));
        let state = fold(&removed, json!({}), None);
        assert!(state.suspended.is_empty());
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.n, 1);

        let state = fold(&base, json!({}), None);
        let outcome = apply_action(
            &state,
            "consoleClear",
            &json!({}),
            &ActionContext::new(&base),
        );
        let ActionOutcome::Ok { events: pending } = outcome else {
            panic!("consoleClear failed");
        };
        assert_eq!(pending[0].kind, "queue_clear");
        assert_eq!(pending[0].p["itemIds"], json!(["q_2", "q_1"]));

        let mut undone = base.clone();
        undone.push(event(4, 4_000, "undo", json!({"targetSeq":3})));
        let state = fold(&undone, json!({}), None);
        assert_eq!(state.suspended.len(), 0);
        assert_eq!(
            state
                .queue
                .iter()
                .map(|item| item.item_id.as_str())
                .collect::<Vec<_>>(),
            vec!["q_1", "q_2"]
        );
    }

    #[test]
    fn suspend_item_action_requires_queued_item() {
        let events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
        ];
        let state = fold(&events, json!({}), None);
        let outcome = apply_action(
            &state,
            "suspendItem",
            &json!({"itemId":"q_1"}),
            &ActionContext::new(&events),
        );
        let ActionOutcome::Ok { events: pending } = outcome else {
            panic!("suspendItem failed");
        };
        assert_eq!(pending[0].kind, "queue_suspend");
        assert_eq!(pending[0].p["itemId"], "q_1");
        let outcome = apply_action(
            &state,
            "suspendItem",
            &json!({"itemId":"missing"}),
            &ActionContext::new(&events),
        );
        assert!(!outcome.is_ok());
    }

    #[test]
    fn enqueue_and_accept_paths_stay_idle_until_explicit_start() {
        let events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(
                2,
                2_000,
                "request_in",
                json!({"requestId":"r1","value":"B"}),
            ),
            event(3, 3_000, "request_approve", json!({"requestId":"r1"})),
            event(
                4,
                4_000,
                "request_auto",
                json!({"requestId":"r2","value":"C"}),
            ),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Idle);
        assert_eq!(state.song, SongTimer::default());
        assert_eq!((state.x, state.n), (0, 3));
        assert_eq!(
            state
                .queue
                .iter()
                .map(|item| item.item_id.as_str())
                .collect::<Vec<_>>(),
            vec!["q_1", "q_3", "q_4"]
        );
        assert_eq!(
            state.playback_confirmation(),
            crate::state::PlaybackConfirmation {
                confirmed: false,
                state: Status::Idle,
                item_id: Some("q_1".to_string()),
                started_at: None,
            }
        );
        assert_eq!(derive_timers(&state, 10_000).song_ms, 0);

        let mut started = events;
        started.push(event(5, 5_000, "song_start", json!({"itemId":"q_1"})));
        let state = fold(&started, json!({}), None);
        assert_eq!(state.status, Status::Singing);
        assert_eq!(state.song.started_at, Some(5_000));
        assert!(state.playback_confirmation().confirmed);
    }

    #[test]
    fn duplicate_or_mismatched_song_start_does_not_restart_timer() {
        let mut events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "song_start", json!({"itemId":"q_1"})),
            event(4, 4_000, "song_start", json!({"itemId":"q_1"})),
            event(5, 5_000, "song_start", json!({"itemId":"q_2"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Singing);
        assert_eq!(state.x, 1);
        assert_eq!(state.song.started_at, Some(3_000));
        assert_eq!(state.current.as_ref().unwrap().item_id, "q_1");

        events.push(event(6, 6_000, "break_start", json!({})));
        events.push(event(7, 7_000, "song_start", json!({"itemId":"q_1"})));
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Break);
        assert_eq!(state.x, 1);
        assert_eq!(state.song.started_at, Some(3_000));
        assert_eq!(state.song.pause_start, Some(6_000));
    }

    #[test]
    fn song_finish_requires_confirmed_matching_current_item() {
        let mut events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "song_finish", json!({"itemId":"q_1"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Idle);
        assert_eq!(state.queue.len(), 2);
        assert!(state.sung.is_empty());
        assert_eq!(state.total.acc, 0);

        events.push(event(4, 4_000, "song_start", json!({"itemId":"q_1"})));
        events.push(event(5, 5_000, "song_finish", json!({"itemId":"q_2"})));
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Singing);
        assert_eq!(state.song.started_at, Some(4_000));
        assert_eq!(state.queue.len(), 2);
        assert!(state.sung.is_empty());

        events.push(event(6, 7_000, "song_finish", json!({"itemId":"q_1"})));
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Idle);
        assert_eq!(state.sung.len(), 1);
        assert_eq!(state.sung[0].item_id, "q_1");
        assert_eq!(state.sung[0].ms, 3_000);
        assert_eq!(state.total.acc, 3_000);
        assert_eq!(state.current.as_ref().unwrap().item_id, "q_2");

        events.push(event(7, 8_000, "song_finish", json!({"itemId":"q_1"})));
        let state = fold(&events, json!({}), None);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.sung.len(), 1);
        assert_eq!(state.total.acc, 3_000);
        assert_eq!(state.status, Status::Idle);
    }

    #[test]
    fn finish_and_skip_are_rejected_during_break() {
        let events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "song_start", json!({"itemId":"q_1"})),
            event(3, 4_000, "break_start", json!({})),
            event(4, 5_000, "song_finish", json!({"itemId":"q_1"})),
            event(5, 6_000, "song_skip", json!({"itemId":"q_1"})),
            event(6, 7_000, "song_resing", json!({"itemId":"q_1"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Break);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.current.as_ref().unwrap().item_id, "q_1");
        assert!(state.sung.is_empty());
        assert_eq!(state.total.acc, 0);
        assert_eq!(state.song.started_at, Some(2_000));
        assert_eq!(state.song.pause_start, Some(4_000));
    }

    #[test]
    fn song_skip_ignores_stale_targets_and_duplicate_events() {
        let mut events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "song_start", json!({"itemId":"q_1"})),
            event(4, 4_000, "song_skip", json!({"itemId":"q_2"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Singing);
        assert_eq!(state.queue.len(), 2);

        events.push(event(5, 5_000, "song_skip", json!({"itemId":"q_1"})));
        let state = fold(&events, json!({}), None);
        assert_eq!(state.status, Status::Idle);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.n, 1);
        assert_eq!(state.current.as_ref().unwrap().item_id, "q_2");

        events.push(event(6, 6_000, "song_skip", json!({"itemId":"q_1"})));
        let state = fold(&events, json!({}), None);
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.n, 1);

        events.push(event(7, 7_000, "song_skip", json!({"itemId":"q_2"})));
        let state = fold(&events, json!({}), None);
        assert!(state.queue.is_empty());
        assert_eq!(state.n, 0);
    }

    #[test]
    fn undo_finish_and_skip_restore_confirmed_playback() {
        let finish_events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "song_start", json!({"itemId":"q_1"})),
            event(4, 5_000, "song_finish", json!({"itemId":"q_1"})),
            event(5, 6_000, "undo", json!({"targetSeq":4})),
        ];
        let state = fold(&finish_events, json!({}), None);
        assert_eq!(state.status, Status::Singing);
        assert_eq!(state.current.as_ref().unwrap().item_id, "q_1");
        assert_eq!(state.song.started_at, Some(3_000));
        assert!(state.sung.is_empty());
        assert_eq!(state.total.acc, 0);
        assert_eq!(state.queue.len(), 2);

        let skip_events = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"B"})),
            event(3, 3_000, "song_start", json!({"itemId":"q_1"})),
            event(4, 4_000, "song_skip", json!({"itemId":"q_1"})),
            event(5, 5_000, "undo", json!({"targetSeq":4})),
        ];
        let state = fold(&skip_events, json!({}), None);
        assert_eq!(state.status, Status::Singing);
        assert_eq!(state.current.as_ref().unwrap().item_id, "q_1");
        assert_eq!(state.song.started_at, Some(3_000));
        assert_eq!(state.queue.len(), 2);
        assert_eq!(state.n, 2);

        let undo_start = vec![
            event(1, 1_000, "queue_add", json!({"kind":"song","value":"A"})),
            event(2, 2_000, "song_start", json!({"itemId":"q_1"})),
            event(3, 3_000, "undo", json!({"targetSeq":2})),
        ];
        let state = fold(&undo_start, json!({}), None);
        assert_eq!(state.status, Status::Idle);
        assert_eq!(state.song, SongTimer::default());
        assert_eq!(state.x, 0);
        assert_eq!(state.current.as_ref().unwrap().item_id, "q_1");
    }

    #[test]
    fn queue_add_song_id_round_trips_through_replay() {
        let events = vec![
            event(
                1,
                1_000,
                "queue_add",
                json!({"kind":"song","value":"晴天","songId":"  s1  "}),
            ),
            event(2, 2_000, "queue_add", json!({"kind":"song","value":"稻香"})),
            event(
                3,
                3_000,
                "queue_add",
                json!({"kind":"song","value":"夜曲","songId":"   "}),
            ),
        ];

        let first = fold(&events, json!({}), None);
        let second = fold(&events, json!({}), None);
        assert_eq!(first, second);
        assert_eq!(first.queue[0].song_id.as_deref(), Some("s1"));
        assert_eq!(first.queue[1].song_id, None);
        assert_eq!(first.queue[2].song_id, None);

        let mut replayed = State::initial(json!({}));
        for event in &events {
            apply_event(&mut replayed, event);
        }
        assert_eq!(replayed.queue[0].song_id.as_deref(), Some("s1"));
        assert_eq!(replayed.queue[1].song_id, None);
        assert_eq!(replayed.queue[2].song_id, None);
    }

    #[test]
    fn add_song_attaches_song_id_only_for_unique_library_match() {
        let library = SongLibrary {
            songs: vec![
                Song {
                    id: "s1".to_string(),
                    title: "晴天".to_string(),
                    tags: Vec::new(),
                    extra: json!({"aliases": ["Sunny"]}).as_object().unwrap().clone(),
                },
                Song {
                    id: "s2".to_string(),
                    title: "稻香".to_string(),
                    tags: Vec::new(),
                    extra: Map::new(),
                },
                Song {
                    id: "s3".to_string(),
                    title: "稻香".to_string(),
                    tags: Vec::new(),
                    extra: Map::new(),
                },
            ],
            extra: Map::new(),
        };
        let events = Vec::new();
        let state = State::initial(json!({}));
        let context = ActionContext {
            events: &events,
            library: Some(&library),
            draw: None,
        };

        for value in ["晴 天", "sunny", "SUNNY"] {
            let ActionOutcome::Ok { events: pending } =
                apply_action(&state, "addSong", &json!({"value": value}), &context)
            else {
                panic!("addSong failed for {value}");
            };
            assert_eq!(pending[0].kind, "queue_add");
            assert_eq!(pending[0].p["kind"], json!("song"));
            assert_eq!(pending[0].p["songId"], json!("s1"));
        }

        for value in ["稻香", "不存在"] {
            let ActionOutcome::Ok { events: pending } =
                apply_action(&state, "addSong", &json!({"value": value}), &context)
            else {
                panic!("addSong failed for {value}");
            };
            assert!(pending[0].p.get("songId").is_none());
        }

        let ActionOutcome::Ok { events: pending } =
            apply_action(&state, "addBlindbox", &json!({"value": "晴天"}), &context)
        else {
            panic!("addBlindbox failed");
        };
        assert_eq!(pending[0].p["kind"], json!("blindbox"));
        assert!(pending[0].p.get("songId").is_none());
    }

    #[test]
    fn request_approve_preserves_song_id_from_request_in() {
        for action in ["F6", "approve"] {
            let mut events = vec![event(
                1,
                1_000,
                "request_in",
                json!({
                    "requestId":"r1",
                    "kind":"song",
                    "value":"晴天",
                    "songId":"  s1  "
                }),
            )];
            let state = fold(&events, json!({}), None);
            let args = if action == "F6" {
                json!({})
            } else {
                json!({"requestId":"r1"})
            };
            let outcome = apply_action(&state, action, &args, &ActionContext::new(&events));
            let ActionOutcome::Ok { events: pending } = outcome else {
                panic!("{action} failed");
            };
            assert_eq!(pending[0].kind, "request_approve");
            assert_eq!(pending[0].p["requestId"], json!("r1"));
            assert_eq!(pending[0].p["songId"], json!("s1"));

            events.push(event(2, 2_000, &pending[0].kind, pending[0].p.clone()));
            let after = fold(&events, json!({}), None);
            assert_eq!(after.queue[0].song_id.as_deref(), Some("s1"));
        }

        let legacy_events = vec![
            event(
                1,
                1_000,
                "request_in",
                json!({"requestId":"r1","kind":"song","value":"晴天"}),
            ),
            event(2, 2_000, "request_approve", json!({"requestId":"r1"})),
        ];
        let state = fold(&legacy_events, json!({}), None);
        assert_eq!(state.queue[0].song_id, None);
    }

    #[test]
    fn request_auto_and_request_approve_events_read_song_id() {
        let events = vec![
            event(
                1,
                1_000,
                "request_auto",
                json!({
                    "requestId":"r1",
                    "kind":"song",
                    "value":"晴天",
                    "songId":" s1 "
                }),
            ),
            event(
                2,
                2_000,
                "request_in",
                json!({"requestId":"r2","kind":"song","value":"稻香"}),
            ),
            event(
                3,
                3_000,
                "request_approve",
                json!({"requestId":"r2","songId":"s2"}),
            ),
            event(
                4,
                4_000,
                "request_in",
                json!({"requestId":"r3","kind":"song","value":"夜曲"}),
            ),
            event(5, 5_000, "request_approve", json!({"requestId":"r3"})),
        ];
        let state = fold(&events, json!({}), None);
        assert_eq!(state.queue.len(), 3);
        assert_eq!(state.queue[0].song_id.as_deref(), Some("s1"));
        assert_eq!(state.queue[1].song_id.as_deref(), Some("s2"));
        assert_eq!(state.queue[2].song_id, None);
    }
}
