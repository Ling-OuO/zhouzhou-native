use serde_json::Value;
use zhouzhou_domain::State;

pub(crate) fn playback_value(state: &State, state_value: &Value, now: i64) -> Value {
    let duration_ms = state_value
        .get("current")
        .and_then(|current| current.get("durationMs"))
        .and_then(Value::as_u64)
        .filter(|duration| *duration > 0);
    serde_json::to_value(state.playback_clock(now, duration_ms)).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use zhouzhou_domain::{Item, ItemKind, SongTimer, Status};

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

    fn singing_state() -> State {
        let mut state = State::initial(json!({}));
        state.status = Status::Singing;
        state.song = SongTimer {
            started_at: Some(5_000),
            paused_acc: 0,
            pause_start: None,
        };
        state.current = Some(current_item("q_1", Some("library-456")));
        state.queue = vec![current_item("q_1", Some("library-456"))];
        state.sync_playback_position();
        state
    }

    #[test]
    fn playback_value_exposes_nested_position_and_host_clock_boundary() {
        let state = singing_state();
        let state_value = json!({"current": {"durationMs": 269_000}});
        let value = playback_value(&state, &state_value, 8_000);
        assert_eq!(value["confirmed"], true);
        assert_eq!(value["currentTimeMs"], 3_000);
        assert_eq!(value["durationMs"], 269_000);
        assert_eq!(value["positionSource"], "host-clock");
        assert_ne!(value["positionSource"], "audio-clock");
        assert_eq!(value["contractVersion"], 1);
        assert_eq!(
            value["capabilities"],
            json!({"audioClock": false, "seek": false})
        );
        assert_eq!(value["position"]["itemId"], "q_1");
        assert_eq!(value["position"]["songId"], "library-456");
        assert_eq!(value["position"]["currentTimeMs"], 3_000);
        assert_eq!(value["position"]["durationMs"], 269_000);
        assert_eq!(value["position"]["positionSource"], "host-clock");
        assert_eq!(value["position"]["observedAtMs"], 8_000);
        assert_eq!(value["position"]["stale"], false);
        assert_eq!(value["position"]["seekSupported"], false);
    }

    #[test]
    fn playback_value_keeps_unknown_duration_null_without_four_minute_fallback() {
        let mut state = singing_state();
        state.song.started_at = Some(3_000);
        let state_value = json!({"current": {"durationMs": null}});
        let value = playback_value(&state, &state_value, 300_000);
        assert_eq!(value["durationMs"], Value::Null);
        assert_eq!(value["position"]["durationMs"], Value::Null);
        assert_eq!(value["currentTimeMs"], 297_000);
        assert_eq!(value["position"]["currentTimeMs"], 297_000);
        assert!(value["currentTimeMs"].as_i64().unwrap() > 240_000);
        assert_eq!(value["positionSource"], "host-clock");
    }

    #[test]
    fn playback_value_passes_through_audio_clock_position_without_claiming_capability() {
        let mut state = singing_state();
        let generation = state.playback.seek_generation;
        state
            .record_playback_position(
                "q_1",
                12_000,
                Some(269_000),
                "audio-clock",
                10_000,
                Some(generation),
            )
            .unwrap();
        let state_value = json!({"current": {"durationMs": 269_000}});
        let value = playback_value(&state, &state_value, 11_000);
        assert_eq!(value["positionSource"], "audio-clock");
        assert_eq!(value["currentTimeMs"], 13_000);
        assert_eq!(value["position"]["positionSource"], "audio-clock");
        assert_eq!(value["position"]["currentTimeMs"], 12_000);
        assert_eq!(value["position"]["observedAtMs"], 10_000);
        assert_eq!(value["position"]["stale"], false);
        assert_eq!(
            value["capabilities"],
            json!({"audioClock": false, "seek": false})
        );
        assert_eq!(value["seekSupported"], false);
    }
}
