use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{js, StoredEvent};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongStatRow {
    pub title: String,
    pub requests: u64,
    pub sung: u64,
    pub weekly_requests: u64,
    pub weekly_sung: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FanStatRow {
    pub nick: String,
    pub requests: u64,
    pub sung: u64,
    pub weekly_requests: u64,
    pub weekly_sung: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statistics {
    pub generated_at: i64,
    pub week_start_ms: i64,
    pub week_end_ms: i64,
    pub week_label: String,
    pub session_count: u64,
    pub total_requests: u64,
    pub total_sung: u64,
    pub weekly_requests: u64,
    pub weekly_sung: u64,
    pub weekly_hottest: Vec<SongStatRow>,
    pub songs: Vec<SongStatRow>,
    pub fans: Vec<FanStatRow>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SessionSlice {
    pub session_id: String,
    pub events: Vec<StoredEvent>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct StatsWindow {
    pub start_ms: i64,
    pub end_ms: i64,
    pub label: String,
}

const OUTER_WRAPPERS: &[(char, char)] = &[
    ('《', '》'),
    ('〈', '〉'),
    ('「', '」'),
    ('『', '』'),
    ('【', '】'),
    ('[', ']'),
    ('(', ')'),
    ('（', '）'),
    ('“', '”'),
    ('‘', '’'),
];

pub fn normalize_song_title(value: &str) -> String {
    value
        .trim()
        .to_lowercase()
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn clean_title_display(value: &str) -> String {
    let mut current = value.trim();
    loop {
        let trimmed = current.trim();
        let mut inner = None;
        for (open, close) in OUTER_WRAPPERS {
            if let Some(candidate) = trimmed
                .strip_prefix(*open)
                .and_then(|rest| rest.strip_suffix(*close))
            {
                inner = Some(candidate.trim());
                break;
            }
        }
        match inner {
            Some(candidate) => current = candidate,
            None => return trimmed.to_string(),
        }
    }
}

fn canonical_titles(library_titles: &[String]) -> HashMap<String, String> {
    let mut titles = HashMap::new();
    for title in library_titles {
        let key = normalize_song_title(title);
        if key.is_empty() {
            continue;
        }
        let display = clean_title_display(title);
        if display.is_empty() {
            continue;
        }
        titles.entry(key).or_insert(display);
    }
    titles
}

fn display_title(raw: &str, canonical: &HashMap<String, String>) -> Option<String> {
    let key = normalize_song_title(raw);
    if key.is_empty() {
        return None;
    }
    if let Some(title) = canonical.get(&key) {
        return Some(title.clone());
    }
    let cleaned = clean_title_display(raw);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object().and_then(|object| object.get(key))
}

fn string_field(value: &Value, key: &str) -> String {
    js::string(field(value, key))
}

fn target_seq(event: &StoredEvent) -> Option<i64> {
    field(&event.p, "targetSeq").and_then(Value::as_i64)
}

fn undone_sequences(events: &[StoredEvent]) -> HashSet<i64> {
    events
        .iter()
        .filter(|event| event.kind == "undo")
        .filter_map(target_seq)
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ItemKind {
    Song,
    Blindbox,
}

#[derive(Clone, Debug)]
struct Request {
    request_id: String,
    nick: String,
    kind: ItemKind,
    value: String,
    weekly: bool,
}

#[derive(Clone, Debug)]
struct QueueItem {
    item_id: String,
    kind: ItemKind,
    value: String,
    title: String,
    nick: String,
    from_request: bool,
    revealed: bool,
    request_title: Option<String>,
    request_week: bool,
}

fn parse_request(event: &StoredEvent, weekly: bool) -> Request {
    Request {
        request_id: string_field(&event.p, "requestId"),
        nick: string_field(&event.p, "nick").trim().to_string(),
        kind: if field(&event.p, "kind").and_then(Value::as_str) == Some("blindbox") {
            ItemKind::Blindbox
        } else {
            ItemKind::Song
        },
        value: string_field(&event.p, "value"),
        weekly,
    }
}

fn make_item(
    item_id: String,
    kind: ItemKind,
    value: String,
    nick: String,
    from_request: bool,
    request_title: Option<String>,
    request_week: bool,
) -> QueueItem {
    let title = if kind == ItemKind::Song {
        value.clone()
    } else {
        String::new()
    };
    QueueItem {
        item_id,
        kind,
        value,
        title,
        nick,
        from_request,
        revealed: false,
        request_title,
        request_week,
    }
}

fn approve_request(
    pending: &mut Vec<Request>,
    queue: &mut Vec<QueueItem>,
    request_id: &str,
    item_id: String,
) {
    let Some(index) = pending
        .iter()
        .position(|request| request.request_id == request_id)
    else {
        return;
    };
    let request = pending.remove(index);
    let request_title = (request.kind == ItemKind::Song).then(|| request.value.clone());
    queue.push(make_item(
        item_id,
        request.kind,
        request.value,
        request.nick,
        true,
        request_title,
        request.weekly,
    ));
}

#[derive(Clone, Debug)]
struct SongCounts {
    title: String,
    requests: u64,
    sung: u64,
    weekly_requests: u64,
    weekly_sung: u64,
}

#[derive(Clone, Debug)]
struct FanCounts {
    nick: String,
    requests: u64,
    sung: u64,
    weekly_requests: u64,
    weekly_sung: u64,
}

struct Aggregate {
    session_count: u64,
    total_requests: u64,
    total_sung: u64,
    weekly_requests: u64,
    weekly_sung: u64,
    songs: HashMap<String, SongCounts>,
    fans: HashMap<String, FanCounts>,
}

impl Aggregate {
    fn new() -> Self {
        Self {
            session_count: 0,
            total_requests: 0,
            total_sung: 0,
            weekly_requests: 0,
            weekly_sung: 0,
            songs: HashMap::new(),
            fans: HashMap::new(),
        }
    }

    fn record_request(
        &mut self,
        song_title: Option<&str>,
        nick: &str,
        weekly: bool,
        canonical: &HashMap<String, String>,
    ) {
        self.total_requests += 1;
        if weekly {
            self.weekly_requests += 1;
        }
        let nick = nick.trim();
        if !nick.is_empty() {
            let fan = self
                .fans
                .entry(nick.to_string())
                .or_insert_with(|| FanCounts {
                    nick: nick.to_string(),
                    requests: 0,
                    sung: 0,
                    weekly_requests: 0,
                    weekly_sung: 0,
                });
            fan.requests += 1;
            if weekly {
                fan.weekly_requests += 1;
            }
        }
        let Some(title) = song_title else {
            return;
        };
        let key = normalize_song_title(title);
        if key.is_empty() {
            return;
        }
        let display = display_title(title, canonical).unwrap_or_default();
        if display.is_empty() {
            return;
        }
        let song = self.songs.entry(key).or_insert_with(|| SongCounts {
            title: display,
            requests: 0,
            sung: 0,
            weekly_requests: 0,
            weekly_sung: 0,
        });
        song.requests += 1;
        if weekly {
            song.weekly_requests += 1;
        }
    }

    fn transfer_request_title(
        &mut self,
        from_title: &str,
        to_title: &str,
        weekly: bool,
        canonical: &HashMap<String, String>,
    ) {
        let from_key = normalize_song_title(from_title);
        let to_key = normalize_song_title(to_title);
        if from_key.is_empty() || to_key.is_empty() {
            return;
        }
        let Some(display) = display_title(to_title, canonical) else {
            return;
        };
        if from_key == to_key {
            if let Some(song) = self.songs.get_mut(&from_key) {
                song.title = display;
            }
            return;
        }
        let mut remove_from = false;
        if let Some(old) = self.songs.get_mut(&from_key) {
            old.requests = old.requests.saturating_sub(1);
            if weekly {
                old.weekly_requests = old.weekly_requests.saturating_sub(1);
            }
            remove_from = old.requests == 0
                && old.sung == 0
                && old.weekly_requests == 0
                && old.weekly_sung == 0;
        }
        if remove_from {
            self.songs.remove(&from_key);
        }
        let song = self.songs.entry(to_key).or_insert_with(|| SongCounts {
            title: display.clone(),
            requests: 0,
            sung: 0,
            weekly_requests: 0,
            weekly_sung: 0,
        });
        song.title = display;
        song.requests += 1;
        if weekly {
            song.weekly_requests += 1;
        }
    }

    fn record_sung(
        &mut self,
        song_title: Option<&str>,
        nick: &str,
        from_request: bool,
        weekly: bool,
        canonical: &HashMap<String, String>,
    ) {
        self.total_sung += 1;
        if weekly {
            self.weekly_sung += 1;
        }
        if let Some(title) = song_title {
            let key = normalize_song_title(title);
            if !key.is_empty() {
                let display = display_title(title, canonical).unwrap_or_default();
                if !display.is_empty() {
                    let song = self.songs.entry(key).or_insert_with(|| SongCounts {
                        title: display,
                        requests: 0,
                        sung: 0,
                        weekly_requests: 0,
                        weekly_sung: 0,
                    });
                    song.sung += 1;
                    if weekly {
                        song.weekly_sung += 1;
                    }
                }
            }
        }
        let nick = nick.trim();
        if from_request && !nick.is_empty() {
            let fan = self
                .fans
                .entry(nick.to_string())
                .or_insert_with(|| FanCounts {
                    nick: nick.to_string(),
                    requests: 0,
                    sung: 0,
                    weekly_requests: 0,
                    weekly_sung: 0,
                });
            fan.sung += 1;
            if weekly {
                fan.weekly_sung += 1;
            }
        }
    }
}

fn accumulate_session(
    aggregate: &mut Aggregate,
    events: &[StoredEvent],
    canonical: &HashMap<String, String>,
    window: &StatsWindow,
) {
    if events
        .iter()
        .all(|event| matches!(event.kind.as_str(), "session_new" | "session_restore"))
    {
        return;
    }
    aggregate.session_count += 1;

    let undone = undone_sequences(events);
    let mut pending: Vec<Request> = Vec::new();
    let mut queue: Vec<QueueItem> = Vec::new();
    let mut suspended: Vec<QueueItem> = Vec::new();

    for event in events {
        let weekly = event.t >= window.start_ms && event.t < window.end_ms;
        if undone.contains(&event.seq) {
            if event.kind == "request_auto" {
                let request = parse_request(event, weekly);
                let song_title = (request.kind == ItemKind::Song).then_some(request.value.as_str());
                aggregate.record_request(song_title, &request.nick, weekly, canonical);
                pending.push(request);
            }
            continue;
        }
        match event.kind.as_str() {
            "request_in" | "request_auto" => {
                let request = parse_request(event, weekly);
                let song_title = (request.kind == ItemKind::Song).then_some(request.value.as_str());
                aggregate.record_request(song_title, &request.nick, weekly, canonical);
                let request_id = request.request_id.clone();
                let auto = event.kind == "request_auto";
                pending.push(request);
                if auto {
                    approve_request(
                        &mut pending,
                        &mut queue,
                        &request_id,
                        format!("q_{}", event.seq),
                    );
                }
            }
            "request_approve" => {
                let request_id = string_field(&event.p, "requestId");
                approve_request(
                    &mut pending,
                    &mut queue,
                    &request_id,
                    format!("q_{}", event.seq),
                );
            }
            "request_reject" => {
                let request_id = string_field(&event.p, "requestId");
                pending.retain(|request| request.request_id != request_id);
            }
            "queue_add" => {
                let item_id = if js::truthy(field(&event.p, "itemId")) {
                    string_field(&event.p, "itemId")
                } else {
                    format!("q_{}", event.seq)
                };
                let kind = if field(&event.p, "kind").and_then(Value::as_str) == Some("blindbox") {
                    ItemKind::Blindbox
                } else {
                    ItemKind::Song
                };
                queue.push(make_item(
                    item_id,
                    kind,
                    string_field(&event.p, "value").trim().to_string(),
                    string_field(&event.p, "nick").trim().to_string(),
                    false,
                    None,
                    false,
                ));
            }
            "queue_rename" => {
                let item_id = string_field(&event.p, "itemId");
                let title = js::slice_utf16(&string_field(&event.p, "title"), 60);
                if let Some(item) = queue
                    .iter_mut()
                    .chain(suspended.iter_mut())
                    .find(|item| item.item_id == item_id)
                {
                    if item.kind == ItemKind::Song {
                        if let Some(old_title) = item.request_title.clone() {
                            aggregate.transfer_request_title(
                                &old_title,
                                &title,
                                item.request_week,
                                canonical,
                            );
                            if !normalize_song_title(&title).is_empty() {
                                item.request_title = Some(title.clone());
                            }
                        }
                        item.title = title;
                        item.value = item.title.clone();
                    } else {
                        item.title = title;
                    }
                }
            }
            "queue_remove" => {
                let item_id = string_field(&event.p, "itemId");
                queue.retain(|item| item.item_id != item_id);
                suspended.retain(|item| item.item_id != item_id);
            }
            // 与 reducer 一致，itemIds 是清空时的队列快照，待审核请求仍可通过。
            "queue_clear" => {
                queue.clear();
                suspended.clear();
            }
            "queue_suspend" => {
                let item_id = string_field(&event.p, "itemId");
                if let Some(index) = queue.iter().position(|item| item.item_id == item_id) {
                    let item = queue.remove(index);
                    suspended.push(item);
                }
            }
            "queue_resume" => {
                let item_id = string_field(&event.p, "itemId");
                if let Some(index) = suspended.iter().position(|item| item.item_id == item_id) {
                    let item = suspended.remove(index);
                    queue.push(item);
                }
            }
            "queue_move" => {
                let item_id = string_field(&event.p, "itemId");
                if let Some(index) = queue.iter().position(|item| item.item_id == item_id) {
                    let item = queue.remove(index);
                    let number = js::number(field(&event.p, "toIndex"));
                    let raw = if number.is_finite() && number != 0.0 {
                        number.trunc() as i64
                    } else {
                        0
                    };
                    let target = raw.clamp(0, queue.len() as i64) as usize;
                    queue.insert(target, item);
                }
            }
            // 跳过或完成时，nextItemId 只表示下一首开唱，本次只消费队首。
            "song_skip" => {
                let item_id = string_field(&event.p, "itemId");
                if !item_id.is_empty()
                    && queue.first().map(|item| item.item_id.as_str()) != Some(item_id.as_str())
                {
                    continue;
                }
                if !queue.is_empty() {
                    queue.remove(0);
                }
            }
            "blindbox_draw" => {
                if let Some(current) = queue.first_mut() {
                    current.title = string_field(&event.p, "title");
                    current.revealed = true;
                }
            }
            "song_finish" => {
                let item_id = string_field(&event.p, "itemId");
                if !item_id.is_empty()
                    && queue.first().map(|item| item.item_id.as_str()) != Some(item_id.as_str())
                {
                    continue;
                }
                if queue.is_empty() {
                    continue;
                }
                let current = queue.remove(0);
                let title = if current.kind == ItemKind::Song {
                    let candidate = if !current.title.trim().is_empty() {
                        current.title
                    } else {
                        current.value
                    };
                    (!candidate.trim().is_empty()).then_some(candidate)
                } else if current.revealed && !current.title.trim().is_empty() {
                    Some(current.title)
                } else {
                    None
                };
                aggregate.record_sung(
                    title.as_deref(),
                    &current.nick,
                    current.from_request,
                    weekly,
                    canonical,
                );
            }
            _ => {}
        }
    }
}

struct RestoreGraph {
    parent: Vec<usize>,
    children: Vec<BTreeSet<usize>>,
}

impl RestoreGraph {
    fn new(len: usize) -> Self {
        Self {
            parent: (0..len).collect(),
            children: vec![BTreeSet::new(); len],
        }
    }

    fn find(&mut self, index: usize) -> usize {
        let parent = self.parent[index];
        if parent != index {
            self.parent[index] = self.find(parent);
        }
        self.parent[index]
    }

    fn union(&mut self, left: usize, right: usize) {
        let left = self.find(left);
        let right = self.find(right);
        if left == right {
            return;
        }
        if left < right {
            self.parent[right] = left;
        } else {
            self.parent[left] = right;
        }
    }
}

fn restore_source(event: &StoredEvent) -> Option<String> {
    field(&event.p, "fromSessionId")
        .map(|value| js::string(Some(value)))
        .filter(|value| !value.is_empty())
}

fn latest_leaf(
    component: &[usize],
    slices: &[SessionSlice],
    children: &[BTreeSet<usize>],
) -> usize {
    let leaves: Vec<usize> = component
        .iter()
        .copied()
        .filter(|index| children[*index].is_empty())
        .collect();
    let candidates = if leaves.is_empty() {
        component
    } else {
        &leaves
    };
    candidates
        .iter()
        .copied()
        .max_by_key(|index| {
            let slice = &slices[*index];
            let latest_t = slice
                .events
                .iter()
                .map(|event| event.t)
                .max()
                .unwrap_or(i64::MIN);
            let latest_seq = slice
                .events
                .iter()
                .map(|event| event.seq)
                .max()
                .unwrap_or(i64::MIN);
            let restore_t = slice
                .events
                .iter()
                .filter(|event| event.kind == "session_restore")
                .map(|event| event.t)
                .max()
                .unwrap_or(i64::MIN);
            (latest_t, latest_seq, restore_t, *index)
        })
        .unwrap_or(component[0])
}

pub fn compute_statistics(
    sessions: &[SessionSlice],
    current_session_id: &str,
    current_events: &[StoredEvent],
    library_titles: &[String],
    window: &StatsWindow,
    generated_at: i64,
) -> Statistics {
    let mut by_id: BTreeMap<String, SessionSlice> = BTreeMap::new();
    for slice in sessions {
        if slice.session_id == current_session_id {
            continue;
        }
        by_id
            .entry(slice.session_id.clone())
            .and_modify(|existing| {
                if slice.events.len() >= existing.events.len() {
                    *existing = slice.clone();
                }
            })
            .or_insert_with(|| slice.clone());
    }
    by_id.insert(
        current_session_id.to_string(),
        SessionSlice {
            session_id: current_session_id.to_string(),
            events: current_events.to_vec(),
        },
    );
    let slices: Vec<SessionSlice> = by_id.into_values().collect();
    let index_of: HashMap<String, usize> = slices
        .iter()
        .enumerate()
        .map(|(index, slice)| (slice.session_id.clone(), index))
        .collect();

    let mut graph = RestoreGraph::new(slices.len());
    for (index, slice) in slices.iter().enumerate() {
        for event in &slice.events {
            if event.kind != "session_restore" {
                continue;
            }
            if let Some(source) = restore_source(event) {
                if let Some(&source_index) = index_of.get(&source) {
                    graph.children[source_index].insert(index);
                    graph.union(source_index, index);
                }
            }
        }
    }
    let mut components: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in 0..slices.len() {
        let root = graph.find(index);
        components.entry(root).or_default().push(index);
    }

    let current_index = index_of.get(current_session_id).copied();
    let mut selected: Vec<usize> = Vec::new();
    for component in components.values() {
        let mut chosen = latest_leaf(component, &slices, &graph.children);
        if let Some(current) = current_index {
            if component.contains(&current) {
                chosen = current;
            }
        }
        selected.push(chosen);
    }
    selected.sort_unstable();

    let canonical = canonical_titles(library_titles);
    let mut aggregate = Aggregate::new();
    for index in selected {
        accumulate_session(&mut aggregate, &slices[index].events, &canonical, window);
    }

    let mut songs: Vec<SongStatRow> = aggregate
        .songs
        .into_values()
        .map(|song| SongStatRow {
            title: song.title,
            requests: song.requests,
            sung: song.sung,
            weekly_requests: song.weekly_requests,
            weekly_sung: song.weekly_sung,
        })
        .collect();
    songs.sort_by(|left, right| {
        right
            .requests
            .cmp(&left.requests)
            .then_with(|| right.sung.cmp(&left.sung))
            .then_with(|| left.title.cmp(&right.title))
    });

    let mut weekly_hottest: Vec<SongStatRow> = songs
        .iter()
        .filter(|song| song.weekly_requests > 0 || song.weekly_sung > 0)
        .cloned()
        .collect();
    weekly_hottest.sort_by(|left, right| {
        right
            .weekly_requests
            .cmp(&left.weekly_requests)
            .then_with(|| right.weekly_sung.cmp(&left.weekly_sung))
            .then_with(|| left.title.cmp(&right.title))
    });
    weekly_hottest.truncate(20);

    let mut fans: Vec<FanStatRow> = aggregate
        .fans
        .into_values()
        .map(|fan| FanStatRow {
            nick: fan.nick,
            requests: fan.requests,
            sung: fan.sung,
            weekly_requests: fan.weekly_requests,
            weekly_sung: fan.weekly_sung,
        })
        .collect();
    fans.sort_by(|left, right| {
        right
            .requests
            .cmp(&left.requests)
            .then_with(|| right.sung.cmp(&left.sung))
            .then_with(|| left.nick.cmp(&right.nick))
    });

    Statistics {
        generated_at,
        week_start_ms: window.start_ms,
        week_end_ms: window.end_ms,
        week_label: window.label.clone(),
        session_count: aggregate.session_count,
        total_requests: aggregate.total_requests,
        total_sung: aggregate.total_sung,
        weekly_requests: aggregate.weekly_requests,
        weekly_sung: aggregate.weekly_sung,
        weekly_hottest,
        songs,
        fans,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn event(seq: i64, t: i64, kind: &str, p: Value) -> StoredEvent {
        StoredEvent {
            seq,
            t,
            kind: kind.to_string(),
            p,
        }
    }

    fn window() -> StatsWindow {
        StatsWindow {
            start_ms: 0,
            end_ms: 10_000,
            label: "测试周".to_string(),
        }
    }

    fn compute(
        sessions: &[SessionSlice],
        current_id: &str,
        current_events: &[StoredEvent],
    ) -> Statistics {
        compute_statistics(sessions, current_id, current_events, &[], &window(), 20_000)
    }

    fn song<'a>(stats: &'a Statistics, title: &str) -> Option<&'a SongStatRow> {
        stats.songs.iter().find(|row| row.title == title)
    }

    fn fan<'a>(stats: &'a Statistics, nick: &str) -> Option<&'a FanStatRow> {
        stats.fans.iter().find(|row| row.nick == nick)
    }

    #[test]
    fn manual_queue_add_is_not_a_request() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                200,
                "queue_add",
                json!({"kind":"song","value":"晴天","nick":"主播"}),
            ),
            event(3, 300, "song_start", json!({})),
            event(4, 400, "song_finish", json!({})),
        ];
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_requests, 0);
        assert_eq!(stats.total_sung, 1);
        assert_eq!(stats.weekly_requests, 0);
        assert_eq!(stats.weekly_sung, 1);
        assert!(stats.fans.is_empty());
        let row = song(&stats, "晴天").unwrap();
        assert_eq!((row.requests, row.sung), (0, 1));
        assert_eq!((row.weekly_requests, row.weekly_sung), (0, 1));
        assert_eq!(stats.weekly_hottest.len(), 1);
        assert_eq!(stats.weekly_hottest[0].title, "晴天");
    }

    #[test]
    fn renaming_requested_queue_items_moves_and_merges_request_counts() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_in",
                json!({"requestId":"r1","nick":"小舟","kind":"song","value":"晴天"}),
            ),
            event(
                3,
                120,
                "request_in",
                json!({"requestId":"r2","nick":"小美","kind":"song","value":"稻香"}),
            ),
            event(4, 130, "request_approve", json!({"requestId":"r1"})),
            event(5, 140, "request_approve", json!({"requestId":"r2"})),
            event(
                6,
                150,
                "queue_rename",
                json!({"itemId":"q_5","title":"晴天"}),
            ),
            event(7, 160, "song_start", json!({})),
            event(8, 170, "song_finish", json!({})),
            event(9, 180, "song_start", json!({})),
            event(10, 190, "song_finish", json!({})),
        ];
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_requests, 2);
        assert_eq!(stats.total_sung, 2);
        assert_eq!(stats.weekly_requests, 2);
        assert_eq!(stats.weekly_sung, 2);
        assert_eq!(stats.songs.len(), 1);
        assert!(song(&stats, "稻香").is_none());
        let row = song(&stats, "晴天").unwrap();
        assert_eq!((row.requests, row.sung), (2, 2));
        assert_eq!((row.weekly_requests, row.weekly_sung), (2, 2));
        let xiaozhou = fan(&stats, "小舟").unwrap();
        assert_eq!((xiaozhou.requests, xiaozhou.sung), (1, 1));
        let xiaomei = fan(&stats, "小美").unwrap();
        assert_eq!((xiaomei.requests, xiaomei.sung), (1, 1));
    }

    #[test]
    fn renaming_manual_queue_item_does_not_create_requests() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(2, 110, "queue_add", json!({"kind":"song","value":"手动歌"})),
            event(
                3,
                120,
                "queue_rename",
                json!({"itemId":"q_2","title":"手动歌（改名）"}),
            ),
            event(4, 130, "song_start", json!({})),
            event(5, 140, "song_finish", json!({})),
        ];
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_requests, 0);
        assert_eq!(stats.total_sung, 1);
        assert!(song(&stats, "手动歌").is_none());
        let row = song(&stats, "手动歌（改名）").unwrap();
        assert_eq!((row.requests, row.sung), (0, 1));
        assert!(stats.fans.is_empty());
    }

    #[test]
    fn renaming_after_week_boundary_keeps_request_in_original_week() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                9_000,
                "request_in",
                json!({"requestId":"r1","nick":"小舟","kind":"song","value":"夜曲"}),
            ),
            event(3, 9_500, "request_approve", json!({"requestId":"r1"})),
            event(
                4,
                12_000,
                "queue_rename",
                json!({"itemId":"q_3","title":"夜曲（重制）"}),
            ),
            event(5, 12_100, "song_start", json!({})),
            event(6, 12_200, "song_finish", json!({})),
        ];
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_requests, 1);
        assert_eq!(stats.total_sung, 1);
        assert_eq!(stats.weekly_requests, 1);
        assert_eq!(stats.weekly_sung, 0);
        assert!(song(&stats, "夜曲").is_none());
        let row = song(&stats, "夜曲（重制）").unwrap();
        assert_eq!((row.requests, row.sung), (1, 1));
        assert_eq!((row.weekly_requests, row.weekly_sung), (1, 0));
    }

    #[test]
    fn weekly_window_is_half_open() {
        let window = StatsWindow {
            start_ms: 1_000,
            end_ms: 2_000,
            label: "本周".to_string(),
        };
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                999,
                "request_in",
                json!({"requestId":"r1","nick":"甲","kind":"song","value":"晴天"}),
            ),
            event(
                3,
                1_000,
                "request_in",
                json!({"requestId":"r2","nick":"乙","kind":"song","value":"晴天"}),
            ),
            event(
                4,
                1_999,
                "request_in",
                json!({"requestId":"r3","nick":"丙","kind":"song","value":"晴天"}),
            ),
            event(
                5,
                2_000,
                "request_in",
                json!({"requestId":"r4","nick":"丁","kind":"song","value":"晴天"}),
            ),
        ];
        let stats = compute_statistics(&[], "s1", &events, &[], &window, 3_000);
        assert_eq!(stats.total_requests, 4);
        assert_eq!(stats.weekly_requests, 2);
        assert_eq!(stats.week_start_ms, 1_000);
        assert_eq!(stats.week_end_ms, 2_000);
        let row = song(&stats, "晴天").unwrap();
        assert_eq!(row.requests, 4);
        assert_eq!(row.weekly_requests, 2);
        assert_eq!(fan(&stats, "甲").unwrap().weekly_requests, 0);
        assert_eq!(fan(&stats, "乙").unwrap().weekly_requests, 1);
        assert_eq!(fan(&stats, "丙").unwrap().weekly_requests, 1);
        assert_eq!(fan(&stats, "丁").unwrap().weekly_requests, 0);
    }

    #[test]
    fn advancing_and_undoing_skip_counts_only_finished_songs() {
        let mut events = vec![
            event(1, 100, "queue_add", json!({"value":"甲"})),
            event(2, 110, "queue_add", json!({"value":"乙"})),
            event(3, 120, "queue_add", json!({"value":"丙"})),
            event(4, 130, "song_start", json!({"itemId":"q_1"})),
            event(
                5,
                140,
                "song_finish",
                json!({"itemId":"q_1","nextItemId":"q_2"}),
            ),
            event(
                6,
                150,
                "song_skip",
                json!({"itemId":"q_2","nextItemId":"q_3"}),
            ),
        ];
        let advanced = compute(&[], "s1", &events);
        assert_eq!(advanced.total_sung, 1);
        assert_eq!(song(&advanced, "甲").unwrap().sung, 1);

        let mut skipped = events.clone();
        skipped.push(event(
            7,
            160,
            "song_finish",
            json!({"itemId":"q_3","nextItemId":null}),
        ));
        let stats = compute(&[], "s1", &skipped);
        assert_eq!(stats.total_sung, 2);
        assert_eq!(song(&stats, "丙").unwrap().sung, 1);

        events.push(event(7, 160, "undo", json!({"targetSeq":6})));
        events.push(event(
            8,
            170,
            "song_finish",
            json!({"itemId":"q_2","nextItemId":"q_3"}),
        ));
        let restored = compute(&[], "s1", &events);
        assert_eq!(restored.total_sung, 2);
        assert_eq!(song(&restored, "乙").unwrap().sung, 1);
        events.push(event(9, 180, "undo", json!({"targetSeq":8})));
        assert_eq!(compute(&[], "s1", &events), advanced);
    }

    #[test]
    fn stale_finish_and_skip_do_not_consume_the_wrong_song() {
        let mut events = vec![
            event(1, 100, "queue_add", json!({"itemId":"q_1","value":"甲"})),
            event(2, 110, "queue_add", json!({"itemId":"q_2","value":"乙"})),
            event(3, 120, "song_start", json!({"itemId":"q_1"})),
            event(4, 130, "song_finish", json!({"itemId":"q_old"})),
            event(5, 140, "song_skip", json!({"itemId":"q_old"})),
        ];
        let stale = compute(&[], "s1", &events);
        assert_eq!(stale.total_sung, 0);
        assert!(stale.songs.is_empty());

        events.push(event(6, 150, "song_finish", json!({"itemId":"q_1"})));
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_sung, 1);
        assert_eq!(song(&stats, "甲").unwrap().sung, 1);
        assert!(song(&stats, "乙").is_none());
    }

    #[test]
    fn suspended_song_resumes_to_tail_and_keeps_request_attribution() {
        let events = vec![
            event(
                1,
                100,
                "request_auto",
                json!({"requestId":"a","nick":"小舟","value":"甲"}),
            ),
            event(2, 110, "queue_add", json!({"value":"乙"})),
            event(3, 120, "song_start", json!({"itemId":"q_1"})),
            event(4, 130, "queue_suspend", json!({"itemId":"q_1"})),
            event(5, 140, "song_start", json!({"itemId":"q_2"})),
            event(
                6,
                150,
                "song_finish",
                json!({"itemId":"q_2","nextItemId":null}),
            ),
            event(7, 160, "queue_resume", json!({"itemId":"q_1"})),
            event(8, 170, "song_start", json!({"itemId":"q_1"})),
            event(
                9,
                180,
                "song_finish",
                json!({"itemId":"q_1","nextItemId":null}),
            ),
        ];
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_sung, 2);
        assert_eq!(fan(&stats, "小舟").unwrap().sung, 1);
        assert_eq!(song(&stats, "甲").unwrap().sung, 1);
        assert_eq!(song(&stats, "乙").unwrap().sung, 1);
    }

    #[test]
    fn clearing_queue_preserves_pending_requests_and_can_be_undone() {
        let mut events = vec![
            event(
                1,
                100,
                "request_auto",
                json!({"requestId":"a","nick":"小舟","value":"甲"}),
            ),
            event(2, 110, "queue_add", json!({"value":"乙"})),
            event(
                3,
                120,
                "request_in",
                json!({"requestId":"b","nick":"小美","value":"丙"}),
            ),
            event(4, 130, "song_start", json!({"itemId":"q_1"})),
            event(5, 140, "queue_clear", json!({"itemIds":["q_1","q_2"]})),
        ];
        let mut cleared = events.clone();
        cleared.extend([
            event(6, 150, "request_approve", json!({"requestId":"b"})),
            event(7, 160, "song_start", json!({"itemId":"q_6"})),
            event(
                8,
                170,
                "song_finish",
                json!({"itemId":"q_6","nextItemId":null}),
            ),
        ]);
        let stats = compute(&[], "s1", &cleared);
        assert_eq!((stats.total_requests, stats.total_sung), (2, 1));
        assert_eq!(fan(&stats, "小舟").unwrap().sung, 0);
        assert_eq!(fan(&stats, "小美").unwrap().weekly_sung, 1);
        assert_eq!(song(&stats, "丙").unwrap().sung, 1);

        events.push(event(6, 150, "undo", json!({"targetSeq":5})));
        events.push(event(
            7,
            160,
            "song_finish",
            json!({"itemId":"q_1","nextItemId":"q_2"}),
        ));
        let restored = compute(&[], "s1", &events);
        assert_eq!((restored.total_requests, restored.total_sung), (2, 1));
        assert_eq!(fan(&restored, "小舟").unwrap().sung, 1);
        assert_eq!(song(&restored, "甲").unwrap().sung, 1);
    }

    #[test]
    fn undo_semantics_match_requests_queue_and_finish() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_in",
                json!({"requestId":"r1","nick":"A","kind":"song","value":"晴天"}),
            ),
            event(3, 120, "undo", json!({"targetSeq":2})),
            event(
                4,
                130,
                "request_in",
                json!({"requestId":"r2","nick":"B","kind":"song","value":"稻香"}),
            ),
            event(5, 140, "request_reject", json!({"requestId":"r2"})),
            event(
                6,
                150,
                "request_auto",
                json!({"requestId":"r3","nick":"C","kind":"song","value":"七里香"}),
            ),
            event(7, 160, "undo", json!({"targetSeq":6})),
            event(8, 170, "request_approve", json!({"requestId":"r3"})),
            event(9, 180, "song_start", json!({})),
            event(10, 190, "song_finish", json!({})),
            event(
                11,
                200,
                "request_in",
                json!({"requestId":"r4","nick":"D","kind":"song","value":"晴天"}),
            ),
            event(12, 210, "request_approve", json!({"requestId":"r4"})),
            event(13, 220, "undo", json!({"targetSeq":12})),
            event(14, 230, "request_approve", json!({"requestId":"r4"})),
            event(15, 240, "song_start", json!({})),
            event(16, 250, "song_finish", json!({})),
            event(
                17,
                260,
                "request_in",
                json!({"requestId":"r5","nick":"E","kind":"song","value":"夜曲"}),
            ),
            event(18, 270, "request_reject", json!({"requestId":"r5"})),
            event(19, 280, "undo", json!({"targetSeq":18})),
            event(20, 290, "request_approve", json!({"requestId":"r5"})),
            event(21, 300, "song_start", json!({})),
            event(22, 310, "song_finish", json!({})),
            event(
                23,
                320,
                "request_auto",
                json!({"requestId":"r6","nick":"F","kind":"song","value":"晴天"}),
            ),
            event(24, 330, "song_start", json!({})),
            event(25, 340, "song_finish", json!({})),
            event(26, 350, "undo", json!({"targetSeq":25})),
        ];

        let before_retry = compute(&[], "s1", &events);
        assert_eq!(before_retry.total_requests, 5);
        assert_eq!(before_retry.total_sung, 3);
        assert!(fan(&before_retry, "A").is_none());
        let b = fan(&before_retry, "B").unwrap();
        assert_eq!((b.requests, b.sung), (1, 0));
        let c = fan(&before_retry, "C").unwrap();
        assert_eq!((c.requests, c.sung), (1, 1));
        let d = fan(&before_retry, "D").unwrap();
        assert_eq!((d.requests, d.sung), (1, 1));
        let e = fan(&before_retry, "E").unwrap();
        assert_eq!((e.requests, e.sung), (1, 1));
        let f = fan(&before_retry, "F").unwrap();
        assert_eq!((f.requests, f.sung), (1, 0));
        let sunny = song(&before_retry, "晴天").unwrap();
        assert_eq!((sunny.requests, sunny.sung), (2, 1));

        let mut events = events;
        events.push(event(27, 360, "song_finish", json!({})));
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_requests, 5);
        assert_eq!(stats.total_sung, 4);
        let f = fan(&stats, "F").unwrap();
        assert_eq!((f.requests, f.sung), (1, 1));
        let sunny = song(&stats, "晴天").unwrap();
        assert_eq!((sunny.requests, sunny.sung), (2, 2));
        let rice = song(&stats, "稻香").unwrap();
        assert_eq!((rice.requests, rice.sung), (1, 0));
        let scent = song(&stats, "七里香").unwrap();
        assert_eq!((scent.requests, scent.sung), (1, 1));
        let nocturne = song(&stats, "夜曲").unwrap();
        assert_eq!((nocturne.requests, nocturne.sung), (1, 1));
    }

    #[test]
    fn blindbox_requests_count_without_tag_song_rows() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_auto",
                json!({"requestId":"r1","nick":"小舟","kind":"blindbox","value":"周杰伦"}),
            ),
            event(3, 120, "song_start", json!({})),
            event(4, 130, "song_finish", json!({})),
            event(
                5,
                140,
                "request_in",
                json!({"requestId":"r2","nick":"小舟","kind":"blindbox","value":"周杰伦"}),
            ),
            event(6, 150, "request_approve", json!({"requestId":"r2"})),
            event(7, 160, "song_start", json!({})),
            event(
                8,
                170,
                "blindbox_draw",
                json!({"itemId":"q_6","title":"《晴天》","songId":"song-1"}),
            ),
            event(9, 180, "song_finish", json!({})),
        ];
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_requests, 2);
        assert_eq!(stats.weekly_requests, 2);
        assert_eq!(stats.total_sung, 2);
        assert_eq!(stats.weekly_sung, 2);
        assert_eq!(stats.songs.len(), 1);
        assert!(song(&stats, "周杰伦").is_none());
        let sunny = song(&stats, "晴天").unwrap();
        assert_eq!((sunny.requests, sunny.sung), (0, 1));
        assert_eq!((sunny.weekly_requests, sunny.weekly_sung), (0, 1));
        assert_eq!(stats.weekly_hottest.len(), 1);
        assert_eq!(stats.weekly_hottest[0].title, "晴天");
        let fan = fan(&stats, "小舟").unwrap();
        assert_eq!((fan.requests, fan.sung), (2, 2));
    }

    #[test]
    fn session_start_and_end_count_as_activity() {
        let active = SessionSlice {
            session_id: "active".to_string(),
            events: vec![
                event(1, 100, "session_new", json!({})),
                event(2, 110, "session_start", json!({})),
                event(3, 120, "session_end", json!({})),
            ],
        };
        let empty_new = SessionSlice {
            session_id: "empty".to_string(),
            events: vec![event(1, 100, "session_new", json!({}))],
        };
        let empty_restore = SessionSlice {
            session_id: "empty-restore".to_string(),
            events: vec![
                event(1, 100, "session_new", json!({})),
                event(2, 110, "session_restore", json!({"fromSessionId":"ghost"})),
            ],
        };
        let current = vec![event(1, 200, "session_new", json!({}))];
        let stats = compute(&[active, empty_new, empty_restore], "current", &current);
        assert_eq!(stats.session_count, 1);
        assert_eq!(stats.total_requests, 0);
        assert_eq!(stats.total_sung, 0);
    }

    #[test]
    fn titles_and_nicks_are_normalized_with_library_canonical_display() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_in",
                json!({"requestId":"r1","nick":" 小舟 ","kind":"song","value":"《晴天》"}),
            ),
            event(
                3,
                120,
                "request_in",
                json!({"requestId":"r2","nick":"小舟","kind":"song","value":"晴 天"}),
            ),
            event(
                4,
                130,
                "request_in",
                json!({"requestId":"r3","nick":" 小舟 ","kind":"song","value":"（晴天）"}),
            ),
            event(
                5,
                140,
                "request_in",
                json!({"requestId":"r4","nick":"小舟","kind":"song","value":" 晴天! "}),
            ),
            event(
                6,
                150,
                "request_in",
                json!({"requestId":"r5","nick":"阿星","kind":"song","value":"《Love Story》"}),
            ),
            event(
                7,
                160,
                "request_in",
                json!({"requestId":"r6","nick":" 阿星 ","kind":"song","value":"love   story"}),
            ),
            event(
                8,
                170,
                "request_in",
                json!({"requestId":"r7","nick":"   ","kind":"song","value":"晴天"}),
            ),
            event(
                9,
                180,
                "request_in",
                json!({"requestId":"r8","nick":"小周","kind":"song","value":" 《下雨天》 "}),
            ),
        ];
        let library = vec!["《晴天》".to_string(), "Love Story".to_string()];
        let stats = compute_statistics(&[], "s1", &events, &library, &window(), 1_000);
        assert_eq!(stats.total_requests, 8);
        assert_eq!(stats.songs.len(), 3);
        let sunny = song(&stats, "晴天").unwrap();
        assert_eq!(sunny.requests, 5);
        let love = song(&stats, "Love Story").unwrap();
        assert_eq!(love.requests, 2);
        let rain = song(&stats, "下雨天").unwrap();
        assert_eq!(rain.requests, 1);
        assert_eq!(stats.fans.len(), 3);
        let xiaozhou = fan(&stats, "小舟").unwrap();
        assert_eq!(xiaozhou.requests, 4);
        let axing = fan(&stats, "阿星").unwrap();
        assert_eq!(axing.requests, 2);
        let xiaozhou2 = fan(&stats, "小周").unwrap();
        assert_eq!(xiaozhou2.requests, 1);
        assert!(stats.fans.iter().all(|row| !row.nick.is_empty()));
    }

    #[test]
    fn renaming_before_finish_moves_request_and_sung_to_current_title() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_auto",
                json!({"requestId":"r1","nick":"小舟","kind":"song","value":"晴天"}),
            ),
            event(3, 120, "song_start", json!({})),
            event(
                4,
                130,
                "queue_rename",
                json!({"itemId":"q_2","title":"《另一个名字》"}),
            ),
            event(5, 140, "song_finish", json!({})),
            event(
                6,
                150,
                "request_auto",
                json!({"requestId":"r2","nick":"阿星","kind":"song","value":"稻香"}),
            ),
            event(
                7,
                160,
                "queue_rename",
                json!({"itemId":"q_6","title":"改名稻香"}),
            ),
            event(8, 170, "song_start", json!({})),
            event(9, 180, "song_finish", json!({})),
        ];
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.total_requests, 2);
        assert_eq!(stats.total_sung, 2);
        assert!(song(&stats, "晴天").is_none());
        let renamed_after_start = song(&stats, "另一个名字").unwrap();
        assert_eq!(
            (renamed_after_start.requests, renamed_after_start.sung),
            (1, 1)
        );
        assert!(song(&stats, "稻香").is_none());
        let renamed = song(&stats, "改名稻香").unwrap();
        assert_eq!((renamed.requests, renamed.sung), (1, 1));
        let xiaozhou = fan(&stats, "小舟").unwrap();
        assert_eq!((xiaozhou.requests, xiaozhou.sung), (1, 1));
        let axing = fan(&stats, "阿星").unwrap();
        assert_eq!((axing.requests, axing.sung), (1, 1));
    }

    #[test]
    fn weekly_hottest_includes_weekly_sung_only_and_caps_at_twenty() {
        let mut events = vec![event(1, 100, "session_new", json!({}))];
        let mut seq = 2;
        for index in 1..=21 {
            let title = format!("歌{index:02}");
            let t = 200 + index as i64 * 10;
            events.push(event(
                seq,
                t,
                "queue_add",
                json!({"kind":"song","value":title}),
            ));
            seq += 1;
            events.push(event(seq, t + 1, "song_start", json!({})));
            seq += 1;
            events.push(event(seq, t + 2, "song_finish", json!({})));
            seq += 1;
        }
        let stats = compute(&[], "s1", &events);
        assert_eq!(stats.weekly_requests, 0);
        assert_eq!(stats.weekly_sung, 21);
        assert_eq!(stats.songs.len(), 21);
        assert_eq!(stats.weekly_hottest.len(), 20);
        assert_eq!(stats.weekly_hottest[0].title, "歌01");
        assert_eq!(stats.weekly_hottest[19].title, "歌20");
        assert!(stats
            .weekly_hottest
            .iter()
            .all(|row| row.weekly_requests == 0 && row.weekly_sung == 1));
    }

    #[test]
    fn statistics_sort_by_requests_sung_and_title() {
        let events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_auto",
                json!({"requestId":"r1","nick":"小舟","kind":"song","value":"歌曲C"}),
            ),
            event(3, 120, "song_start", json!({})),
            event(4, 130, "song_finish", json!({})),
            event(
                5,
                140,
                "request_auto",
                json!({"requestId":"r2","nick":"小舟","kind":"song","value":"歌曲C"}),
            ),
            event(6, 150, "song_start", json!({})),
            event(7, 160, "song_finish", json!({})),
            event(
                8,
                170,
                "request_auto",
                json!({"requestId":"r3","nick":"阿明","kind":"song","value":"歌曲B"}),
            ),
            event(9, 180, "song_start", json!({})),
            event(10, 190, "song_finish", json!({})),
            event(
                11,
                200,
                "request_auto",
                json!({"requestId":"r4","nick":"阿明","kind":"song","value":"歌曲B"}),
            ),
            event(12, 210, "song_start", json!({})),
            event(13, 220, "song_finish", json!({})),
            event(
                14,
                230,
                "request_in",
                json!({"requestId":"r5","nick":"小红","kind":"song","value":"歌曲A"}),
            ),
            event(
                15,
                240,
                "request_in",
                json!({"requestId":"r6","nick":"小红","kind":"song","value":"歌曲A"}),
            ),
            event(
                16,
                250,
                "request_in",
                json!({"requestId":"r7","nick":"小舟","kind":"song","value":"歌曲C"}),
            ),
        ];
        let stats = compute(&[], "s1", &events);
        let hot: Vec<&str> = stats
            .weekly_hottest
            .iter()
            .map(|row| row.title.as_str())
            .collect();
        assert_eq!(hot, vec!["歌曲C", "歌曲B", "歌曲A"]);
        let song_order: Vec<&str> = stats.songs.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(song_order, vec!["歌曲C", "歌曲B", "歌曲A"]);
        let fan_order: Vec<&str> = stats.fans.iter().map(|row| row.nick.as_str()).collect();
        assert_eq!(fan_order, vec!["小舟", "阿明", "小红"]);
    }

    #[test]
    fn restore_chain_is_counted_once_and_current_replaces_history() {
        let base_events = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_auto",
                json!({"requestId":"r1","nick":"A","kind":"song","value":"晴天"}),
            ),
        ];
        let mut restored2 = base_events.clone();
        restored2.push(event(
            3,
            200,
            "session_restore",
            json!({"fromSessionId":"s1"}),
        ));
        let mut restored3 = restored2.clone();
        restored3.push(event(
            4,
            300,
            "session_restore",
            json!({"fromSessionId":"s2"}),
        ));
        let s1 = SessionSlice {
            session_id: "s1".to_string(),
            events: base_events,
        };
        let s2 = SessionSlice {
            session_id: "s2".to_string(),
            events: restored2,
        };
        let stale_s3 = SessionSlice {
            session_id: "s3".to_string(),
            events: vec![event(1, 250, "session_new", json!({}))],
        };
        let stats = compute(&[s1, s2, stale_s3], "s3", &restored3);
        assert_eq!(stats.session_count, 1);
        assert_eq!(stats.total_requests, 1);
        assert_eq!(stats.total_sung, 0);
        let sunny = song(&stats, "晴天").unwrap();
        assert_eq!(sunny.requests, 1);
        let a = fan(&stats, "A").unwrap();
        assert_eq!(a.requests, 1);
    }

    #[test]
    fn repeated_restore_keeps_only_latest_leaf() {
        let base = vec![
            event(1, 100, "session_new", json!({})),
            event(
                2,
                110,
                "request_in",
                json!({"requestId":"r0","nick":"A","kind":"song","value":"晴天"}),
            ),
        ];
        let mut branch_early = base.clone();
        branch_early.push(event(
            3,
            200,
            "session_restore",
            json!({"fromSessionId":"s1"}),
        ));
        branch_early.push(event(
            4,
            210,
            "request_in",
            json!({"requestId":"r1","nick":"B","kind":"song","value":"稻香"}),
        ));
        let mut branch_late = base.clone();
        branch_late.push(event(
            3,
            300,
            "session_restore",
            json!({"fromSessionId":"s1"}),
        ));
        branch_late.push(event(
            4,
            310,
            "request_in",
            json!({"requestId":"r2","nick":"C","kind":"song","value":"七里香"}),
        ));
        let sessions = vec![
            SessionSlice {
                session_id: "s1".to_string(),
                events: base,
            },
            SessionSlice {
                session_id: "s2".to_string(),
                events: branch_early,
            },
            SessionSlice {
                session_id: "s3".to_string(),
                events: branch_late,
            },
        ];
        let empty_current = vec![event(1, 400, "session_new", json!({}))];
        let stats = compute(&sessions, "current", &empty_current);
        assert_eq!(stats.session_count, 1);
        assert_eq!(stats.total_requests, 2);
        assert!(song(&stats, "晴天").is_some());
        assert!(song(&stats, "七里香").is_some());
        assert!(song(&stats, "稻香").is_none());
    }
}
