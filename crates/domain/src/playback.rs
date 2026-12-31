use serde::Serialize;
use serde_json::Value;

use crate::reducer::StoredEvent;
use crate::state::State;

pub const PLAYBACK_CONTRACT_VERSION: u32 = 1;
pub const PLAYBACK_POSITION_TTL_MS: i64 = 5_000;
pub const PLAYBACK_SEEK_TIMEOUT_MS: i64 = 2_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackCapabilities {
    pub audio_clock: bool,
    pub seek: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackPosition {
    pub item_id: Option<String>,
    pub song_id: Option<String>,
    pub current_time_ms: Option<i64>,
    pub duration_ms: Option<u64>,
    pub position_source: &'static str,
    pub observed_at_ms: i64,
    pub seek_generation: u64,
    pub stale: bool,
    pub seek_supported: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackPositionState {
    pub item_id: Option<String>,
    pub current_time_ms: Option<i64>,
    pub duration_ms: Option<u64>,
    pub position_source: &'static str,
    pub observed_at_ms: Option<i64>,
    pub seek_generation: u64,
    pub pending_seek_target_ms: Option<u64>,
    pub pending_seek_requested_at_ms: Option<i64>,
    pub pending_seek_generation: Option<u64>,
    pub active: bool,
}

impl Default for PlaybackPositionState {
    fn default() -> Self {
        Self {
            item_id: None,
            current_time_ms: None,
            duration_ms: None,
            position_source: "unknown",
            observed_at_ms: None,
            seek_generation: 0,
            pending_seek_target_ms: None,
            pending_seek_requested_at_ms: None,
            pending_seek_generation: None,
            active: false,
        }
    }
}

pub(crate) fn clamp_time_ms(value: i64, duration_ms: Option<u64>) -> i64 {
    let value = value.max(0);
    duration_ms
        .map(|duration| value.min(i64::try_from(duration).unwrap_or(i64::MAX)))
        .unwrap_or(value)
}

pub fn apply_event(state: &mut State, event: &StoredEvent) {
    match event.kind.as_str() {
        "playback_position" => apply_position_event(state, event),
        "playback_seek" => apply_seek_event(state, event),
        _ => {}
    }
}

fn apply_position_event(state: &mut State, event: &StoredEvent) {
    let Some(item_id) = event.p.get("itemId").and_then(Value::as_str) else {
        return;
    };
    let Some(current_time_ms) = event.p.get("currentTimeMs").and_then(integer_value) else {
        return;
    };
    let Some(position_source) = event.p.get("positionSource").and_then(Value::as_str) else {
        return;
    };
    if position_source != "audio-clock" {
        return;
    }
    let duration_ms = event
        .p
        .get("durationMs")
        .and_then(unsigned_value)
        .filter(|duration| *duration > 0);
    let observed_at_ms = event
        .p
        .get("observedAtMs")
        .and_then(integer_value)
        .unwrap_or(event.t)
        .max(0);
    let seek_generation = event.p.get("seekGeneration").and_then(unsigned_value);
    let _ = state.record_playback_position(
        item_id,
        current_time_ms,
        duration_ms,
        position_source,
        observed_at_ms,
        seek_generation,
    );
}

fn apply_seek_event(state: &mut State, event: &StoredEvent) {
    let Some(item_id) = event.p.get("itemId").and_then(Value::as_str) else {
        return;
    };
    let Some(target_time_ms) = event
        .p
        .get("targetTimeMs")
        .and_then(integer_value)
        .or_else(|| event.p.get("currentTimeMs").and_then(integer_value))
    else {
        return;
    };
    state.sync_playback_position();
    if let Some(expected_generation) = event.p.get("seekGeneration").and_then(unsigned_value) {
        if expected_generation != state.playback.seek_generation {
            return;
        }
    }
    let requested_at_ms = event
        .p
        .get("requestedAtMs")
        .and_then(integer_value)
        .unwrap_or(event.t)
        .max(0);
    let _ = state.request_playback_seek(item_id, target_time_ms, requested_at_ms);
}

fn integer_value(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        .or_else(|| {
            value
                .as_f64()
                .filter(|number| number.is_finite())
                .map(|number| number.trunc() as i64)
        })
}

fn unsigned_value(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| {
            value
                .as_i64()
                .filter(|number| *number >= 0)
                .map(|number| number as u64)
        })
        .or_else(|| {
            value
                .as_f64()
                .filter(|number| number.is_finite() && *number >= 0.0)
                .map(|number| number.trunc() as u64)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{BreakState, Item, ItemKind, SongTimer, Status};
    use serde_json::json;

    fn current_item(item_id: &str, song_id: Option<&str>) -> Item {
        Item {
            item_id: item_id.to_string(),
            kind: ItemKind::Song,
            value: "晴天".to_string(),
            title: "晴天".to_string(),
            nick: None,
            source: "test".to_string(),
            at: 1_000,
            song_id: song_id.map(str::to_string),
            suspended_at: None,
        }
    }

    fn singing_state(item_id: &str) -> State {
        let mut state = State::initial(json!({}));
        state.status = Status::Singing;
        state.song = SongTimer {
            started_at: Some(1_000),
            paused_acc: 0,
            pause_start: None,
        };
        state.current = Some(current_item(item_id, Some("song-1")));
        state.queue = vec![current_item(item_id, Some("song-1"))];
        state.sync_playback_position();
        state
    }

    fn stored_event(kind: &str, t: i64, p: Value) -> StoredEvent {
        StoredEvent {
            seq: 1,
            t,
            kind: kind.to_string(),
            p,
        }
    }

    #[test]
    fn queued_state_reports_unknown_position_and_unknown_duration() {
        let mut state = State::initial(json!({}));
        state.current = Some(current_item("q_1", Some("song-1")));
        state.queue = vec![current_item("q_1", Some("song-1"))];
        state.sync_playback_position();

        let clock = state.playback_clock(5_000, None);
        assert!(!clock.confirmed);
        assert_eq!(clock.current_time_ms, 0);
        assert_eq!(clock.duration_ms, None);
        assert_eq!(clock.position_source, "unknown");
        assert_eq!(clock.position.current_time_ms, None);
        assert_eq!(clock.position.position_source, "unknown");
        assert!(!clock.position.stale);
        assert_eq!(clock.position.song_id.as_deref(), Some("song-1"));
        assert_eq!(clock.contract_version, PLAYBACK_CONTRACT_VERSION);
        assert_eq!(clock.capabilities, PlaybackCapabilities::default());
        assert!(!clock.capabilities.audio_clock);
        assert!(!clock.capabilities.seek);
    }

    #[test]
    fn host_clock_tracks_play_pause_resume_and_never_claims_audio_clock() {
        let mut state = singing_state("q_1");
        state.song.started_at = Some(5_000);
        state.song.paused_acc = 1_000;

        let playing = state.playback_clock(10_000, Some(269_000));
        assert!(playing.confirmed);
        assert_eq!(playing.current_time_ms, 4_000);
        assert_eq!(playing.duration_ms, Some(269_000));
        assert_eq!(playing.position_source, "host-clock");
        assert_eq!(playing.position.position_source, "host-clock");
        assert_eq!(playing.position.current_time_ms, Some(4_000));
        assert_eq!(playing.position.observed_at_ms, 10_000);
        assert!(!playing.stale);
        assert_ne!(playing.position_source, "audio-clock");
        assert!(!playing.seek_supported);
        assert_eq!(playing.seek_reason, "no-audio-player-integration");

        state.status = Status::Break;
        state.break_state = BreakState {
            started_at: Some(8_000),
            resume_to: Status::Singing,
        };
        state.song.pause_start = Some(8_000);
        state.song.paused_acc = 500;
        let paused = state.playback_clock(20_000, Some(269_000));
        assert!(paused.paused);
        assert_eq!(paused.current_time_ms, 2_500);
        assert_eq!(paused.position.current_time_ms, Some(2_500));

        state.status = Status::Singing;
        state.song.pause_start = None;
        state.song.paused_acc = 12_500;
        let resumed = state.playback_clock(25_000, Some(269_000));
        assert!(!resumed.paused);
        assert_eq!(resumed.current_time_ms, 7_500);

        let clamped = state.playback_clock(25_000, Some(6_000));
        assert_eq!(clamped.current_time_ms, 6_000);
        assert_eq!(clamped.position.current_time_ms, Some(6_000));
        state.song.started_at = Some(3_000);
        state.song.paused_acc = 0;
        let unknown = state.playback_clock(300_000, None);
        assert_eq!(unknown.current_time_ms, 297_000);
        assert_eq!(unknown.duration_ms, None);
        assert_eq!(unknown.position.current_time_ms, Some(297_000));
    }

    #[test]
    fn audio_clock_extrapolates_freezes_and_marks_stale_after_ttl() {
        let mut state = singing_state("q_1");
        let generation = state.playback.seek_generation;
        assert!(state
            .record_playback_position(
                "q_1",
                10_000,
                Some(269_000),
                "audio-clock",
                100_000,
                Some(generation),
            )
            .unwrap());

        let live = state.playback_clock(102_000, Some(269_000));
        assert!(live.confirmed);
        assert_eq!(live.position_source, "audio-clock");
        assert_eq!(live.current_time_ms, 12_000);
        assert_eq!(live.position.position_source, "audio-clock");
        assert_eq!(live.position.current_time_ms, Some(10_000));
        assert_eq!(live.position.observed_at_ms, 100_000);
        assert_eq!(live.position.seek_generation, generation);
        assert!(!live.stale);

        state.status = Status::Break;
        state.break_state = BreakState {
            started_at: Some(102_000),
            resume_to: Status::Singing,
        };
        state.song.pause_start = Some(102_000);
        let paused = state.playback_clock(103_000, Some(269_000));
        assert!(paused.paused);
        assert_eq!(paused.current_time_ms, 10_000);
        assert_eq!(paused.position.current_time_ms, Some(10_000));
        assert!(!paused.stale);

        let expired = state.playback_clock(105_001, Some(269_000));
        assert!(expired.stale);
        assert!(expired.position.stale);
        assert_eq!(expired.current_time_ms, 10_000);
        assert_eq!(expired.position.current_time_ms, Some(10_000));

        state.status = Status::Singing;
        state.song.pause_start = None;
        assert!(state
            .record_playback_position(
                "q_1",
                268_000,
                Some(269_000),
                "audio-clock",
                110_000,
                Some(generation),
            )
            .unwrap());
        let clamped = state.playback_clock(115_000, Some(269_000));
        assert_eq!(clamped.current_time_ms, 269_000);
        assert_eq!(clamped.position.current_time_ms, Some(268_000));

        let unknown = state.playback_clock(115_000, None);
        assert_eq!(unknown.duration_ms, None);
        assert_eq!(unknown.position.duration_ms, None);
        assert_eq!(unknown.current_time_ms, 273_000);
    }

    #[test]
    fn audio_clock_unknown_duration_does_not_clamp_at_four_minutes() {
        let mut state = singing_state("q_1");
        let generation = state.playback.seek_generation;
        assert!(state
            .record_playback_position(
                "q_1",
                297_000,
                None,
                "audio-clock",
                299_000,
                Some(generation),
            )
            .unwrap());
        let clock = state.playback_clock(300_000, None);
        assert_eq!(clock.duration_ms, None);
        assert_eq!(clock.position.duration_ms, None);
        assert_eq!(clock.current_time_ms, 298_000);
        assert!(clock.current_time_ms > 240_000);
    }

    #[test]
    fn seek_increments_generation_drops_late_reports_and_times_out_stale() {
        let mut state = singing_state("q_1");
        let old_generation = state.playback.seek_generation;
        assert!(state
            .record_playback_position(
                "q_1",
                5_000,
                Some(269_000),
                "audio-clock",
                10_000,
                Some(old_generation),
            )
            .unwrap());

        let seek_generation = state.request_playback_seek("q_1", 30_000, 11_000).unwrap();
        assert_eq!(seek_generation, old_generation + 1);
        assert_eq!(state.playback.pending_seek_target_ms, Some(30_000));
        assert_eq!(state.playback.pending_seek_requested_at_ms, Some(11_000));
        assert_eq!(
            state.playback.pending_seek_generation,
            Some(seek_generation)
        );

        let pending = state.playback_clock(11_500, Some(269_000));
        assert_eq!(pending.current_time_ms, 6_500);
        assert!(!pending.stale);

        assert!(!state
            .record_playback_position(
                "q_1",
                25_000,
                Some(269_000),
                "audio-clock",
                12_000,
                Some(old_generation),
            )
            .unwrap());
        assert_eq!(state.playback.current_time_ms, Some(5_000));

        let before_timeout = state.playback_clock(12_999, Some(269_000));
        assert!(!before_timeout.stale);
        let timed_out = state.playback_clock(13_000, Some(269_000));
        assert!(timed_out.stale);
        assert!(timed_out.position.stale);
        assert_eq!(timed_out.current_time_ms, 5_000);
        assert_eq!(timed_out.position.current_time_ms, Some(5_000));

        assert!(state
            .record_playback_position(
                "q_1",
                30_000,
                Some(269_000),
                "audio-clock",
                13_000,
                Some(seek_generation),
            )
            .unwrap());
        assert_eq!(state.playback.pending_seek_target_ms, None);
        assert_eq!(state.playback.pending_seek_requested_at_ms, None);
        assert_eq!(state.playback.pending_seek_generation, None);
        let confirmed = state.playback_clock(14_000, Some(269_000));
        assert!(!confirmed.stale);
        assert_eq!(confirmed.current_time_ms, 31_000);
    }

    #[test]
    fn stale_item_is_rejected_and_replacement_or_stop_clears_position() {
        let mut state = singing_state("q_1");
        let generation = state.playback.seek_generation;
        assert!(state
            .record_playback_position(
                "q_1",
                4_000,
                Some(269_000),
                "audio-clock",
                10_000,
                Some(generation),
            )
            .unwrap());
        assert_eq!(
            state.record_playback_position(
                "q_old",
                4_000,
                Some(269_000),
                "audio-clock",
                10_000,
                None,
            ),
            Err("stale-item")
        );
        assert_eq!(
            state
                .record_playback_position("q_1", 4_000, Some(269_000), "host-clock", 10_000, None,),
            Err("invalid-position-source")
        );

        state.request_playback_seek("q_1", 20_000, 11_000).unwrap();
        let before_replace = state.playback.seek_generation;
        state.current = Some(current_item("q_2", Some("song-2")));
        state.queue = vec![current_item("q_2", Some("song-2"))];
        state.sync_playback_position();
        assert_eq!(state.playback.seek_generation, before_replace + 1);
        assert_eq!(state.playback.item_id.as_deref(), Some("q_2"));
        assert_eq!(state.playback.current_time_ms, None);
        assert_eq!(state.playback.position_source, "unknown");
        assert_eq!(state.playback.pending_seek_target_ms, None);

        let after_replace = state.playback_clock(12_000, Some(269_000));
        assert_eq!(after_replace.position_source, "host-clock");
        assert_eq!(after_replace.current_time_ms, 11_000);
        assert_eq!(after_replace.position.current_time_ms, Some(11_000));

        let before_stop = state.playback.seek_generation;
        state.status = Status::Idle;
        state.ended_at = Some(12_500);
        state.sync_playback_position();
        assert_eq!(state.playback.seek_generation, before_stop + 1);
        assert_eq!(state.playback.current_time_ms, None);
        assert!(!state.playback.active);
        let stopped = state.playback_clock(13_000, Some(269_000));
        assert!(!stopped.confirmed);
        assert_eq!(stopped.current_time_ms, 0);
        assert_eq!(stopped.position_source, "unknown");
        assert_eq!(stopped.position.current_time_ms, None);
    }

    #[test]
    fn pause_and_resume_keep_audio_position_and_generation() {
        let mut state = singing_state("q_1");
        let generation = state.playback.seek_generation;
        state
            .record_playback_position(
                "q_1",
                6_000,
                Some(269_000),
                "audio-clock",
                10_000,
                Some(generation),
            )
            .unwrap();

        state.status = Status::Break;
        state.break_state = BreakState {
            started_at: Some(11_000),
            resume_to: Status::Singing,
        };
        state.song.pause_start = Some(11_000);
        state.sync_playback_position();
        assert_eq!(state.playback.seek_generation, generation);
        assert_eq!(state.playback.current_time_ms, Some(6_000));
        assert!(state.playback_clock(11_500, Some(269_000)).paused);

        state.status = Status::Singing;
        state.song.pause_start = None;
        state.sync_playback_position();
        assert_eq!(state.playback.seek_generation, generation);
        assert_eq!(state.playback.current_time_ms, Some(6_000));
        assert_eq!(
            state.playback_clock(11_500, Some(269_000)).position_source,
            "audio-clock"
        );
    }

    #[test]
    fn apply_event_handles_audio_clock_positions_and_seek_requests() {
        let mut state = singing_state("q_1");
        let generation = state.playback.seek_generation;

        apply_event(
            &mut state,
            &stored_event(
                "playback_position",
                1_000,
                json!({
                    "itemId": "q_1",
                    "currentTimeMs": 4_000,
                    "durationMs": 269_000,
                    "positionSource": "host-clock",
                    "observedAtMs": 1_000,
                    "seekGeneration": generation
                }),
            ),
        );
        assert_eq!(state.playback.current_time_ms, None);
        assert_eq!(state.playback.position_source, "unknown");

        apply_event(
            &mut state,
            &stored_event(
                "playback_position",
                2_000,
                json!({
                    "itemId": "q_1",
                    "currentTimeMs": 4_000,
                    "durationMs": 269_000,
                    "positionSource": "audio-clock",
                    "observedAtMs": 2_000,
                    "seekGeneration": generation
                }),
            ),
        );
        assert_eq!(state.playback.current_time_ms, Some(4_000));
        assert_eq!(state.playback.position_source, "audio-clock");

        apply_event(
            &mut state,
            &stored_event(
                "playback_seek",
                3_000,
                json!({
                    "itemId": "q_1",
                    "targetTimeMs": 20_000,
                    "requestedAtMs": 3_000,
                    "seekGeneration": generation
                }),
            ),
        );
        assert_eq!(state.playback.pending_seek_target_ms, Some(20_000));
        let seek_generation = state.playback.seek_generation;
        assert_eq!(seek_generation, generation + 1);

        apply_event(
            &mut state,
            &stored_event(
                "playback_position",
                4_000,
                json!({
                    "itemId": "q_1",
                    "currentTimeMs": 9_000,
                    "durationMs": 269_000,
                    "positionSource": "audio-clock",
                    "observedAtMs": 4_000,
                    "seekGeneration": generation
                }),
            ),
        );
        assert_eq!(state.playback.current_time_ms, Some(4_000));

        apply_event(
            &mut state,
            &stored_event(
                "playback_position",
                4_500,
                json!({
                    "itemId": "q_1",
                    "currentTimeMs": 20_000,
                    "durationMs": 269_000,
                    "positionSource": "audio-clock",
                    "observedAtMs": 4_500,
                    "seekGeneration": seek_generation
                }),
            ),
        );
        assert_eq!(state.playback.current_time_ms, Some(20_000));
        assert_eq!(state.playback.pending_seek_target_ms, None);
    }

    #[test]
    fn seek_requires_matching_item_and_confirmed_playback() {
        let mut state = State::initial(json!({}));
        state.current = Some(current_item("q_1", None));
        state.queue = vec![current_item("q_1", None)];
        state.sync_playback_position();
        assert_eq!(
            state.request_playback_seek("q_1", 5_000, 1_000),
            Err("not-playing")
        );

        let mut state = singing_state("q_1");
        assert_eq!(
            state.request_playback_seek("q_old", 5_000, 1_000),
            Err("stale-item")
        );
    }
}
