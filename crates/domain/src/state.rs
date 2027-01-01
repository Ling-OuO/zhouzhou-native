use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::playback::{
    clamp_time_ms, PlaybackCapabilities, PlaybackPosition, PlaybackPositionState,
    PLAYBACK_CONTRACT_VERSION, PLAYBACK_POSITION_TTL_MS, PLAYBACK_SEEK_TIMEOUT_MS,
};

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_id: Option<String>,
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
    #[serde(skip)]
    pub playback: PlaybackPositionState,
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
    pub song_id: Option<String>,
    pub started_at: Option<i64>,
    pub paused: bool,
    pub current_time_ms: i64,
    pub duration_ms: Option<u64>,
    pub position_source: &'static str,
    pub observed_at_ms: i64,
    pub seek_generation: u64,
    pub stale: bool,
    pub seek_supported: bool,
    pub seek_reason: &'static str,
    pub contract_version: u32,
    pub capabilities: PlaybackCapabilities,
    pub position: PlaybackPosition,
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
            playback: PlaybackPositionState::default(),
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

    pub fn sync_playback_position(&mut self) {
        let item_id = self.current.as_ref().map(|item| item.item_id.clone());
        let active = self.playback_active() && self.current.is_some();
        if self.playback.item_id == item_id && self.playback.active == active {
            return;
        }
        self.playback.seek_generation = self.playback.seek_generation.saturating_add(1);
        self.playback.item_id = item_id;
        self.playback.active = active;
        self.playback.current_time_ms = None;
        self.playback.duration_ms = None;
        self.playback.position_source = "unknown";
        self.playback.observed_at_ms = None;
        self.playback.pending_seek_target_ms = None;
        self.playback.pending_seek_requested_at_ms = None;
        self.playback.pending_seek_generation = None;
    }

    pub fn record_playback_position(
        &mut self,
        item_id: &str,
        current_time_ms: i64,
        duration_ms: Option<u64>,
        position_source: &str,
        observed_at_ms: i64,
        seek_generation: Option<u64>,
    ) -> Result<bool, &'static str> {
        self.sync_playback_position();
        let current_matches = self.current.as_ref().map(|item| item.item_id.as_str())
            == Some(item_id)
            && self.playback.item_id.as_deref() == Some(item_id);
        if !current_matches {
            return Err("stale-item");
        }
        if position_source != "audio-clock" {
            return Err("invalid-position-source");
        }
        if !self.playback.active {
            return Err("not-playing");
        }
        if seek_generation.is_some_and(|generation| generation != self.playback.seek_generation) {
            return Ok(false);
        }
        let duration_ms = duration_ms.filter(|duration| *duration > 0);
        let current_time_ms = clamp_time_ms(current_time_ms, duration_ms);
        self.playback.item_id = Some(item_id.to_string());
        self.playback.current_time_ms = Some(current_time_ms);
        self.playback.duration_ms = duration_ms;
        self.playback.position_source = "audio-clock";
        self.playback.observed_at_ms = Some(observed_at_ms.max(0));
        self.playback.pending_seek_target_ms = None;
        self.playback.pending_seek_requested_at_ms = None;
        self.playback.pending_seek_generation = None;
        Ok(true)
    }

    pub fn request_playback_seek(
        &mut self,
        item_id: &str,
        target_time_ms: i64,
        requested_at_ms: i64,
    ) -> Result<u64, &'static str> {
        self.sync_playback_position();
        let current_matches = self.current.as_ref().map(|item| item.item_id.as_str())
            == Some(item_id)
            && self.playback.item_id.as_deref() == Some(item_id);
        if !current_matches {
            return Err("stale-item");
        }
        if !self.playback.active || !self.playback_confirmation().confirmed {
            return Err("not-playing");
        }
        let target_time_ms = clamp_time_ms(target_time_ms, self.playback.duration_ms);
        let generation = self.playback.seek_generation.saturating_add(1);
        self.playback.seek_generation = generation;
        self.playback.pending_seek_target_ms =
            Some(u64::try_from(target_time_ms).unwrap_or_default());
        self.playback.pending_seek_requested_at_ms = Some(requested_at_ms.max(0));
        self.playback.pending_seek_generation = Some(generation);
        Ok(generation)
    }

    pub fn playback_clock(&self, now: i64, duration_ms: Option<u64>) -> PlaybackClock {
        let confirmation = self.playback_confirmation();
        let paused = confirmation.confirmed && self.status == Status::Break;
        let duration_ms = duration_ms.filter(|duration| *duration > 0);
        let song_id = self
            .current
            .as_ref()
            .and_then(|item| item.song_id.clone())
            .filter(|song_id| !song_id.is_empty());
        let seek_generation = self.playback.seek_generation;
        let audio_matches = confirmation.confirmed
            && self.playback.active
            && self.playback.item_id == confirmation.item_id
            && self.playback.position_source == "audio-clock"
            && self.playback.current_time_ms.is_some()
            && self.playback.observed_at_ms.is_some();
        let pending_seek_timed_out = self.playback.pending_seek_generation == Some(seek_generation)
            && self
                .playback
                .pending_seek_requested_at_ms
                .is_some_and(|requested_at| {
                    now.saturating_sub(requested_at) >= PLAYBACK_SEEK_TIMEOUT_MS
                });
        let mut stale = false;
        let (current_time_ms, position_source, position_time_ms, position_observed_at_ms) =
            if audio_matches {
                let base = self.playback.current_time_ms.unwrap_or(0).max(0);
                let observed_at = self.playback.observed_at_ms.unwrap_or(now).max(0);
                let expired = now.saturating_sub(observed_at) > PLAYBACK_POSITION_TTL_MS;
                if pending_seek_timed_out || expired {
                    stale = true;
                    let value = clamp_time_ms(base, duration_ms);
                    (value, "audio-clock", Some(value), observed_at)
                } else if paused {
                    let value = clamp_time_ms(base, duration_ms);
                    (value, "audio-clock", Some(value), observed_at)
                } else {
                    let elapsed = now.saturating_sub(observed_at).max(0);
                    let effective = clamp_time_ms(base.saturating_add(elapsed), duration_ms);
                    let base = clamp_time_ms(base, duration_ms);
                    (effective, "audio-clock", Some(base), observed_at)
                }
            } else if confirmation.confirmed {
                if pending_seek_timed_out {
                    stale = true;
                    let frozen_at = self.playback.pending_seek_requested_at_ms.unwrap_or(now);
                    let value = clamp_time_ms(host_elapsed_ms(self, frozen_at), duration_ms);
                    (value, "host-clock", Some(value), now)
                } else {
                    let value = clamp_time_ms(host_elapsed_ms(self, now), duration_ms);
                    (value, "host-clock", Some(value), now)
                }
            } else {
                (0, "unknown", None, now)
            };
        let position = PlaybackPosition {
            item_id: confirmation.item_id.clone(),
            song_id: song_id.clone(),
            current_time_ms: position_time_ms,
            duration_ms,
            position_source,
            observed_at_ms: position_observed_at_ms,
            seek_generation,
            stale,
            seek_supported: false,
        };
        PlaybackClock {
            confirmed: confirmation.confirmed,
            state: confirmation.state,
            item_id: confirmation.item_id,
            song_id,
            started_at: confirmation.started_at,
            paused,
            current_time_ms,
            duration_ms,
            position_source,
            observed_at_ms: now,
            seek_generation,
            stale,
            seek_supported: false,
            seek_reason: "no-audio-player-integration",
            contract_version: PLAYBACK_CONTRACT_VERSION,
            capabilities: PlaybackCapabilities::default(),
            position,
        }
    }
}

fn host_elapsed_ms(state: &State, at: i64) -> i64 {
    if !state.playback_confirmation().confirmed {
        return 0;
    }
    let started_at = state.song.started_at.unwrap_or(at);
    let end = state.song.pause_start.unwrap_or(at);
    end.saturating_sub(started_at)
        .saturating_sub(state.song.paused_acc)
        .max(0)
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
