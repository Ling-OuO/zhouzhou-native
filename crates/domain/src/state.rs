use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn default_resume_to() -> Status {
    Status::Idle
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Idle,
    Singing,
    #[serde(rename = "break")]
    Break,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Song,
    Blindbox,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Badge {
    #[serde(default)]
    pub name: String,
    #[serde(serialize_with = "serialize_js_number")]
    pub level: f64,
}

fn serialize_js_number<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    if value.is_finite()
        && value.fract() == 0.0
        && *value >= i64::MIN as f64
        && *value <= i64::MAX as f64
    {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub item_id: String,
    pub kind: ItemKind,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub song_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub request_id: String,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub badge: Option<Badge>,
    pub kind: ItemKind,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub full: bool,
    #[serde(default)]
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dup: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sung {
    pub item_id: String,
    pub title: String,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub ms: i64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongTimer {
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub paused_acc: i64,
    #[serde(default)]
    pub pause_start: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Total {
    #[serde(default)]
    pub acc: i64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakState {
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default = "default_resume_to")]
    pub resume_to: Status,
}

impl Default for BreakState {
    fn default() -> Self {
        Self {
            started_at: None,
            resume_to: Status::Idle,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Pool {
    #[serde(default)]
    pub drawn: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Reveal {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub roll: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub ended_at: Option<i64>,
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub x: i64,
    #[serde(rename = "N", default)]
    pub n: i64,
    #[serde(default)]
    pub queue: Vec<Item>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suspended: Vec<Item>,
    #[serde(default)]
    pub pending: Vec<Request>,
    #[serde(default)]
    pub current: Option<Item>,
    #[serde(default)]
    pub sung: Vec<Sung>,
    #[serde(default)]
    pub song: SongTimer,
    #[serde(default)]
    pub total: Total,
    #[serde(rename = "break", default)]
    pub break_state: BreakState,
    #[serde(default)]
    pub pool: Pool,
    #[serde(default)]
    pub reveal: Option<Reveal>,
    #[serde(default)]
    pub last_seq: i64,
    #[serde(default)]
    pub undone: Vec<i64>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub settings: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackConfirmation {
    pub confirmed: bool,
    pub state: Status,
    pub item_id: Option<String>,
    pub started_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackClock {
    pub confirmed: bool,
    pub state: Status,
    pub item_id: Option<String>,
    pub started_at: Option<i64>,
    pub paused: bool,
    pub current_time_ms: i64,
    pub duration_ms: Option<u64>,
    pub position_source: &'static str,
    pub observed_at_ms: i64,
    pub seek_supported: bool,
    pub seek_reason: &'static str,
}

impl State {
    pub fn initial(settings: Value) -> Self {
        Self {
            session_id: None,
            started_at: None,
            hidden: false,
            ended_at: None,
            status: Status::Idle,
            x: 0,
            n: 0,
            queue: Vec::new(),
            suspended: Vec::new(),
            pending: Vec::new(),
            current: None,
            sung: Vec::new(),
            song: SongTimer::default(),
            total: Total::default(),
            break_state: BreakState::default(),
            pool: Pool::default(),
            reveal: None,
            last_seq: 0,
            undone: Vec::new(),
            locked: false,
            settings,
        }
    }

    pub(crate) fn sync_current(&mut self) {
        self.current = self.queue.first().cloned();
    }

    fn playback_active(&self) -> bool {
        if self.ended_at.is_some_and(|ended| ended != 0) {
            return false;
        }
        match self.status {
            Status::Singing => true,
            Status::Break => self.break_state.resume_to == Status::Singing,
            Status::Idle => false,
        }
    }

    pub fn playback_confirmation(&self) -> PlaybackConfirmation {
        let active = self.playback_active();
        PlaybackConfirmation {
            confirmed: active && self.current.is_some() && self.song.started_at.is_some(),
            state: self.status,
            item_id: self.current.as_ref().map(|item| item.item_id.clone()),
            started_at: self.song.started_at,
        }
    }

    pub fn playback_clock(&self, now: i64, duration_ms: Option<u64>) -> PlaybackClock {
        let confirmation = self.playback_confirmation();
        let paused = confirmation.confirmed && self.status == Status::Break;
        let elapsed = if confirmation.confirmed {
            let started_at = self.song.started_at.unwrap_or(now);
            let end = self.song.pause_start.unwrap_or(now);
            end.saturating_sub(started_at)
                .saturating_sub(self.song.paused_acc)
                .max(0)
        } else {
            0
        };
        let duration_ms = duration_ms.filter(|duration| *duration > 0);
        let current_time_ms = duration_ms
            .map(|duration| elapsed.min(i64::try_from(duration).unwrap_or(i64::MAX)))
            .unwrap_or(elapsed);
        PlaybackClock {
            confirmed: confirmation.confirmed,
            state: confirmation.state,
            item_id: confirmation.item_id,
            started_at: confirmation.started_at,
            paused,
            current_time_ms,
            duration_ms,
            position_source: if confirmation.confirmed {
                "host-clock"
            } else {
                "unknown"
            },
            observed_at_ms: now,
            seek_supported: false,
            seek_reason: "no-audio-player-integration",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Song {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct SongLibrary {
    #[serde(default)]
    pub songs: Vec<Song>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn current_item() -> Item {
        Item {
            item_id: "q_1".to_string(),
            kind: ItemKind::Song,
            value: "晴天".to_string(),
            title: "晴天".to_string(),
            nick: None,
            source: "test".to_string(),
            at: 1_000,
            song_id: None,
            suspended_at: None,
        }
    }

    fn state_with_current(status: Status) -> State {
        let mut state = State::initial(json!({}));
        state.status = status;
        state.current = Some(current_item());
        state.queue = vec![current_item()];
        state
    }

    #[test]
    fn playback_clock_is_not_confirmed_for_queued_or_ended_state() {
        let mut state = state_with_current(Status::Idle);
        let queued = state.playback_clock(5_000, Some(269_000));
        assert!(!queued.confirmed);
        assert_eq!(queued.current_time_ms, 0);
        assert_eq!(queued.duration_ms, Some(269_000));
        assert_eq!(queued.position_source, "unknown");
        assert!(!queued.seek_supported);
        assert_eq!(queued.seek_reason, "no-audio-player-integration");

        state.status = Status::Singing;
        state.song.started_at = Some(2_000);
        state.ended_at = Some(4_000);
        let ended = state.playback_clock(10_000, Some(269_000));
        assert!(!ended.confirmed);
        assert_eq!(ended.current_time_ms, 0);
        assert!(!ended.paused);
        assert_eq!(ended.position_source, "unknown");
        assert!(!state.playback_confirmation().confirmed);
    }

    #[test]
    fn playback_clock_tracks_play_pause_resume_and_duration_clamp() {
        let mut state = state_with_current(Status::Singing);
        state.song.started_at = Some(5_000);
        state.song.paused_acc = 1_000;
        let playing = state.playback_clock(10_000, Some(269_000));
        assert!(playing.confirmed);
        assert!(!playing.paused);
        assert_eq!(playing.current_time_ms, 4_000);
        assert_eq!(playing.duration_ms, Some(269_000));
        assert_eq!(playing.position_source, "host-clock");
        assert_eq!(playing.observed_at_ms, 10_000);

        state.status = Status::Break;
        state.break_state.resume_to = Status::Singing;
        state.song.pause_start = Some(8_000);
        state.song.paused_acc = 500;
        let paused = state.playback_clock(20_000, Some(269_000));
        assert!(paused.confirmed);
        assert!(paused.paused);
        assert_eq!(paused.current_time_ms, 2_500);
        assert_eq!(paused.position_source, "host-clock");

        state.status = Status::Singing;
        state.song.pause_start = None;
        state.song.paused_acc = 12_500;
        let resumed = state.playback_clock(25_000, Some(269_000));
        assert!(resumed.confirmed);
        assert!(!resumed.paused);
        assert_eq!(resumed.current_time_ms, 7_500);

        let clamped = state.playback_clock(25_000, Some(6_000));
        assert_eq!(clamped.current_time_ms, 6_000);
        let unknown = state.playback_clock(25_000, None);
        assert_eq!(unknown.current_time_ms, 7_500);
        assert_eq!(unknown.duration_ms, None);
    }
}
