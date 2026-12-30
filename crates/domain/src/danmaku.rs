use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    js,
    reducer::PendingEvent,
    state::{Badge, ItemKind, State},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKindWire {
    Song,
    Blindbox,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedCommand {
    pub kind: ItemKindWire,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decision {
    Auto,
    Pending,
    Ignored,
    Duplicate,
    RoomNotAllowed,
    Locked,
    PerUserCap,
    DuplicateSong,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteResult {
    pub decision: Decision,
    pub events: Vec<PendingEvent>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DanmakuInput {
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub badge: Option<Badge>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub ts: Option<i64>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub room_id: Option<Value>,
}

#[derive(Clone, Debug)]
struct SeenEntry {
    key: String,
    at: i64,
}

#[derive(Debug, Default)]
pub struct DanmakuRouter {
    seen: VecDeque<SeenEntry>,
    rid_seq: u64,
}

fn clip(value: &str) -> String {
    js::slice_utf16(value.trim(), 40)
}

pub fn parse_command(text: &str) -> Option<ParsedCommand> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(after) = trimmed.strip_prefix("排队") {
        let after = after.trim_start();
        if let Some(middle) = after.strip_suffix("盲盒") {
            let middle = middle.trim();
            if !middle.is_empty() {
                return Some(ParsedCommand {
                    kind: ItemKindWire::Blindbox,
                    value: clip(middle),
                });
            }
        }
        let rest = after.trim();
        if !rest.is_empty() && rest != "盲盒" {
            return Some(ParsedCommand {
                kind: ItemKindWire::Song,
                value: clip(rest),
            });
        }
        return None;
    }
    if let Some(after) = trimmed.strip_prefix('排') {
        let rest = after.trim();
        if !rest.is_empty() {
            return Some(ParsedCommand {
                kind: ItemKindWire::Song,
                value: clip(rest),
            });
        }
    }
    None
}

fn setting<'a>(settings: &'a Value, key: &str) -> Option<&'a Value> {
    settings.get(key)
}

fn setting_number(settings: &Value, key: &str, fallback: f64) -> f64 {
    match setting(settings, key) {
        None | Some(Value::Null) => fallback,
        value => js::number(value),
    }
}

fn normalized_song(value: &str) -> String {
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

impl DanmakuRouter {
    pub fn new() -> Self {
        Self::default()
    }

    fn request_id(&mut self, now: i64) -> String {
        let suffix = self.rid_seq;
        self.rid_seq += 1;
        format!("r{}{}", js::base36(now.max(0) as u64), js::base36(suffix))
    }

    fn remember(&mut self, key: String, now: i64) {
        if let Some(entry) = self.seen.iter_mut().find(|entry| entry.key == key) {
            entry.at = now;
        } else {
            self.seen.push_back(SeenEntry { key, at: now });
        }
        if self.seen.len() > 200 {
            self.seen.pop_front();
        }
    }

    fn last_seen(&self, key: &str) -> Option<i64> {
        self.seen
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.at)
    }

    pub fn route(
        &mut self,
        input: &DanmakuInput,
        settings: &Value,
        state: &State,
        now: i64,
    ) -> RouteResult {
        let allowed = setting(settings, "anchor").and_then(|anchor| anchor.get("roomId"));
        if let Some(allowed) = allowed.filter(|value| js::truthy(Some(value))) {
            if let Some(room_id) = input
                .room_id
                .as_ref()
                .filter(|value| js::truthy(Some(value)))
            {
                if js::string(Some(room_id)) != js::string(Some(allowed)) {
                    return RouteResult {
                        decision: Decision::RoomNotAllowed,
                        events: vec![],
                    };
                }
            }
        }
        if state.locked || setting(settings, "acceptRequests") == Some(&Value::Bool(false)) {
            return RouteResult {
                decision: Decision::Locked,
                events: vec![],
            };
        }
        let Some(command) = parse_command(&input.text) else {
            return RouteResult {
                decision: Decision::Ignored,
                events: vec![],
            };
        };
        let kind = match command.kind {
            ItemKindWire::Song => "song",
            ItemKindWire::Blindbox => "blindbox",
        };
        let key = format!(
            "{}\0{}:{}",
            input.nick.as_deref().unwrap_or(""),
            kind,
            command.value
        );
        if let Some(last) = self.last_seen(&key).filter(|last| *last != 0) {
            if now - last < 3000 {
                return RouteResult {
                    decision: Decision::Duplicate,
                    events: vec![],
                };
            }
        }
        self.remember(key, now);

        let nick = js::slice_utf16(input.nick.as_deref().unwrap_or(""), 40);
        let badge = input.badge.as_ref().filter(|badge| badge.level.is_finite());
        let mut base = json!({
            "nick": nick,
            "badge": badge,
            "kind": kind,
            "value": command.value,
            "source": input.source,
            "ts": input.ts.unwrap_or(now)
        });

        let queue_max = setting_number(settings, "queueMax", 0.0);
        let full = queue_max > 0.0 && state.queue.len() as f64 >= queue_max;
        let all = || {
            state
                .queue
                .iter()
                .map(|item| {
                    (
                        item.kind,
                        item.nick.clone(),
                        if item.title.is_empty() {
                            item.value.clone()
                        } else {
                            item.title.clone()
                        },
                    )
                })
                .chain(state.pending.iter().map(|request| {
                    (
                        request.kind,
                        request.nick.clone(),
                        if request.value.is_empty() {
                            String::new()
                        } else {
                            request.value.clone()
                        },
                    )
                }))
                .collect::<Vec<_>>()
        };
        let per_user = setting_number(settings, "perUserQueueMax", 3.0);
        if per_user > 0.0
            && !nick.is_empty()
            && all()
                .iter()
                .filter(|(_, candidate, _)| candidate.as_deref().unwrap_or("") == nick)
                .count() as f64
                >= per_user
        {
            return RouteResult {
                decision: Decision::PerUserCap,
                events: vec![],
            };
        }

        let duplicate_policy = match setting(settings, "duplicatePolicy") {
            Some(value) if js::truthy(Some(value)) => js::string(Some(value)),
            _ => "allow".to_string(),
        };
        if duplicate_policy != "allow" && command.kind == ItemKindWire::Song {
            let mine = normalized_song(&command.value);
            if !mine.is_empty()
                && all().iter().any(|(item_kind, _, title)| {
                    *item_kind == ItemKind::Song && normalized_song(title) == mine
                })
            {
                if duplicate_policy == "reject" {
                    return RouteResult {
                        decision: Decision::DuplicateSong,
                        events: vec![],
                    };
                }
                base["dup"] = Value::Bool(true);
            }
        }

        let review_enabled = setting(settings, "reviewEnabled") != Some(&Value::Bool(false));
        let auto_approve = || {
            let threshold = setting_number(settings, "autoApproveLevel", 5.0);
            let fan_only = js::truthy(setting(settings, "autoApproveFanClubOnly"));
            setting(settings, "autoApproveEnabled") != Some(&Value::Bool(false))
                && badge.is_some_and(|badge| {
                    threshold < 999.0
                        && badge.level >= threshold
                        && (!fan_only || badge.level > 0.0)
                })
        };
        base["requestId"] = Value::String(self.request_id(now));
        if !full && (!review_enabled || auto_approve()) {
            RouteResult {
                decision: Decision::Auto,
                events: vec![PendingEvent {
                    kind: "request_auto".to_string(),
                    p: base,
                }],
            }
        } else {
            base["full"] = Value::Bool(full);
            RouteResult {
                decision: Decision::Pending,
                events: vec![PendingEvent {
                    kind: "request_in".to_string(),
                    p: base,
                }],
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_song_and_blindbox_commands() {
        assert_eq!(
            parse_command("  排队   晴天  "),
            Some(ParsedCommand {
                kind: ItemKindWire::Song,
                value: "晴天".to_string()
            })
        );
        assert_eq!(
            parse_command("排队 周杰伦 盲盒"),
            Some(ParsedCommand {
                kind: ItemKindWire::Blindbox,
                value: "周杰伦".to_string()
            })
        );
        assert_eq!(
            parse_command("排 稻香"),
            Some(ParsedCommand {
                kind: ItemKindWire::Song,
                value: "稻香".to_string()
            })
        );
        assert!(parse_command("排队盲盒").is_none());
        assert!(parse_command("聊天 排队").is_none());
    }

    #[test]
    fn routes_fan_club_request_as_auto() {
        let mut router = DanmakuRouter::new();
        let input = DanmakuInput {
            nick: Some("小舟".into()),
            badge: Some(Badge {
                name: "粉丝团".into(),
                level: 6.0,
            }),
            text: "排队 晴天".into(),
            ts: Some(50),
            source: "dyhub".into(),
            room_id: Some(json!("123")),
        };
        let result = router.route(
            &input,
            &json!({"anchor":{"roomId":"123"},"autoApproveLevel":5}),
            &State::initial(json!({})),
            100,
        );
        assert_eq!(result.decision, Decision::Auto);
        assert_eq!(result.events[0].kind, "request_auto");
        assert_eq!(result.events[0].p["requestId"], "r2s0");
    }

    fn song_request() -> DanmakuInput {
        DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 晴天".into(),
            ..Default::default()
        }
    }

    fn queued_song() -> crate::state::Item {
        serde_json::from_value(json!({
            "itemId": "q1", "kind": "song", "nick": "小舟", "title": "稻香"
        }))
        .unwrap()
    }

    #[test]
    fn paused_requests_do_not_block_retries_after_reopening() {
        let mut router = DanmakuRouter::new();
        let input = song_request();
        let state = State::initial(json!({}));
        let paused = json!({"acceptRequests": false, "reviewEnabled": false});
        let result = router.route(&input, &paused, &state, 1000);
        assert_eq!(result.decision, Decision::Locked);
        assert!(result.events.is_empty());
        let reopened = router.route(&input, &json!({}), &state, 1001);
        assert_eq!(reopened.decision, Decision::Pending);
    }

    #[test]
    fn disabled_review_bypasses_badge_requirements_but_keeps_duplicate_checks() {
        let mut router = DanmakuRouter::new();
        let input = song_request();
        let mut state = State::initial(json!({}));
        let settings = json!({
            "reviewEnabled": false, "autoApproveEnabled": false, "autoApproveLevel": 999,
            "autoApproveFanClubOnly": true, "duplicatePolicy": "reject"
        });
        let result = router.route(&input, &settings, &state, 1000);
        assert_eq!(result.decision, Decision::Auto);
        assert_eq!(result.events[0].kind, "request_auto");
        let retry = router.route(&input, &settings, &state, 1001);
        assert_eq!(retry.decision, Decision::Duplicate);

        let mut song = queued_song();
        song.title = "晴 天！".into();
        state.queue.push(song);
        let result = router.route(&input, &settings, &state, 4000);
        assert_eq!(result.decision, Decision::DuplicateSong);
        assert!(result.events.is_empty());
    }

    #[test]
    fn full_queue_requires_review_even_for_eligible_viewers() {
        let mut state = State::initial(json!({}));
        state.queue.push(queued_song());
        let mut input = song_request();
        input.badge = Some(Badge {
            level: 6.0,
            ..Default::default()
        });
        for review in [false, true] {
            let settings = json!({"queueMax": 1, "reviewEnabled": review});
            let result = DanmakuRouter::new().route(&input, &settings, &state, 1000);
            assert_eq!(result.decision, Decision::Pending);
            assert_eq!(result.events[0].kind, "request_in");
            assert_eq!(result.events[0].p["full"], true);
        }
    }

    #[test]
    fn default_user_cap_counts_pending_and_queued_requests_and_zero_is_unlimited() {
        let mut state = State::initial(json!({}));
        state.queue.push(queued_song());
        let input = song_request();
        let mut settings = json!({"reviewEnabled": false});
        for id in ["r1", "r2"] {
            let result = DanmakuRouter::new().route(&input, &settings, &state, 1000);
            assert_eq!(result.decision, Decision::Auto);
            let pending = serde_json::from_value(json!({
                "requestId": id, "kind": "song", "nick": "小舟"
            }))
            .unwrap();
            state.pending.push(pending);
        }
        let capped = DanmakuRouter::new().route(&input, &settings, &state, 1000);
        assert_eq!(capped.decision, Decision::PerUserCap);
        assert!(capped.events.is_empty());
        settings["perUserQueueMax"] = json!(0);
        let unlimited = DanmakuRouter::new().route(&input, &settings, &state, 1000);
        assert_eq!(unlimited.decision, Decision::Auto);
    }

    #[test]
    fn duplicate_is_suppressed_for_three_seconds() {
        let mut router = DanmakuRouter::new();
        let input = DanmakuInput {
            nick: Some("小舟".into()),
            text: "排队 晴天".into(),
            source: "userscript".into(),
            ..Default::default()
        };
        let settings = json!({});
        let state = State::initial(json!({}));
        assert_eq!(
            router.route(&input, &settings, &state, 1000).decision,
            Decision::Pending
        );
        assert_eq!(
            router.route(&input, &settings, &state, 3999).decision,
            Decision::Duplicate
        );
        assert_eq!(
            router.route(&input, &settings, &state, 4000).decision,
            Decision::Pending
        );
    }
}
