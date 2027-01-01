use std::{future::Future, sync::Arc, time::Duration};

use douyin_live_sdk::{
    credentials::{Credentials, DEFAULT_LIVE_HOMEPAGE},
    events::{EventEnvelope, EventKind, LiveStatus},
    room::{parse_room_reference, HttpRoomResolver, RoomResolver},
    session::{Session, SessionConfig},
    signing::NativeWebSocketSigningProvider,
};
use serde_json::{json, Map, Value};
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex as AsyncMutex};
use zhouzhou_application::CoreRuntime;
use zhouzhou_douyin_sdk_adapter::from_event as domain_input_from_sdk_event;
use zhouzhou_dyhub_adapter::{
    DyHubClient, DyHubConfig, ReqwestTransport, DEFAULT_DYHUB_URL, DEFAULT_WEBHOOK_URL,
};
use zhouzhou_obs_client::{ObsClient, OverlayBounds};
use zhouzhou_overlay_server::HostActions;
use zhouzhou_platform_windows::{find_window, is_obs_running, set_always_on_top, WindowTarget};

#[derive(Clone, Copy)]
enum ListenerCommand {
    Reconnect,
    Stop,
}

pub struct NativeHost {
    handle: Handle,
    core: Arc<AsyncMutex<CoreRuntime>>,
    obs: Option<ObsClient>,
    obs_discovery_error: Option<String>,
    dyhub: std::sync::Mutex<Option<Arc<DyHubClient<ReqwestTransport>>>>,
    listener_control: std::sync::Mutex<Option<watch::Sender<ListenerCommand>>>,
    listener_task: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl NativeHost {
    pub fn from_runtime(
        handle: Handle,
        core: Arc<AsyncMutex<CoreRuntime>>,
        overlay_url: impl Into<String>,
    ) -> Self {
        let overlay_url = overlay_url.into();
        let (obs, obs_discovery_error) = match ObsClient::discover(Some(&overlay_url)) {
            Ok(obs) => (obs, None),
            Err(_) => (None, Some("obs-websocket-configuration-error".to_string())),
        };
        Self {
            handle,
            core,
            obs,
            obs_discovery_error,
            dyhub: std::sync::Mutex::new(None),
            listener_control: std::sync::Mutex::new(None),
            listener_task: std::sync::Mutex::new(None),
        }
    }

    pub fn start_native_listener(&self) {
        let mut task_guard = self
            .listener_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if task_guard.is_some() {
            return;
        }
        let (control_tx, control_rx) = watch::channel(ListenerCommand::Reconnect);
        let core = Arc::clone(&self.core);
        let task = self.handle.spawn(run_native_listener(core, control_rx));
        *self
            .listener_control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(control_tx);
        *task_guard = Some(task);
    }

    pub fn reconnect_native_listener(&self) -> Result<(), String> {
        let room_configured = self.block_on(async {
            self.core
                .lock()
                .await
                .settings()
                .pointer("/anchor/roomId")
                .and_then(Value::as_str)
                .is_some_and(|room| !room.trim().is_empty())
        });
        if !room_configured {
            return Err("请先填写并保存抖音房间号".into());
        }
        self.listener_control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .ok_or_else(|| "弹幕监听未启动".to_string())?
            .send(ListenerCommand::Reconnect)
            .map_err(|_| "弹幕监听已停止".to_string())
    }

    pub async fn shutdown(&self) {
        if let Some(control) = self
            .listener_control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            let _ = control.send(ListenerCommand::Stop);
        }
        let listener_task = self
            .listener_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(task) = listener_task {
            let _ = task.await;
        }
        if let Some(dyhub) = self.current_dyhub() {
            dyhub.drain_background().await;
        }
    }

    /// Routes one normalized Chat event from the native SDK through the existing
    /// domain router and persistence path. Non-chat events are ignored.
    #[allow(dead_code)]
    pub fn ingest_native_event(&self, event: &EventEnvelope) -> Result<Option<Value>, String> {
        let Some(input) = domain_input_from_sdk_event(event) else {
            return Ok(None);
        };
        let now = event.received_at.max(event.timestamp).max(1);
        let result = self.block_on(async {
            let mut runtime = self.core.lock().await;
            runtime.ingest_danmaku("douyin-sdk", &input, now)
        })?;
        Ok(Some(result))
    }

    fn current_dyhub(&self) -> Option<Arc<DyHubClient<ReqwestTransport>>> {
        let settings = self.block_on(async { self.core.lock().await.settings().clone() });
        let desired_room = settings
            .pointer("/anchor/roomId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut guard = self
            .dyhub
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if desired_room.trim().is_empty() {
            *guard = None;
            return None;
        }
        if guard
            .as_ref()
            .is_none_or(|client| client.config().room_id != desired_room)
        {
            *guard = build_dyhub(&settings);
        }
        guard.clone()
    }

    fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        if Handle::try_current().is_ok() {
            tokio::task::block_in_place(|| self.handle.block_on(future))
        } else {
            self.handle.block_on(future)
        }
    }
}

async fn run_native_listener(
    core: Arc<AsyncMutex<CoreRuntime>>,
    mut control: watch::Receiver<ListenerCommand>,
) {
    let create_resolver = || {
        HttpRoomResolver::new().and_then(|resolver| {
            let proxy = std::env::var("ZHOUZHOU_PROXY_URL")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .or_else(|| {
                    std::env::var("HTTPS_PROXY")
                        .ok()
                        .filter(|value| !value.trim().is_empty())
                })
                .or_else(|| {
                    std::env::var("HTTP_PROXY")
                        .ok()
                        .filter(|value| !value.trim().is_empty())
                });
            match proxy {
                Some(proxy) => resolver.with_proxy(proxy),
                None => Ok(resolver),
            }
        })
    };
    let resolver = loop {
        let error = match create_resolver() {
            Ok(resolver) => break resolver,
            Err(error) => error,
        };
        update_danmaku_status(
            &core,
            json!({
                "state": "error",
                "collector": "douyin-sdk",
                "connected": false,
                "label": "SDK 初始化失败",
                "detail": format!("房间解析器初始化失败：{error}"),
                "roomId": "",
                "resolvedRoomId": "",
                "received": 0,
                "lastAt": 0,
                "lastMessage": ""
            }),
        )
        .await;
        if control.changed().await.is_err() || matches!(*control.borrow(), ListenerCommand::Stop) {
            return;
        }
    };

    let mut configured_room = String::new();
    let mut session_stop: Option<watch::Sender<bool>> = None;
    let mut session_task: Option<tokio::task::JoinHandle<()>> = None;

    loop {
        if control.has_changed().is_err() || matches!(*control.borrow(), ListenerCommand::Stop) {
            break;
        }
        let desired_room = {
            let runtime = core.lock().await;
            runtime
                .settings()
                .pointer("/anchor/roomId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string()
        };

        if desired_room != configured_room {
            stop_session(&mut session_stop, &mut session_task).await;
            configured_room = desired_room.clone();
            if desired_room.is_empty() {
                update_danmaku_status(
                    &core,
                    json!({
                        "state": "idle",
                        "collector": "douyin-sdk",
                        "connected": false,
                        "label": "未配置房间",
                        "detail": "请在直播设置填写抖音房间号，保存后自动解析并监听",
                        "roomId": "",
                        "resolvedRoomId": "",
                        "received": 0,
                        "lastAt": 0,
                        "lastMessage": ""
                    }),
                )
                .await;
            }
        }

        if !configured_room.is_empty() && session_task.is_none() {
            update_danmaku_status(
                &core,
                json!({
                    "state": "resolving",
                    "label": "正在解析房间",
                    "detail": format!("房间 {configured_room} · 正在获取真实直播房间"),
                    "roomId": configured_room,
                    "resolvedRoomId": "",
                    "received": 0,
                    "lastAt": 0,
                    "lastMessage": ""
                }),
            )
            .await;

            let (room_id, identity_detail, owner_uid) = if is_internal_room_id(&configured_room) {
                (
                    configured_room.clone(),
                    format!(
                        "内部 room ID {}（跳过网页短号解析，仅当前场次有效）",
                        configured_room
                    ),
                    configured_room.clone(),
                )
            } else {
                let reference = match parse_room_reference(&configured_room) {
                    Ok(reference) => reference,
                    Err(error) => {
                        update_danmaku_status(
                            &core,
                            json!({
                                "state": "error",
                                "collector": "douyin-sdk",
                                "connected": false,
                                "label": "房间号无效",
                                "detail": format!("房间 {configured_room} · {error}"),
                                "roomId": configured_room,
                                "resolvedRoomId": "",
                                "received": 0,
                                "lastAt": 0,
                                "lastMessage": ""
                            }),
                        )
                        .await;
                        wait_listener_tick(&mut control, Duration::from_secs(3)).await;
                        continue;
                    }
                };
                let resolution = tokio::select! {
                    _ = control.changed() => continue,
                    result = resolver.resolve(&reference) => result,
                };
                let resolved = match resolution {
                    Ok(resolved) => resolved,
                    Err(error) => {
                        update_danmaku_status(
                            &core,
                            json!({
                                "state": "error",
                                "collector": "douyin-sdk",
                                "connected": false,
                                "label": "房间解析失败",
                                "detail": format!("房间 {configured_room} · {error} · 3 秒后重试"),
                                "roomId": configured_room,
                                "resolvedRoomId": "",
                                "received": 0,
                                "lastAt": 0,
                                "lastMessage": ""
                            }),
                        )
                        .await;
                        wait_listener_tick(&mut control, Duration::from_secs(3)).await;
                        continue;
                    }
                };
                let Some(room_id) = resolved.room_id.clone().filter(|value| !value.is_empty())
                else {
                    update_danmaku_status(
                        &core,
                        json!({
                            "state": "offline",
                            "collector": "douyin-sdk",
                            "connected": false,
                            "label": "未找到直播房间",
                            "detail": format!("房间 {configured_room} · 当前没有可监听的直播房间"),
                            "roomId": configured_room,
                            "resolvedRoomId": "",
                            "received": 0,
                            "lastAt": 0,
                            "lastMessage": ""
                        }),
                    )
                    .await;
                    wait_listener_tick(&mut control, Duration::from_secs(5)).await;
                    continue;
                };
                let owner = resolved.owner_uid.unwrap_or_default();
                (
                    room_id.clone(),
                    format!(
                        "网页号 {} · 内部 room ID {}{}",
                        configured_room,
                        room_id,
                        if owner.is_empty() {
                            String::new()
                        } else {
                            format!(" · 主播 UID {owner}")
                        }
                    ),
                    owner,
                )
            };
            let proxy = listener_proxy(&core).await;
            let mut credentials = Credentials::default();
            let credential_result = tokio::select! {
                _ = control.changed() => continue,
                result = credentials.ensure_ttwid_with_proxy(
                    DEFAULT_LIVE_HOMEPAGE,
                    Duration::from_secs(12),
                    proxy.as_deref(),
                ) => result,
            };
            if let Err(error) = credential_result {
                update_danmaku_status(
                    &core,
                    json!({
                        "state": "connecting",
                        "label": "SDK 连接中",
                        "detail": format!("{identity_detail} · ttwid 获取失败，继续握手：{error}"),
                        "roomId": configured_room,
                        "resolvedRoomId": room_id,
                        "received": 0,
                        "lastAt": 0,
                        "lastMessage": ""
                    }),
                )
                .await;
            }
            let mut config = SessionConfig::new(
                room_id.clone(),
                owner_uid,
                Arc::new(NativeWebSocketSigningProvider::new()),
            );
            config.credentials = credentials;
            if let Some(proxy) = proxy {
                config = config.with_http_proxy(proxy);
            }
            let (session, mut events) = Session::new(config);
            let (stop_tx, stop_rx) = watch::channel(false);
            let task_core = Arc::clone(&core);
            let raw_room = configured_room.clone();
            update_danmaku_status(
                &core,
                json!({
                    "state": "connecting",
                    "collector": "douyin-sdk",
                    "connected": false,
                    "label": "SDK 连接中",
                    "detail": format!("{identity_detail} · 正在连接弹幕流"),
                    "roomId": raw_room,
                    "resolvedRoomId": room_id,
                    "received": 0,
                    "lastAt": 0,
                    "lastMessage": ""
                }),
            )
            .await;
            let task = tokio::spawn(async move {
                let run = session.run(stop_rx);
                tokio::pin!(run);
                loop {
                    tokio::select! {
                        result = &mut run => {
                            let detail = match result {
                                Ok(report) => format!("SDK 已停止：{:?}", report.outcome),
                                Err(error) => format!("SDK 连接错误：{error}"),
                            };
                            update_danmaku_status(
                                &task_core,
                                json!({
                                    "state": "reconnecting",
                                    "collector": "douyin-sdk",
                                    "connected": false,
                                    "label": "SDK 重连中",
                                    "detail": detail,
                                    "roomId": raw_room,
                                    "resolvedRoomId": room_id,
                                    "received": 0,
                                    "lastAt": 0,
                                    "lastMessage": ""
                                }),
                            ).await;
                            break;
                        }
                        event = events.recv() => {
                            let Some(event) = event else { break; };
                            process_native_event(&task_core, &event).await;
                        }
                    }
                }
            });
            session_stop = Some(stop_tx);
            session_task = Some(task);
        }

        if session_task.as_ref().is_some_and(|task| task.is_finished()) {
            stop_session(&mut session_stop, &mut session_task).await;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(500)) => {},
            _ = control.changed() => {
                stop_session(&mut session_stop, &mut session_task).await;
            }
        }
    }

    stop_session(&mut session_stop, &mut session_task).await;
    update_danmaku_status(
        &core,
        json!({
            "state": "stopped",
            "label": "SDK 已停止",
            "detail": "原生控制台正在退出",
            "roomId": configured_room,
            "resolvedRoomId": "",
            "received": 0,
            "lastAt": 0,
            "lastMessage": ""
        }),
    )
    .await;
}

async fn stop_session(
    session_stop: &mut Option<watch::Sender<bool>>,
    session_task: &mut Option<tokio::task::JoinHandle<()>>,
) {
    if let Some(stop) = session_stop.take() {
        let _ = stop.send(true);
    }
    if let Some(task) = session_task.take() {
        let _ = task.await;
    }
}

async fn wait_listener_tick(control: &mut watch::Receiver<ListenerCommand>, duration: Duration) {
    tokio::select! {
        _ = tokio::time::sleep(duration) => {},
        _ = control.changed() => {},
    }
}

async fn process_native_event(core: &Arc<AsyncMutex<CoreRuntime>>, event: &EventEnvelope) {
    let (label, mut detail, message) = match &event.kind {
        EventKind::Chat { user, content, .. } => {
            let message = format!("{}：{}", user.nickname, content);
            ("SDK 已连接 · 收到弹幕", message.clone(), message)
        }
        EventKind::LiveStatus { status, reason, .. } => {
            let (label, state) = match status {
                LiveStatus::Live => ("SDK 已连接", "live"),
                LiveStatus::Connecting => ("SDK 连接中", "connecting"),
                LiveStatus::Reconnecting => ("SDK 重连中", "reconnecting"),
                LiveStatus::Stopped => ("SDK 已停止", "stopped"),
                LiveStatus::Ended => ("直播已结束", "ended"),
                LiveStatus::Error => ("SDK 连接错误", "error"),
                LiveStatus::Unknown => ("SDK 状态未知", "unknown"),
            };
            (label, reason.to_string(), state.to_string())
        }
        _ => return,
    };
    let now = event.received_at.max(event.timestamp);
    let pending_input = domain_input_from_sdk_event(event);
    let defer_push = pending_input.is_some();
    let mut runtime = core.lock().await;
    if matches!(
        &event.kind,
        EventKind::LiveStatus {
            status: LiveStatus::Live,
            ..
        }
    ) {
        detail = connected_status_detail(runtime.danmaku_status(), &detail);
    }
    let state_name = match &event.kind {
        EventKind::LiveStatus { status, .. } => match status {
            LiveStatus::Live => "live",
            LiveStatus::Connecting => "connecting",
            LiveStatus::Reconnecting => "reconnecting",
            LiveStatus::Stopped => "stopped",
            LiveStatus::Ended => "ended",
            LiveStatus::Error => "error",
            LiveStatus::Unknown => "unknown",
        },
        EventKind::Chat { .. } => "live",
        _ => "unknown",
    };
    let connected = matches!(
        &event.kind,
        EventKind::Chat { .. }
            | EventKind::LiveStatus {
                status: LiveStatus::Live,
                ..
            }
    );
    let is_chat = matches!(&event.kind, EventKind::Chat { .. });
    let apply_status = |status: &mut Map<String, Value>| {
        status.insert(
            "collector".to_string(),
            Value::String("douyin-sdk".to_string()),
        );
        status.insert("connected".to_string(), Value::Bool(connected));
        status.insert("state".to_string(), Value::String(state_name.to_string()));
        status.insert("label".to_string(), Value::String(label.to_string()));
        status.insert("detail".to_string(), Value::String(detail.clone()));
        if is_chat {
            let received = status
                .get("received")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .saturating_add(1);
            status.insert("received".to_string(), json!(received));
            status.insert("lastAt".to_string(), json!(now));
            status.insert("lastMessage".to_string(), Value::String(message.clone()));
            let recent = status
                .entry("recentMessages".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if !recent.is_array() {
                *recent = Value::Array(Vec::new());
            }
            if let Some(items) = recent.as_array_mut() {
                items.push(json!({
                    "at": now,
                    "text": message.clone()
                }));
                if items.len() > 50 {
                    let trim = items.len() - 50;
                    items.drain(0..trim);
                }
            }
        }
    };
    if defer_push {
        runtime.update_danmaku_status_silent(apply_status);
    } else {
        runtime.update_danmaku_status(now, apply_status);
    }
    drop(runtime);
    if let Some(mut input) = pending_input {
        let configured_room = runtime_room_id(core).await;
        if !configured_room.is_empty() {
            input.room_id = Some(Value::String(configured_room));
        }
        let raw_text = input.text.clone();
        let nick = input.nick.clone().unwrap_or_default();
        let source = input.source.clone();
        let room_id = input
            .room_id
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let now = event.received_at.max(event.timestamp).max(1);
        let mut runtime = core.lock().await;
        if let Ok(result) = runtime.ingest_danmaku("douyin-sdk", &input, now) {
            let decision = result
                .get("decision")
                .and_then(Value::as_str)
                .unwrap_or("ignored");
            let request_kind = result
                .get("events")
                .and_then(Value::as_array)
                .and_then(|events| events.first())
                .and_then(|item| item.get("type").or_else(|| item.get("kind")))
                .and_then(Value::as_str);
            let pending = result
                .get("events")
                .and_then(Value::as_array)
                .and_then(|events| events.first());
            let payload = pending.and_then(|item| item.get("p"));
            let request_id = payload
                .and_then(|item| item.get("requestId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let payload_item_id = payload
                .and_then(|item| item.get("itemId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let recognized_kind = payload
                .and_then(|item| item.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let recognized_value = payload
                .and_then(|item| item.get("value"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let parsed = zhouzhou_domain::parse_command(&raw_text);
            let is_hold = matches!(decision, "suspended" | "resumed");
            let is_request = request_kind.is_some() || parsed.is_some();
            // A closed request queue must not turn ordinary chat into a rejected song.
            let decision = if is_request || is_hold {
                decision
            } else {
                "ignored"
            };
            let label = match request_kind {
                Some("request_auto") => "自动点歌",
                Some("request_in") => "待审核点歌",
                Some("queue_suspend") => "挂起歌曲",
                Some("queue_resume") => "恢复排队",
                _ if is_request => "点歌判断",
                _ if is_hold => "挂起指令",
                _ => "弹幕",
            };
            let recognition = if recognized_kind.is_empty() {
                if let Some(command) = parsed {
                    let label = match command.kind {
                        zhouzhou_domain::danmaku::ItemKindWire::Song => "歌曲",
                        zhouzhou_domain::danmaku::ItemKindWire::Blindbox => "盲盒",
                    };
                    format!("{label} · {}", command.value)
                } else if decision == "suspended" {
                    "挂起 · 暂离/暂缓".to_string()
                } else if decision == "resumed" {
                    "恢复排队".to_string()
                } else {
                    "普通弹幕".to_string()
                }
            } else if recognized_value.is_empty() {
                recognized_kind.to_string()
            } else {
                let kind = match recognized_kind {
                    "song" => "歌曲",
                    "blindbox" => "盲盒",
                    other => other,
                };
                format!("{kind} · {recognized_value}")
            };
            runtime.update_danmaku_status(now, |status| {
                append_recent_event(
                    status,
                    json!({
                    "at": now,
                    "eventId": event.id,
                    "kind": if is_request || is_hold { "song_request" } else { "chat" },
                    "label": label,
                    "text": message,
                    "rawText": raw_text,
                    "source": source,
                    "roomId": room_id,
                    "nick": nick,
                    "requestId": request_id,
                    "itemId": if !payload_item_id.is_empty() {
                        payload_item_id.to_string()
                    } else if request_id.is_empty() {
                        "".to_string()
                    } else {
                        format!("request_{request_id}")
                    },
                    "recognition": recognition,
                    "ruleHit": decision_rule_label(decision),
                    "finalAction": decision_action_label(decision, request_kind),
                    "decision": decision
                    }),
                );
            });
        } else {
            runtime.flush_danmaku_status(now);
        }
    }
}

fn decision_rule_label(decision: &str) -> &'static str {
    match decision {
        "auto" => "自动通过规则命中",
        "pending" => "需要主播审核",
        "roomBlocked" => "房间限制命中",
        "per-user-cap" => "每位观众上限命中",
        "duplicate" => "重复请求限制命中",
        "duplicate-song" => "重复歌曲限制命中",
        "locked" => "队列锁定限制命中",
        "suspended" => "暂离/暂缓指令命中",
        "resumed" => "恢复排队指令命中",
        "ignored" => "未命中点歌命令",
        _ => "点歌规则已判断",
    }
}

fn decision_action_label(decision: &str, request_kind: Option<&str>) -> &'static str {
    match request_kind {
        Some("request_auto") => "已自动进入队列",
        Some("request_in") => "进入待处理，等待主播审核",
        Some("queue_suspend") => "已挂起，等待恢复",
        Some("queue_resume") => "已恢复到队列末尾",
        _ => match decision {
            "roomBlocked" | "per-user-cap" | "duplicate" | "duplicate-song" | "locked" => "已拦截",
            "suspended" => "已挂起，等待恢复",
            "resumed" => "已恢复到队列末尾",
            "ignored" => "保留为普通弹幕",
            _ => "等待后续动作",
        },
    }
}

fn append_recent_event(status: &mut Map<String, Value>, entry: Value) {
    let events = status
        .entry("recentEvents".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !events.is_array() {
        *events = Value::Array(Vec::new());
    }
    if let Some(items) = events.as_array_mut() {
        items.push(entry);
        if items.len() > 100 {
            let trim = items.len() - 100;
            items.drain(0..trim);
        }
    }
}

async fn runtime_room_id(core: &Arc<AsyncMutex<CoreRuntime>>) -> String {
    core.lock()
        .await
        .danmaku_status()
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn is_internal_room_id(value: &str) -> bool {
    let digits = value.trim();
    digits.len() >= 16 && digits.chars().all(|character| character.is_ascii_digit())
}

fn is_internal_room_status(status: &Value) -> bool {
    let Some(room_id) = status.get("roomId").and_then(Value::as_str) else {
        return false;
    };
    let Some(resolved_room_id) = status.get("resolvedRoomId").and_then(Value::as_str) else {
        return false;
    };
    is_internal_room_id(room_id) && room_id == resolved_room_id
}

fn connected_status_detail(previous: &Value, fallback: &str) -> String {
    if is_internal_room_status(previous) {
        "内部 room ID 仅当前场次有效；若长时间无弹幕，请改用网页房间号或直播间链接".to_string()
    } else {
        fallback.to_string()
    }
}

async fn update_danmaku_status(core: &Arc<AsyncMutex<CoreRuntime>>, status: Value) {
    let mut runtime = core.lock().await;
    let previous = runtime
        .danmaku_status()
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut next = status.as_object().cloned().unwrap_or_default();
    for key in ["recentEvents", "recentMessages", "lastMessage", "lastAt"] {
        if !next.contains_key(key) {
            if let Some(value) = previous.get(key) {
                next.insert(key.to_string(), value.clone());
            }
        }
    }
    runtime.set_danmaku_status(Value::Object(next), now_ms());
}

async fn listener_proxy(core: &Arc<AsyncMutex<CoreRuntime>>) -> Option<String> {
    let settings = core.lock().await.settings().clone();
    settings
        .get("proxyUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            std::env::var("ZHOUZHOU_PROXY_URL")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .or_else(|| {
            std::env::var("HTTPS_PROXY")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .or_else(|| {
            std::env::var("HTTP_PROXY")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

fn build_dyhub(settings: &Value) -> Option<Arc<DyHubClient<ReqwestTransport>>> {
    let room_id = settings
        .pointer("/anchor/roomId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if room_id.trim().is_empty() {
        return None;
    }
    let secret = settings
        .get("dyhubSecret")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let env_base_url = std::env::var("DYHUB_URL").ok();
    let base_url = settings
        .get("dyhubUrl")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .or(env_base_url.as_deref())
        .unwrap_or(DEFAULT_DYHUB_URL);
    let env_webhook_url = std::env::var("DYHUB_WEBHOOK_URL").ok();
    let webhook_url = settings
        .get("dyhubWebhookUrl")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .or(env_webhook_url.as_deref())
        .unwrap_or(DEFAULT_WEBHOOK_URL);
    ReqwestTransport::new().ok().map(|transport| {
        Arc::new(DyHubClient::new(
            DyHubConfig::new(room_id.to_string(), secret.to_string())
                .with_base_url(base_url.to_string())
                .with_webhook_url(webhook_url.to_string()),
            transport,
        ))
    })
}

impl HostActions for NativeHost {
    fn window_topmost(&self, on: bool) -> Result<Value, String> {
        let target = WindowTarget::by_process(std::process::id());
        let window = find_window(&target)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "no-visible-app-window".to_string())?;
        set_always_on_top(window, on).map_err(|error| error.to_string())?;
        Ok(json!({
            "windows": 1,
            "topped": if on { 1 } else { 0 }
        }))
    }

    fn obs_sync_bounds(&self, bounds: &Value) -> Result<Value, String> {
        let Some(obs) = &self.obs else {
            return Err(self
                .obs_discovery_error
                .clone()
                .unwrap_or_else(|| "obs-websocket-not-configured".to_string()));
        };
        let bounds: OverlayBounds = serde_json::from_value(bounds.clone())
            .map_err(|error| format!("invalid-overlay-bounds: {error}"))?;
        let result = self.block_on(obs.fit_overlay_source(bounds, 24.0));
        let result = result.map_err(|error| error.to_string())?;
        serde_json::to_value(result).map_err(|error| error.to_string())
    }

    fn reconnect_dyhub(&self) -> Value {
        let Some(dyhub) = self.current_dyhub() else {
            return json!({
                "configured": false,
                "reachable": false,
                "status": "not-configured",
                "error": "dyhub-room-not-configured"
            });
        };
        dyhub.reset_background_throttles();
        let mut value = serde_json::to_value(self.block_on(dyhub.probe()))
            .unwrap_or_else(|_| json!({"reachable": false, "error": "dyhub-status-serialization"}));
        if let Some(object) = value.as_object_mut() {
            object.insert("configured".to_string(), Value::Bool(true));
            object.insert(
                "baseUrl".to_string(),
                Value::String(sanitize_endpoint_url(&dyhub.config().base_url)),
            );
            object.insert(
                "roomId".to_string(),
                Value::String(dyhub.config().room_id.clone()),
            );
        }
        value
    }

    fn dyhub_status(&self) -> Value {
        let Some(dyhub) = self.current_dyhub() else {
            return json!({
                "configured": false,
                "reachable": false,
                "status": "not-configured",
                "error": "dyhub-room-not-configured"
            });
        };
        let mut value = serde_json::to_value(self.block_on(dyhub.probe()))
            .unwrap_or_else(|_| json!({"reachable": false, "error": "dyhub-status-serialization"}));
        if let Some(object) = value.as_object_mut() {
            object.insert("configured".to_string(), Value::Bool(true));
            object.insert(
                "baseUrl".to_string(),
                Value::String(sanitize_endpoint_url(&dyhub.config().base_url)),
            );
            object.insert(
                "roomId".to_string(),
                Value::String(dyhub.config().room_id.clone()),
            );
        }
        value
    }

    fn obs_status(&self) -> Value {
        let process_running = is_obs_running().unwrap_or(false);
        let Some(obs) = &self.obs else {
            let error = self
                .obs_discovery_error
                .as_deref()
                .unwrap_or("obs-websocket-not-configured");
            return json!({
                "configured": self.obs_discovery_error.is_some(),
                "reachable": false,
                "processRunning": process_running,
                "error": error
            });
        };
        let status = self.block_on(obs.status());
        let mut value = status.to_legacy_json();
        if let Some(object) = value.as_object_mut() {
            object.insert("configured".to_string(), Value::Bool(true));
            object.insert("processRunning".to_string(), Value::Bool(process_running));
        }
        value
    }

    fn danmaku_status(&self) -> Value {
        self.block_on(async { self.core.lock().await.danmaku_status().clone() })
    }
}

fn sanitize_endpoint_url(raw: &str) -> String {
    let raw = raw.trim();
    let Some((scheme, rest)) = raw.split_once("://") else {
        return "<invalid>".to_string();
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return "<invalid>".to_string();
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, host_port)| host_port)
        .unwrap_or(authority);
    if host_port.is_empty() {
        return "<invalid>".to_string();
    }
    let tail = &rest[authority_end..];
    let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
    let path = &tail[..path_end];
    if host_port
        .chars()
        .chain(path.chars())
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return "<invalid>".to_string();
    }
    format!("{scheme}://{host_port}{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_internal_room_ids() {
        assert!(is_internal_room_id("7724749771189029641"));
        assert!(is_internal_room_id("1234567890123456"));
        assert!(!is_internal_room_id("123456789012345"));
        assert!(!is_internal_room_id("25273989581"));
        assert!(!is_internal_room_id("123456789012345a"));
    }

    #[test]
    fn detects_internal_room_status() {
        let internal = json!({
            "roomId": "7724749771189029641",
            "resolvedRoomId": "7724749771189029641"
        });
        assert!(is_internal_room_status(&internal));

        let web_rid = json!({
            "roomId": "25273989581",
            "resolvedRoomId": "7725019966017915675"
        });
        assert!(!is_internal_room_status(&web_rid));
    }

    #[test]
    fn uses_internal_room_hint_for_connected_detail() {
        let internal = json!({
            "roomId": "7724749771189029641",
            "resolvedRoomId": "7724749771189029641"
        });
        assert_eq!(
            connected_status_detail(&internal, "websocket connected"),
            "内部 room ID 仅当前场次有效；若长时间无弹幕，请改用网页房间号或直播间链接"
        );

        let web_rid = json!({
            "roomId": "25273989581",
            "resolvedRoomId": "7725019966017915675"
        });
        assert_eq!(
            connected_status_detail(&web_rid, "websocket connected"),
            "websocket connected"
        );
    }

    fn test_host(
        settings: Value,
        obs_discovery_error: Option<&str>,
    ) -> (NativeHost, tokio::runtime::Runtime) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let core = Arc::new(AsyncMutex::new(CoreRuntime::fresh(
            settings,
            zhouzhou_domain::SongLibrary::default(),
            1_000,
        )));
        let host = NativeHost {
            handle: runtime.handle().clone(),
            core,
            obs: None,
            obs_discovery_error: obs_discovery_error.map(str::to_string),
            dyhub: std::sync::Mutex::new(None),
            listener_control: std::sync::Mutex::new(None),
            listener_task: std::sync::Mutex::new(None),
        };
        (host, runtime)
    }

    #[test]
    fn sanitizes_configured_endpoint_credentials() {
        assert_eq!(
            sanitize_endpoint_url("http://user:pass@127.0.0.1:8757/base?token=abc#frag"),
            "http://127.0.0.1:8757/base"
        );
        assert_eq!(sanitize_endpoint_url("ftp://127.0.0.1"), "<invalid>");
        assert_eq!(sanitize_endpoint_url("not-a-url"), "<invalid>");
    }

    #[test]
    fn unconfigured_dyhub_status_is_explainable_and_does_not_echo_secret() {
        let (host, _runtime) = test_host(json!({"dyhubSecret":"top-secret-value"}), None);
        let status = host.dyhub_status();
        assert_eq!(status["configured"], false);
        assert_eq!(status["reachable"], false);
        assert_eq!(status["status"], "not-configured");
        assert_eq!(status["error"], "dyhub-room-not-configured");
        assert!(!status.to_string().contains("top-secret-value"));
    }

    #[test]
    fn obs_status_distinguishes_missing_and_invalid_configuration() {
        let (missing, _runtime) = test_host(json!({}), None);
        let missing = missing.obs_status();
        assert_eq!(missing["configured"], false);
        assert_eq!(missing["reachable"], false);
        assert_eq!(missing["error"], "obs-websocket-not-configured");

        let (invalid, _runtime) = test_host(json!({}), Some("obs-websocket-configuration-error"));
        let invalid = invalid.obs_status();
        assert_eq!(invalid["configured"], true);
        assert_eq!(invalid["reachable"], false);
        assert_eq!(invalid["error"], "obs-websocket-configuration-error");
    }
}
