use std::{collections::BTreeMap, sync::LazyLock};

use regex::Regex;
use serde_json::{json, Map, Value};

static URL_USERINFO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(https?://)[^/\s@]+@").expect("valid URL userinfo regex"));
static KEY_VALUE_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(secret|password|passwd|token|cookie|authorization|api[_-]?key|signature)\b\s*[:=]\s*[^\s,;]+")
        .expect("valid secret key/value regex")
});
static SIGNATURE_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bsha256=[0-9a-f]+\b").expect("valid signature regex"));

pub(crate) struct DiagnosticsInput {
    pub now: i64,
    pub room_configured: bool,
    pub dyhub_secret_configured: bool,
    pub proxy_configured: bool,
    pub auto_start_on_live: bool,
    pub overlay_fit: bool,
    pub state_status: String,
    pub queue_count: usize,
    pub pending_count: usize,
    pub suspended_count: usize,
    pub current_present: bool,
    pub completed_song_count: usize,
    pub danmaku_stats: Value,
    pub last_danmaku_at: BTreeMap<String, i64>,
    pub danmaku_status: Value,
    pub dyhub_status: Value,
    pub obs_status: Value,
    pub sensitive_values: Vec<String>,
}

pub(crate) fn build(mut input: DiagnosticsInput) -> Value {
    add_status_sensitive_values(&mut input.sensitive_values, &input.danmaku_status);

    let danmaku_sdk = normalize_danmaku_sdk(&input.danmaku_status, &input);
    let dyhub = normalize_dyhub(&input.dyhub_status, &input);
    let obs = normalize_obs(&input.obs_status, &input);
    let connectors = build_connectors(&danmaku_sdk, &dyhub, &obs);

    let queue = json!({
        "queued": input.queue_count,
        "pending": input.pending_count,
        "suspended": input.suspended_count,
        "current": input.current_present,
        "status": allowed_runtime_status(&input.state_status),
    });
    let playback = json!({
        "confirmed": false,
        "confirmation": "unavailable",
        "source": "none",
        "connected": danmaku_sdk["connected"].as_bool().unwrap_or(false),
        "queued": input.queue_count,
        "stateMachineStatus": queue["status"],
        "completedStateEvents": input.completed_song_count,
        "note": "已连接、已入队或状态机开始计时都不等于真实播放已确认；当前未接入音频或推流播放回执。"
    });
    let danmaku = build_danmaku_summary(&input);
    let checks = build_checks(&input, &danmaku_sdk, &dyhub, &obs);
    let (status, ok_count, warn_count, error_count) = summarize_checks(&checks);
    let ok = error_count == 0;
    let configuration = json!({
        "roomConfigured": input.room_configured,
        "dyhubSecretConfigured": input.dyhub_secret_configured,
        "proxyConfigured": input.proxy_configured,
        "autoStartOnLive": input.auto_start_on_live,
        "overlayFit": input.overlay_fit,
    });
    let ingress = json!({
        "endpoint": "/ingest/danmaku",
        "dyhubSignature": if input.dyhub_secret_configured {
            "hmac-sha256-required"
        } else {
            "optional-secret-empty"
        },
        "userscript": {
            "requiredSource": "userscript",
            "badgeFieldRequired": true,
        }
    });
    let service = json!({
        "name": "zhouzhou-radio",
        "version": env!("CARGO_PKG_VERSION"),
        "platform": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "family": std::env::consts::FAMILY,
            "display": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        }
    });

    json!({
        "schemaVersion": 1,
        "generatedAt": input.now,
        "ok": ok,
        "status": status,
        "service": service,
        "configuration": configuration,
        "summary": {
            "status": status,
            "ok": ok_count,
            "warn": warn_count,
            "error": error_count,
        },
        "danmaku": danmaku,
        "danmakuSdk": danmaku_sdk,
        "dyhub": dyhub,
        "obs": obs,
        "queue": queue,
        "playback": playback,
        "connectors": connectors,
        "ingress": ingress,
        "checks": checks,
    })
}

fn add_status_sensitive_values(values: &mut Vec<String>, status: &Value) {
    let Some(object) = status.as_object() else {
        return;
    };
    for key in ["roomId", "resolvedRoomId"] {
        if let Some(value) = object.get(key).and_then(Value::as_str) {
            let value = value.trim();
            if !value.is_empty() {
                values.push(value.to_string());
            }
        }
    }
}

fn normalize_danmaku_sdk(raw: &Value, input: &DiagnosticsInput) -> Value {
    let object = raw.as_object();
    let state = allowed_sdk_state(string_field(object, "state"));
    let connected = bool_field(object, "connected").unwrap_or(state == "live");
    let status = match state {
        "live" if connected => "connected",
        "idle" if !input.room_configured => "not-configured",
        other => other,
    };
    let error_code = sdk_error_code(raw);
    let received = u64_field(object, "received").unwrap_or(0);
    let resolved = bool_field(object, "resolved").unwrap_or_else(|| {
        object
            .and_then(|object| object.get("resolvedRoomId"))
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    });
    let detail = sdk_detail(status, error_code, received);
    json!({
        "collector": "douyin-sdk",
        "status": status,
        "state": state,
        "connected": connected,
        "roomConfigured": input.room_configured,
        "resolved": resolved,
        "proxyConfigured": input.proxy_configured,
        "label": sdk_label(status),
        "detail": detail,
        "errorCode": error_code,
        "received": received,
        "lastAt": positive_i64_field(object, "lastAt"),
    })
}

fn normalize_dyhub(raw: &Value, input: &DiagnosticsInput) -> Value {
    let object = raw.as_object();
    let configured = input.room_configured || bool_field(object, "configured").unwrap_or(false);
    let reachable = bool_field(object, "reachable").unwrap_or(false);
    let status = if !configured {
        "not-configured"
    } else if !reachable {
        "unreachable"
    } else {
        allowed_dyhub_status(string_field(object, "status"))
    };
    let error = dyhub_error_code(object, configured, reachable);
    let endpoint_origin = object
        .and_then(|object| object.get("baseUrl"))
        .and_then(Value::as_str)
        .and_then(|value| sanitize_endpoint_origin(value, &input.sensitive_values));
    json!({
        "configured": configured,
        "reachable": reachable,
        "status": status,
        "step": safe_step(object.and_then(|object| object.get("step"))),
        "msgs": u64_field(object, "msgs").unwrap_or(0),
        "startedAt": positive_i64_field(object, "startedAt"),
        "webhook": normalize_webhook(object.and_then(|object| object.get("webhook"))),
        "webhookReRegistered": http_status_field(
            object.and_then(|object| object.get("webhookReRegistered")),
        ),
        "lastReconnectResult": normalize_action_outcome(
            object.and_then(|object| object.get("lastReconnectResult")),
        ),
        "endpointOrigin": endpoint_origin,
        "hmacRequired": input.dyhub_secret_configured,
        "error": error,
    })
}

fn normalize_obs(raw: &Value, input: &DiagnosticsInput) -> Value {
    let object = raw.as_object();
    let reachable = bool_field(object, "reachable").unwrap_or(false);
    let error = classify_obs_error(object.and_then(|object| object.get("error")), reachable);
    let configured = bool_field(object, "configured")
        .unwrap_or(reachable || !matches!(error.as_deref(), Some("obs-websocket-not-configured")));
    let scene = if reachable {
        sanitize_text_field(
            object.and_then(|object| object.get("scene")),
            &input.sensitive_values,
            80,
        )
    } else {
        None
    };
    json!({
        "configured": configured,
        "reachable": reachable,
        "processRunning": bool_field(object, "processRunning").unwrap_or(false),
        "protocol": "obs-websocket-v5",
        "scene": scene,
        "overlay": bool_field(object, "overlay").unwrap_or(false),
        "overlaySize": normalize_overlay_size(
            object.and_then(|object| object.get("overlaySize")),
        ),
        "vcam": bool_field(object, "vcam").unwrap_or(false),
        "error": error,
    })
}

fn build_danmaku_summary(input: &DiagnosticsInput) -> Value {
    let mut last_received = Map::new();
    for source in ["douyin-sdk", "dyhub", "userscript"] {
        let value = input
            .last_danmaku_at
            .get(source)
            .copied()
            .filter(|value| *value > 0);
        last_received.insert(
            source.to_string(),
            value.map(Value::from).unwrap_or(Value::Null),
        );
    }
    let stats = input.danmaku_stats.as_object();
    json!({
        "accepted": u64_field(stats, "accepted").unwrap_or(0),
        "auto": u64_field(stats, "auto").unwrap_or(0),
        "pending": u64_field(stats, "pending").unwrap_or(0),
        "ignored": u64_field(stats, "ignored").unwrap_or(0),
        "duplicate": u64_field(stats, "duplicate").unwrap_or(0),
        "roomBlocked": u64_field(stats, "roomBlocked").unwrap_or(0),
        "lastReceivedAt": Value::Object(last_received),
    })
}

fn build_connectors(sdk: &Value, dyhub: &Value, obs: &Value) -> Value {
    let sdk_status = sdk["status"].as_str().unwrap_or("unknown");
    let (sdk_compatibility, sdk_compatibility_detail) = if sdk_status == "unavailable" {
        (
            "unknown",
            "当前宿主未接入原生 SDK 监听器，无法确认运行时兼容性。",
        )
    } else {
        (
            "compatible",
            "原生 SDK 适配器已内置，可处理统一聊天事件与直播状态。",
        )
    };

    let dyhub_reachable = dyhub["reachable"].as_bool().unwrap_or(false);
    let dyhub_status = dyhub["status"].as_str().unwrap_or("unknown");
    let dyhub_error = dyhub["error"].as_str().unwrap_or_default();
    let (dyhub_compatibility, dyhub_compatibility_detail) =
        if dyhub_error == "dyhub-status-serialization" {
            (
                "unknown",
                "DyHub 状态无法序列化，不能确认其 API 响应是否兼容。",
            )
        } else if dyhub_reachable {
            ("compatible", "已通过本地 HTTP API 探测到 DyHub。")
        } else if dyhub_status == "not-configured" {
            ("compatible", "DyHub 适配器已内置，当前未启用。")
        } else {
            ("unknown", "DyHub 离线，无法确认其版本与 API 兼容性。")
        };

    let obs_reachable = obs["reachable"].as_bool().unwrap_or(false);
    let obs_error = obs["error"].as_str().unwrap_or_default();
    let (obs_compatibility, obs_compatibility_detail) = if obs_reachable {
        ("compatible", "已成功完成 OBS WebSocket v5 握手。")
    } else if obs_error == "obs-websocket-protocol-too-old" {
        (
            "incompatible",
            "OBS WebSocket 协议版本过旧，当前仅兼容 v5。",
        )
    } else if obs_error == "obs-websocket-authentication-failed" {
        ("compatible", "协议兼容，但 OBS WebSocket 认证配置失败。")
    } else {
        ("unknown", "未连接到 OBS，无法确认其 WebSocket 协议版本。")
    };

    json!({
        "douyinSdk": {
            "id": "douyin-sdk",
            "name": "抖音原生 SDK",
            "protocol": "douyin-live-sdk",
            "supported": true,
            "compatibility": {
                "status": sdk_compatibility,
                "detail": sdk_compatibility_detail,
            },
            "capabilities": [
                "chat-events",
                "live-status",
                "room-resolution",
                "automatic-reconnect",
            ],
            "limitations": [
                "原生 SDK 由独立组件提供",
                "仅聊天弹幕进入点歌路由",
                "不提供真实音频或推流播放回执",
            ],
        },
        "dyhub": {
            "id": "dyhub",
            "name": "DyHub 兼容接入",
            "protocol": "dyhub-http-webhook-v1",
            "supported": true,
            "compatibility": {
                "status": dyhub_compatibility,
                "detail": dyhub_compatibility_detail,
            },
            "capabilities": [
                "room-probe",
                "hmac-webhook",
                "automatic-reconnect",
                "webhook-self-heal",
            ],
            "limitations": [
                "可选外部组件，默认不捆绑",
                "仅兼容聊天事件与既有 HTTP API",
            ],
        },
        "userscript": {
            "id": "userscript",
            "name": "油猴脚本入口",
            "protocol": "http-userscript-v1",
            "supported": true,
            "compatibility": {
                "status": "compatible",
                "detail": "兼容入口 POST /ingest/danmaku 已启用。",
            },
            "capabilities": [
                "chat-events",
                "badge-metadata",
                "loopback-http-ingress",
            ],
            "limitations": [
                "请求必须显式发送 source=userscript",
                "必须包含 badge 字段（可为 null）",
            ],
        },
        "obs": {
            "id": "obs-websocket-v5",
            "name": "OBS WebSocket",
            "protocol": "obs-websocket-v5",
            "supported": true,
            "compatibility": {
                "status": obs_compatibility,
                "detail": obs_compatibility_detail,
            },
            "capabilities": [
                "scene-status",
                "overlay-detection",
                "overlay-fit",
                "virtual-camera-status",
            ],
            "limitations": [
                "需要 OBS WebSocket v5",
                "程序不会自动启动或修改 OBS 配置",
            ],
        },
    })
}

fn build_checks(input: &DiagnosticsInput, sdk: &Value, dyhub: &Value, obs: &Value) -> Vec<Value> {
    let mut checks = Vec::new();
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    checks.push(check(
        "service.http",
        "ok",
        "本地服务",
        format!(
            "舟粥电台 {} 本地诊断接口可用（{platform}）。",
            env!("CARGO_PKG_VERSION")
        ),
        None,
    ));
    checks.push(sdk_check(sdk, input.room_configured));
    checks.push(dyhub_check(dyhub, input.room_configured));
    if let Some(webhook_check) = dyhub_webhook_check(dyhub) {
        checks.push(webhook_check);
    }
    checks.push(obs_check(obs));
    if obs["reachable"].as_bool().unwrap_or(false) {
        if obs["vcam"].as_bool().unwrap_or(false) {
            checks.push(check(
                "connector.obs-virtual-camera",
                "ok",
                "OBS 虚拟摄像头",
                "OBS 虚拟摄像头正在运行。",
                None,
            ));
        } else {
            checks.push(check(
                "connector.obs-virtual-camera",
                "warn",
                "OBS 虚拟摄像头",
                "OBS 已连接，但虚拟摄像头未启动；仅在需要摄像头推流时使用。",
                Some("如需虚拟摄像头，请在 OBS 启动“虚拟摄像头”，并在直播伴侣选择 OBS Virtual Camera；不使用可忽略。"),
            ));
        }
    }
    checks.push(check(
        "connector.userscript",
        "ok",
        "油猴脚本入口",
        "POST /ingest/danmaku 兼容入口可用；脚本需发送 source=userscript 与 badge 字段。",
        None,
    ));
    checks.push(check(
        "playback.confirmation",
        "warn",
        "真实播放确认",
        format!(
            "已连接={}，已入队={}，待审核={}，已挂起={}，当前项={}，状态机={}；真实播放已确认=false。",
            sdk["connected"].as_bool().unwrap_or(false),
            input.queue_count,
            input.pending_count,
            input.suspended_count,
            input.current_present,
            allowed_runtime_status(&input.state_status),
        ),
        Some("当前未接入音频或推流播放回执；请在 OBS/直播伴侣人工确认画面与声音，不要将“已连接”“已入队”或“开始计时”当作已播放。"),
    ));
    checks
}

fn sdk_check(sdk: &Value, room_configured: bool) -> Value {
    let status = sdk["status"].as_str().unwrap_or("unknown");
    let detail = sdk["detail"].as_str().unwrap_or("SDK 状态未知。");
    match status {
        "connected" => check("connector.danmaku-sdk", "ok", "抖音原生 SDK", detail, None),
        "not-configured" => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("在控制台直播设置中填写并保存网页房间号或直播间链接。"),
        ),
        "idle" if room_configured => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("重新保存房间号或重新打开应用以触发监听，并查看应用日志。"),
        ),
        "resolving" | "connecting" | "reconnecting" => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("确认房间号或链接正确且网络/代理可用；SDK 会自动重试，稍后重查。"),
        ),
        "offline" => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("确认主播已开播，并改用当前场次的网页房间号或直播间链接；开播后等待自动重试。"),
        ),
        "ended" => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("下一场开播后确认房间号仍有效，必要时重新保存或重连。"),
        ),
        "error" => check(
            "connector.danmaku-sdk",
            "error",
            "抖音原生 SDK",
            detail,
            Some("检查房间号、网络与代理设置；修正后重查，必要时重启应用。"),
        ),
        "stopped" => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("重新打开应用以恢复原生弹幕监听。"),
        ),
        "unavailable" => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("请使用原生桌面程序启动；无界面测试宿主不会提供 SDK 监听器。"),
        ),
        _ => check(
            "connector.danmaku-sdk",
            "warn",
            "抖音原生 SDK",
            detail,
            Some("查看应用日志，并重新保存房间号或重启应用后重查。"),
        ),
    }
}

fn dyhub_check(dyhub: &Value, room_configured: bool) -> Value {
    if !room_configured || !dyhub["configured"].as_bool().unwrap_or(false) {
        return check(
            "connector.dyhub",
            "warn",
            "DyHub",
            "未配置房间，DyHub 可选外部组件未启用。",
            Some(
                "如需使用 DyHub，先填写房间号并启动用户自行安装的 DyHub；仅使用原生 SDK 时可忽略。",
            ),
        );
    }
    if !dyhub["reachable"].as_bool().unwrap_or(false) {
        return check(
            "connector.dyhub",
            "warn",
            "DyHub",
            "DyHub 未运行或本地 API 不可达（可选组件，不影响本地手动控制）。",
            Some("如使用 DyHub，请启动并确认本地 API 地址；不使用时忽略此项。"),
        );
    }
    match dyhub["status"].as_str().unwrap_or("unknown") {
        "live" => check(
            "connector.dyhub",
            "ok",
            "DyHub",
            "DyHub 房间已连接并处于直播状态；这是采集连接，不代表真实播放已确认。",
            None,
        ),
        "connecting" => check(
            "connector.dyhub",
            "warn",
            "DyHub",
            "DyHub 正在连接房间。",
            Some("等待连接完成；若长时间无进展，检查 DyHub 登录状态与房间号后调用 POST /fix/reconnect。"),
        ),
        "not-connected" => check(
            "connector.dyhub",
            "warn",
            "DyHub",
            "DyHub 可达，但当前房间未连接。",
            Some("在 DyHub 中连接该房间，或调用 POST /fix/reconnect 重试。"),
        ),
        "closed" => check(
            "connector.dyhub",
            "warn",
            "DyHub",
            "DyHub 房间已关闭或未开播。",
            Some("确认主播已开播；若正在直播，调用 POST /fix/reconnect 或检查 DyHub 登录状态。"),
        ),
        "error" => check(
            "connector.dyhub",
            "warn",
            "DyHub",
            "DyHub 报告房间采集错误。",
            Some("检查 DyHub 登录状态与房间号，调用 POST /fix/reconnect 后重查。"),
        ),
        _ => check(
            "connector.dyhub",
            "warn",
            "DyHub",
            "DyHub 返回未知房间状态。",
            Some("确认 DyHub 版本与 API 兼容，并调用 POST /fix/reconnect 后重查。"),
        ),
    }
}

fn dyhub_webhook_check(dyhub: &Value) -> Option<Value> {
    if !dyhub["configured"].as_bool().unwrap_or(false)
        || !dyhub["reachable"].as_bool().unwrap_or(false)
    {
        return None;
    }
    let webhook = dyhub["webhook"].as_str();
    let re_registered = dyhub["webhookReRegistered"].as_u64();
    match (webhook, re_registered) {
        (Some("ok"), _) => Some(check(
            "connector.dyhub-webhook",
            "ok",
            "DyHub Webhook",
            "DyHub Webhook 已注册。",
            None,
        )),
        (Some("error"), _) => Some(check(
            "connector.dyhub-webhook",
            "warn",
            "DyHub Webhook",
            "DyHub Webhook 自检或注册失败。",
            Some("确认 DyHub 可访问本机 /ingest/danmaku 且 dyhubSecret 一致；调用 POST /fix/reconnect 重新注册后重查。"),
        )),
        (_, Some(status)) if (200..300).contains(&status) => Some(check(
            "connector.dyhub-webhook",
            "ok",
            "DyHub Webhook",
            format!("DyHub Webhook 已重新注册（HTTP {status}）。"),
            None,
        )),
        (_, Some(status)) => Some(check(
            "connector.dyhub-webhook",
            "warn",
            "DyHub Webhook",
            format!("DyHub Webhook 重新注册返回 HTTP {status}。"),
            Some("检查 DyHub 日志、本机端口与 dyhubSecret 后调用 POST /fix/reconnect。"),
        )),
        _ => None,
    }
}

fn obs_check(obs: &Value) -> Value {
    let reachable = obs["reachable"].as_bool().unwrap_or(false);
    let process_running = obs["processRunning"].as_bool().unwrap_or(false);
    if reachable {
        let scene = obs["scene"].as_str().unwrap_or("未知");
        if obs["overlay"].as_bool().unwrap_or(false) {
            return check(
                "connector.obs",
                "ok",
                "OBS",
                format!("OBS 已连接（场景 {scene}），叠层源存在。"),
                None,
            );
        }
        return check(
            "connector.obs",
            "warn",
            "OBS",
            format!("OBS 已连接（场景 {scene}），但当前场景未找到“舟粥电台叠层”浏览器源。"),
            Some("在 OBS 当前场景添加浏览器源“舟粥电台叠层”，URL 指向本机 /overlay，或调用 POST /obs/sync-bounds。"),
        );
    }
    let error = obs["error"]
        .as_str()
        .unwrap_or("obs-websocket-not-configured");
    let process_detail = if process_running {
        "检测到 obs64 进程"
    } else {
        "未检测到 obs64 进程"
    };
    match error {
        "obs-websocket-protocol-too-old" => check(
            "connector.obs",
            "error",
            "OBS",
            "OBS WebSocket 协议版本过旧，当前仅兼容 v5。",
            Some("升级 OBS 至支持 WebSocket v5 的版本后重试。"),
        ),
        "obs-websocket-authentication-failed" => check(
            "connector.obs",
            "warn",
            "OBS",
            format!("OBS WebSocket 认证失败（{process_detail}）。"),
            Some("检查 OBS WebSocket 密码与本机配置是否一致；修改配置后重启应用。"),
        ),
        "obs-websocket-configuration-error" => check(
            "connector.obs",
            "error",
            "OBS",
            "OBS WebSocket 配置无法读取或不是有效 JSON。",
            Some("检查 %APPDATA%\\obs-studio\\plugin_config\\obs-websocket\\config.json；修复后重启应用。"),
        ),
        "obs-websocket-timeout" => check(
            "connector.obs",
            "warn",
            "OBS",
            format!("连接 OBS WebSocket 超时（{process_detail}）。"),
            Some("确认 OBS 正在运行且 WebSocket 端口未被占用，检查 OBS WebSocket 服务器设置后重查。"),
        ),
        "obs-websocket-connection-failed" => check(
            "connector.obs",
            "warn",
            "OBS",
            format!("无法连接 OBS WebSocket（{process_detail}）。"),
            Some("启动 OBS 并在 工具 → WebSocket 服务器设置 中启用服务器，确认端口与密码后重查。"),
        ),
        "obs-websocket-not-configured" => check(
            "connector.obs",
            "warn",
            "OBS",
            format!("未检测到已启用的 OBS WebSocket 配置（{process_detail}）。"),
            Some("启动 OBS，在 工具 → WebSocket 服务器设置 中启用服务器并确认端口/密码；本程序不会自动修改 OBS 配置。"),
        ),
        _ => check(
            "connector.obs",
            "warn",
            "OBS",
            format!("OBS WebSocket 不可用或返回协议错误（{process_detail}）。"),
            Some("确认 OBS 版本支持 WebSocket v5，并检查本机 WebSocket 配置、端口与密码后重查。"),
        ),
    }
}

fn check(
    id: &str,
    status: &str,
    title: &str,
    detail: impl Into<String>,
    fix: Option<&str>,
) -> Value {
    json!({
        "id": id,
        "status": status,
        "title": title,
        "detail": detail.into(),
        "fix": fix,
    })
}

fn summarize_checks(checks: &[Value]) -> (&'static str, usize, usize, usize) {
    let mut ok_count = 0;
    let mut warn_count = 0;
    let mut error_count = 0;
    for check in checks {
        match check["status"].as_str() {
            Some("ok") => ok_count += 1,
            Some("warn") => warn_count += 1,
            Some("error") => error_count += 1,
            _ => warn_count += 1,
        }
    }
    let status = if error_count > 0 {
        "error"
    } else if warn_count > 0 {
        "warn"
    } else {
        "ok"
    };
    (status, ok_count, warn_count, error_count)
}

fn sdk_label(status: &str) -> &'static str {
    match status {
        "connected" => "SDK 已连接",
        "not-configured" => "未配置房间",
        "idle" => "SDK 待机",
        "resolving" => "正在解析房间",
        "connecting" => "SDK 连接中",
        "reconnecting" => "SDK 重连中",
        "offline" => "房间未开播",
        "ended" => "直播已结束",
        "error" => "SDK 连接错误",
        "stopped" => "SDK 已停止",
        "unavailable" => "SDK 未接入",
        _ => "SDK 状态未知",
    }
}

fn sdk_detail(status: &str, error_code: Option<&str>, received: u64) -> String {
    match status {
        "connected" => format!("原生 SDK 已连接，累计收到 {received} 条弹幕。"),
        "not-configured" => "未配置抖音房间号，原生 SDK 尚未开始监听。".to_string(),
        "idle" => "原生 SDK 已就绪，等待房间监听启动。".to_string(),
        "resolving" => "正在解析直播房间。".to_string(),
        "connecting" => match error_code {
            Some("credential-handshake-failed") => {
                "获取 ttwid 凭据失败，正在继续握手或重试。".to_string()
            }
            _ => "正在连接弹幕流。".to_string(),
        },
        "reconnecting" => "弹幕流中断，SDK 正在重连。".to_string(),
        "offline" => "当前没有找到可监听的直播房间。".to_string(),
        "ended" => "直播已结束。".to_string(),
        "error" => match error_code {
            Some("sdk-init-failed") => "房间解析器初始化失败。".to_string(),
            Some("invalid-room") => "房间号或直播间链接无效。".to_string(),
            Some("room-resolve-failed") => "直播房间解析失败。".to_string(),
            Some("credential-handshake-failed") => "获取 ttwid 凭据失败。".to_string(),
            _ => "弹幕流连接失败。".to_string(),
        },
        "stopped" => "原生 SDK 监听已停止。".to_string(),
        "unavailable" => "当前宿主未接入原生弹幕监听器。".to_string(),
        _ => "SDK 状态未知。".to_string(),
    }
}

fn sdk_error_code(raw: &Value) -> Option<&'static str> {
    let object = raw.as_object();
    let state = string_field(object, "state");
    let label = string_field(object, "label");
    let detail = string_field(object, "detail");
    let haystack = format!("{label} {detail}").to_lowercase();
    if state == "unavailable" {
        return Some("native-host-unavailable");
    }
    if haystack.contains("ttwid") && haystack.contains("失败") {
        return Some("credential-handshake-failed");
    }
    if state == "error"
        || haystack.contains("连接错误")
        || haystack.contains("初始化失败")
        || haystack.contains("房间解析失败")
        || haystack.contains("房间号无效")
    {
        if haystack.contains("初始化失败") {
            return Some("sdk-init-failed");
        }
        if haystack.contains("房间号无效") || haystack.contains("invalid room") {
            return Some("invalid-room");
        }
        if haystack.contains("房间解析失败") || haystack.contains("resolve") {
            return Some("room-resolve-failed");
        }
        return Some("sdk-connection-error");
    }
    None
}

fn dyhub_error_code(
    object: Option<&Map<String, Value>>,
    configured: bool,
    reachable: bool,
) -> Option<&'static str> {
    if !configured {
        return Some("dyhub-room-not-configured");
    }
    if !reachable {
        return Some("dyhub-unreachable");
    }
    let raw = string_field(object, "error");
    match raw {
        "" => None,
        "dyhub-status-serialization" => Some("dyhub-status-serialization"),
        "dyhub-room-not-configured" => Some("dyhub-room-not-configured"),
        _ => Some("dyhub-error"),
    }
}

fn classify_obs_error(value: Option<&Value>, reachable: bool) -> Option<String> {
    if reachable {
        return None;
    }
    let raw = value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let code = if raw.is_empty() || raw == "obs-websocket-not-configured" {
        "obs-websocket-not-configured"
    } else if raw.contains("too old") {
        "obs-websocket-protocol-too-old"
    } else if raw.contains("authentication")
        || raw.contains("password")
        || raw.contains("rejected the identify")
    {
        "obs-websocket-authentication-failed"
    } else if raw.contains("configuration")
        || raw.contains("not valid json")
        || raw.contains("cannot read")
    {
        "obs-websocket-configuration-error"
    } else if raw.contains("timed out") || raw.contains("timeout") {
        "obs-websocket-timeout"
    } else if raw.contains("connection") {
        "obs-websocket-connection-failed"
    } else if raw.contains("protocol") || raw.contains("rpc") {
        "obs-websocket-protocol-error"
    } else {
        "obs-websocket-error"
    };
    Some(code.to_string())
}

fn normalize_webhook(value: Option<&Value>) -> Option<&'static str> {
    let text = value?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    if text == "ok" {
        Some("ok")
    } else {
        Some("error")
    }
}

fn normalize_action_outcome(value: Option<&Value>) -> Value {
    let Some(value) = value else {
        return Value::Null;
    };
    match value {
        Value::Number(number) => number
            .as_u64()
            .filter(|status| (100..600).contains(status))
            .map(|status| json!({"kind": "http", "status": status}))
            .unwrap_or(Value::Null),
        Value::String(text) => json!({"kind": "error", "code": action_error_code(text)}),
        Value::Object(object) => {
            if let Some(status) = object
                .get("HttpStatus")
                .and_then(Value::as_u64)
                .filter(|status| (100..600).contains(status))
            {
                json!({"kind": "http", "status": status})
            } else if let Some(text) = object.get("Error").and_then(Value::as_str) {
                json!({"kind": "error", "code": action_error_code(text)})
            } else {
                Value::Null
            }
        }
        _ => Value::Null,
    }
}

fn action_error_code(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        "timeout"
    } else if lower.contains("network") || lower.contains("connect") {
        "network"
    } else if lower.contains("invalid response") || lower.contains("decode") {
        "invalid-response"
    } else {
        "dyhub-action-failed"
    }
}

fn http_status_field(value: Option<&Value>) -> Option<u16> {
    let status = value?.as_u64()?;
    (100..600)
        .contains(&status)
        .then(|| u16::try_from(status).ok())
        .flatten()
}

fn safe_step(value: Option<&Value>) -> Value {
    let Some(text) = value.and_then(Value::as_str).map(str::trim) else {
        return Value::Null;
    };
    if text.is_empty() {
        return Value::Null;
    }
    match text {
        "listening" | "resolving" | "connecting" | "waiting" | "idle" | "error" | "unknown" => {
            Value::String(text.to_string())
        }
        _ => Value::String("unknown".to_string()),
    }
}

fn normalize_overlay_size(value: Option<&Value>) -> Value {
    let Some(items) = value.and_then(Value::as_array) else {
        return Value::Null;
    };
    if items.len() != 2 {
        return Value::Null;
    }
    let Some(width) = items[0].as_i64().filter(|value| *value > 0) else {
        return Value::Null;
    };
    let Some(height) = items[1].as_i64().filter(|value| *value > 0) else {
        return Value::Null;
    };
    json!([width, height])
}

fn allowed_sdk_state(value: &str) -> &'static str {
    match value {
        "idle" => "idle",
        "resolving" => "resolving",
        "connecting" => "connecting",
        "live" => "live",
        "reconnecting" => "reconnecting",
        "offline" => "offline",
        "ended" => "ended",
        "error" => "error",
        "stopped" => "stopped",
        "unavailable" => "unavailable",
        _ => "unknown",
    }
}

fn allowed_dyhub_status(value: &str) -> &'static str {
    match value {
        "live" => "live",
        "connecting" => "connecting",
        "not-connected" => "not-connected",
        "closed" => "closed",
        "error" => "error",
        _ => "unknown",
    }
}

fn allowed_runtime_status(value: &str) -> &'static str {
    match value {
        "idle" => "idle",
        "singing" => "singing",
        "break" => "break",
        _ => "unknown",
    }
}

fn sanitize_endpoint_origin(raw: &str, sensitive_values: &[String]) -> Option<String> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://")?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "http" && scheme_lower != "https" {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return None;
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, host_port)| host_port)
        .unwrap_or(authority);
    if host_port.is_empty()
        || host_port
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return None;
    }
    Some(redact_text(
        &format!("{scheme}://{host_port}"),
        sensitive_values,
        120,
    ))
}

fn sanitize_text_field(
    value: Option<&Value>,
    sensitive_values: &[String],
    max_chars: usize,
) -> Option<String> {
    let raw = value?.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(redact_text(raw, sensitive_values, max_chars))
}

fn redact_text(raw: &str, sensitive_values: &[String], max_chars: usize) -> String {
    let mut text: String = raw
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    for sensitive in sensitive_values {
        let sensitive = sensitive.trim();
        if !sensitive.is_empty() {
            text = text.replace(sensitive, "<redacted>");
        }
    }
    text = URL_USERINFO
        .replace_all(&text, "${1}<redacted>@")
        .into_owned();
    text = KEY_VALUE_SECRET
        .replace_all(&text, "$1=<redacted>")
        .into_owned();
    text = SIGNATURE_VALUE
        .replace_all(&text, "sha256=<redacted>")
        .into_owned();
    if text.chars().count() > max_chars {
        let mut truncated: String = text.chars().take(max_chars).collect();
        truncated.push('…');
        truncated
    } else {
        text
    }
}

fn string_field<'a>(object: Option<&'a Map<String, Value>>, key: &str) -> &'a str {
    object
        .and_then(|object| object.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn bool_field(object: Option<&Map<String, Value>>, key: &str) -> Option<bool> {
    object
        .and_then(|object| object.get(key))
        .and_then(Value::as_bool)
}

fn u64_field(object: Option<&Map<String, Value>>, key: &str) -> Option<u64> {
    object
        .and_then(|object| object.get(key))
        .and_then(Value::as_u64)
}

fn positive_i64_field(object: Option<&Map<String, Value>>, key: &str) -> Option<i64> {
    object
        .and_then(|object| object.get(key))
        .and_then(Value::as_i64)
        .filter(|value| *value > 0)
}
