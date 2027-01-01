use std::collections::VecDeque;

use serde_json::{json, Value};
use zhouzhou_domain::{
    danmaku::{ItemKindWire, RouteResult},
    js, DanmakuInput, Decision, ItemKind, ParsedCommand, State, StoredEvent,
};

use super::CoreRuntime;

struct RecentRequest {
    source: String,
    nick: String,
    command: ParsedCommand,
    at: i64,
    locked: bool,
}

#[derive(Default)]
pub(super) struct FeedbackHistory {
    recent: VecDeque<RecentRequest>,
    failure_seq: u64,
}

enum Outcome {
    Success,
    Pending(&'static str),
    Failed(&'static str),
}

fn display_title(value: &str, blindbox: bool) -> String {
    if blindbox {
        format!("{value}盲盒")
    } else {
        value.to_owned()
    }
}

impl CoreRuntime {
    /// Native previews need only the most recent notice, without subscribing to full SSE snapshots.
    pub fn request_notices(&self) -> tokio::sync::watch::Receiver<Value> {
        self.request_notice.subscribe()
    }

    fn emit_request_feedback(
        &self,
        nick: &str,
        title: &str,
        request_id: &str,
        outcome: Outcome,
        at: i64,
    ) -> Value {
        let (status, position, reason) = match outcome {
            Outcome::Success => {
                // Both request_auto and request_approve append to the queue.
                // An idle head still counts, a paused performance does not.
                let state = self.state_arc();
                let playing = usize::from(state.playback_confirmation().confirmed);
                ("success", Some(state.queue.len() - playing), "点歌成功")
            }
            Outcome::Pending(reason) => ("pending", None, reason),
            Outcome::Failed(reason) => ("failed", None, reason),
        };
        let notice = json!({
            "status": status, "nick": nick, "title": title, "position": position,
            "reason": reason, "at": at, "requestId": request_id,
        });
        if self.request_notice.receiver_count() > 0 {
            let _ = self.request_notice.send(notice.clone());
        }
        if self.notifications.receiver_count() > 0 {
            self.emit("request-feedback", notice.clone());
        }
        notice
    }

    pub(super) fn emit_review_feedback(&self, before: &State, stored: &[StoredEvent]) {
        if self.notifications.receiver_count() == 0 && self.request_notice.receiver_count() == 0 {
            return;
        }
        for event in stored {
            let outcome = match event.kind.as_str() {
                "request_approve" => Outcome::Success,
                "request_reject" => Outcome::Failed("点歌未通过审核"),
                _ => continue,
            };
            let Some(request) = before
                .pending
                .iter()
                .find(|r| event.p["requestId"] == r.request_id)
            else {
                continue;
            };
            self.emit_request_feedback(
                request.nick.as_deref().unwrap_or_default(),
                &display_title(&request.value, request.kind == ItemKind::Blindbox),
                &request.request_id,
                outcome,
                event.t,
            );
        }
    }

    pub(super) fn emit_danmaku_feedback(
        &mut self,
        source: &str,
        input: &DanmakuInput,
        command: ParsedCommand,
        result: &RouteResult,
        now: i64,
    ) -> Option<Value> {
        let payload = result.events.first().map(|event| &event.p);
        let outcome = match result.decision {
            Decision::Auto => Outcome::Success,
            Decision::Pending if payload.is_some_and(|p| p["full"] == true) => {
                Outcome::Pending("队列已满，等待审核")
            }
            Decision::Pending => Outcome::Pending("等待主播审核"),
            Decision::Locked => Outcome::Failed("主播已停止点歌"),
            Decision::Duplicate => Outcome::Failed("请勿重复点歌"),
            Decision::PerUserCap => Outcome::Failed("已达个人点歌上限"),
            Decision::DuplicateSong => Outcome::Failed("这首歌已有人点过"),
            Decision::Ignored
            | Decision::RoomNotAllowed
            | Decision::Suspended
            | Decision::Resumed => return None,
        };

        let nick = js::slice_utf16(input.nick.as_deref().unwrap_or_default(), 40);
        let locked = result.decision == Decision::Locked;
        let history = &mut self.feedback_history;
        // Two collectors can report one message. Keep same-source retries visible.
        if (locked || result.decision == Decision::Duplicate)
            && history.recent.iter().rev().any(|previous| {
                previous.source != source
                    && previous.locked == locked
                    && previous.nick == nick
                    && previous.command == command
                    && now.abs_diff(previous.at) < 3_000
            })
        {
            return None;
        }
        let title = display_title(&command.value, command.kind == ItemKindWire::Blindbox);
        if history.recent.len() >= 200 {
            history.recent.pop_front();
        }
        history.recent.push_back(RecentRequest {
            source: source.to_owned(),
            nick: nick.clone(),
            command,
            at: now,
            locked,
        });
        let failure_id;
        let request_id = match payload.and_then(|p| p["requestId"].as_str()) {
            Some(id) => id,
            None => {
                history.failure_seq += 1;
                failure_id = format!("failed-{now}-{}", history.failure_seq);
                &failure_id
            }
        };
        Some(self.emit_request_feedback(&nick, &title, request_id, outcome, now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ServerEvent;
    use tokio::sync::broadcast::Receiver;
    use zhouzhou_domain::SongLibrary;

    fn input(nick: &str, text: &str) -> DanmakuInput {
        DanmakuInput {
            nick: Some(nick.into()),
            text: text.into(),
            ..Default::default()
        }
    }

    fn feedback(rx: &mut Receiver<ServerEvent>, preceding: &[&str]) -> Value {
        for name in preceding {
            assert_eq!(rx.try_recv().unwrap().event, *name);
        }
        let event = rx.try_recv().unwrap();
        assert_eq!(event.event, "request-feedback");
        assert!(event.encoded.is_none());
        assert!(rx.is_empty());
        event.data
    }

    #[test]
    fn late_subscriber_gets_only_the_selected_review_with_resolved_title() {
        let mut core = CoreRuntime::fresh(
            json!({"anchor":{"roomId":"42"}}),
            SongLibrary::default(),
            1000,
        );
        core.library_op(
            &json!({"op":"add","title":"晴天","aliases":["Sunny"]}),
            1050,
        )
        .unwrap();
        core.ingest_danmaku("dyhub", &input("小夏", "点歌 下雨"), 1100)
            .unwrap();
        let response = core
            .ingest_danmaku("dyhub", &input("小舟", "点歌 Sunny"), 1200)
            .unwrap();
        assert_eq!(response["feedback"]["status"], "pending");
        assert_eq!(response["feedback"]["title"], "晴天");
        let id = &response["events"][0]["p"]["requestId"];
        let mut rx = core.subscribe();
        let mut preview = core.request_notices();
        assert!(!preview.has_changed().unwrap());
        assert!(rx.is_empty());
        let mut other_room = input("小舟", "点歌 晴天");
        other_room.room_id = Some(json!("99"));
        core.ingest_danmaku("dyhub", &other_room, 1250).unwrap();
        assert!(rx.is_empty());
        assert!(
            core.perform_action("approve", json!({"requestId":id}), 1300)
                .unwrap()
                .ok
        );
        let reviewed = feedback(&mut rx, &["action", "state"]);
        assert_eq!(*preview.borrow_and_update(), reviewed);
        assert_eq!(&reviewed["requestId"], id);
        assert_eq!(reviewed["nick"], "小舟");
        assert_eq!(reviewed["title"], "晴天");
        assert_eq!(reviewed["position"], 1);
        assert!(
            !core
                .perform_action("reject", json!({"requestId":id}), 1350)
                .unwrap()
                .ok
        );
        assert!(rx.is_empty());
    }

    #[test]
    fn success_counts_idle_head_but_excludes_singing_and_paused_head() {
        for (actions, position) in [(&[][..], 2), (&["F1"][..], 1), (&["F1", "F2"][..], 1)] {
            let mut core =
                CoreRuntime::fresh(json!({"reviewEnabled":false}), SongLibrary::default(), 1000);
            assert!(
                core.perform_action("addSong", json!({"value":"开场"}), 1100)
                    .unwrap()
                    .ok
            );
            for action in actions {
                assert!(core.perform_action(action, json!({}), 1200).unwrap().ok);
            }
            let mut rx = core.subscribe();
            let response = core
                .ingest_danmaku("dyhub", &input("小舟", "点歌 晴天"), 2000)
                .unwrap();
            assert_eq!(
                feedback(&mut rx, &["state"]),
                json!({
                    "status":"success", "nick":"小舟", "title":"晴天", "position":position,
                    "reason":"点歌成功", "at":2000, "requestId":response["events"][0]["p"]["requestId"]
                })
            );
            assert!(core.subscribe().is_empty());
            assert_eq!(core.events().last().unwrap().kind, "request_auto");
        }
    }

    #[test]
    fn full_queue_waits_and_all_review_actions_keep_request_identity() {
        for (action, status) in [
            ("approve", "success"),
            ("F6", "success"),
            ("reject", "failed"),
            ("F7", "failed"),
        ] {
            let mut core = CoreRuntime::fresh(
                json!({"reviewEnabled":false,"queueMax":1}),
                SongLibrary::default(),
                1000,
            );
            core.perform_action("addSong", json!({"value":"开场"}), 1100)
                .unwrap();
            let mut rx = core.subscribe();
            core.ingest_danmaku("dyhub", &input("小舟", "点歌 晴天"), 2000)
                .unwrap();
            let pending = feedback(&mut rx, &["state"]);
            assert_eq!(pending["status"], "pending");
            assert_eq!(pending["reason"], "队列已满，等待审核");
            assert!(pending["position"].is_null());
            assert!(pending["requestId"].is_string());
            let args = if action.starts_with('F') {
                json!({})
            } else {
                json!({"requestId":pending["requestId"]})
            };
            for now in [3000, 3100] {
                assert!(
                    core.perform_action_with_idempotency_key(
                        action,
                        args.clone(),
                        now,
                        Some("review-1")
                    )
                    .unwrap()
                    .ok
                );
                if now == 3000 {
                    let reviewed = feedback(&mut rx, &["action", "state"]);
                    assert_eq!(reviewed["status"], status);
                    assert_eq!(reviewed["requestId"], pending["requestId"]);
                    assert_eq!(reviewed["nick"], "小舟");
                    assert_eq!(reviewed["title"], "晴天");
                    assert_eq!(reviewed["at"], 3000);
                    assert_eq!(
                        reviewed["position"],
                        if status == "success" {
                            json!(2)
                        } else {
                            Value::Null
                        }
                    );
                }
                assert!(rx.is_empty());
            }
        }
    }

    #[test]
    fn stopped_requests_leave_chat_manual_queue_and_hold_controls_independent() {
        let mut core =
            CoreRuntime::fresh(json!({"reviewEnabled":false}), SongLibrary::default(), 1000);
        core.ingest_danmaku("dyhub", &input("小舟", "点歌 晴天"), 1200)
            .unwrap();
        core.update_settings(json!({"acceptRequests":false}), 1300)
            .unwrap();
        let mut rx = core.subscribe();
        let chat = core
            .ingest_danmaku("dyhub", &input("小舟", "晚上好"), 1400)
            .unwrap();
        assert_eq!(chat["decision"], "ignored");
        assert!(rx.is_empty());
        for text in ["点歌 下雨", "排队 流行盲盒"] {
            let blocked = core
                .ingest_danmaku("dyhub", &input("小舟", text), 1500)
                .unwrap();
            assert_eq!(blocked["decision"], "locked");
            let failed = feedback(&mut rx, &[]);
            assert_eq!(blocked["feedback"], failed);
            assert_eq!(failed["status"], "failed");
            assert_eq!(failed["reason"], "主播已停止点歌");
            assert!(failed["position"].is_null());
            assert!(!failed["requestId"].as_str().unwrap().is_empty());
        }
        assert_eq!(core.state().queue.len(), 1);
        assert!(core.state().pending.is_empty());
        for (text, decision) in [("暂离", "suspended"), ("回来", "resumed")] {
            let response = core
                .ingest_danmaku("dyhub", &input("小舟", text), 1700)
                .unwrap();
            assert_eq!(response["decision"], decision);
            assert_eq!(rx.try_recv().unwrap().event, "state");
            assert!(rx.is_empty());
        }
        assert!(
            core.perform_action("addSong", json!({"value":"主播加歌"}), 1800)
                .unwrap()
                .ok
        );
        assert_eq!(core.state().queue.len(), 2);
        assert_eq!(rx.try_recv().unwrap().event, "action");
        assert_eq!(rx.try_recv().unwrap().event, "state");
        assert!(rx.is_empty());
    }

    #[test]
    fn rejects_retries_caps_and_duplicate_songs_without_double_collector_noise() {
        let mut core = CoreRuntime::fresh(
            json!({"duplicatePolicy":"reject","perUserQueueMax":1}),
            SongLibrary::default(),
            1000,
        );
        let mut rx = core.subscribe();
        let request = input("小舟", "点歌 晴天");
        core.ingest_danmaku("dyhub", &request, 2000).unwrap();
        assert_eq!(feedback(&mut rx, &["state"])["reason"], "等待主播审核");
        core.ingest_danmaku("userscript", &request, 2050).unwrap();
        assert!(rx.is_empty());
        for (request, reason) in [
            (request, "请勿重复点歌"),
            (input("小舟", "点歌 下雨"), "已达个人点歌上限"),
            (input("小夏", "点歌 晴天"), "这首歌已有人点过"),
        ] {
            core.ingest_danmaku("dyhub", &request, 2200).unwrap();
            let failed = feedback(&mut rx, &[]);
            assert_eq!(failed["status"], "failed");
            assert_eq!(failed["reason"], reason);
            assert!(failed["position"].is_null());
        }
    }
}
