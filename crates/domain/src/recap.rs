use serde_json::Value;

use crate::{js, State};

use super::reducer::Timers;

pub fn recap_markdown(state: &State, timers: &Timers, session_id: &str) -> String {
    let minutes = js::round(timers.total_ms as f64 / 60_000.0);
    let mut lines = vec![
        format!("# 舟粥电台 · 本场歌单 {session_id}"),
        String::new(),
        format!(
            "已唱 {} 首 · 纯唱 {} 分钟",
            state.sung.len(),
            minutes as i64
        ),
        String::new(),
    ];
    for (index, sung) in state.sung.iter().enumerate() {
        let seconds = js::round(sung.ms as f64 / 1000.0) as i64;
        lines.push(format!("{}. {}（{}s）", index + 1, sung.title, seconds));
    }
    lines.join("\n")
}

pub fn recap_markdown_value(session_id: &str, state: &Value, timers: &Value) -> String {
    let sung = state
        .get("sung")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total_ms = js::number(timers.get("totalMs"));
    let minutes = js::round(total_ms / 60_000.0) as i64;
    let mut lines = vec![
        format!("# 舟粥电台 · 本场歌单 {session_id}"),
        String::new(),
        format!("已唱 {} 首 · 纯唱 {} 分钟", sung.len(), minutes),
        String::new(),
    ];
    for (index, item) in sung.iter().enumerate() {
        let title = item.get("title").and_then(Value::as_str).unwrap_or("null");
        let seconds = js::round(js::number(item.get("ms")) / 1000.0) as i64;
        lines.push(format!("{}. {}（{}s）", index + 1, title, seconds));
    }
    lines.join("\n")
}
