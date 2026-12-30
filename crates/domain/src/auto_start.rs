use serde_json::Value;

use crate::{js, State};

pub fn should_auto_start(state: &State, danmaku: Option<&Value>, settings: &Value) -> bool {
    if settings.get("autoStartOnLive") == Some(&Value::Bool(false)) {
        return false;
    }
    let Some(danmaku) = danmaku else {
        return false;
    };
    if danmaku.get("status").and_then(Value::as_str) != Some("live") {
        return false;
    }
    if state.started_at.is_some_and(|value| value != 0) && state.ended_at.is_none() {
        return false;
    }
    let d_started = js::number(danmaku.get("startedAt"));
    if let Some(ended_at) = state.ended_at.filter(|value| *value != 0) {
        return d_started > ended_at as f64;
    }
    let blocked = js::number(settings.get("autoStartBlockedAt"));
    if blocked != 0.0 && !blocked.is_nan() {
        return d_started > blocked;
    }
    true
}
