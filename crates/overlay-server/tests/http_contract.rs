use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use tempfile::TempDir;
use tokio::sync::{watch, Mutex};
use tower::ServiceExt;
use zhouzhou_application::{CoreRuntime, LastSession, RuntimePersistence, StoredSession};
use zhouzhou_domain::{SessionSlice, SongLibrary, StoredEvent};
use zhouzhou_overlay_server::{build_router, HostActions, ServerContext};

struct TestApp {
    router: axum::Router,
    _data: TempDir,
}

fn test_app(settings: Value) -> TestApp {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let runtime = CoreRuntime::fresh(settings, SongLibrary::default(), 1_000);
    let context = ServerContext::new(
        Arc::new(Mutex::new(runtime)),
        assets,
        data.path().to_path_buf(),
    );
    TestApp {
        router: build_router(context),
        _data: data,
    }
}

#[derive(Default)]
struct MockHost {
    calls: std::sync::Mutex<Vec<String>>,
}

impl HostActions for MockHost {
    fn window_topmost(&self, on: bool) -> Result<Value, String> {
        self.calls.lock().unwrap().push(format!("window:{on}"));
        Ok(json!({"windows": 2, "topped": if on { 1 } else { 0 }}))
    }

    fn obs_sync_bounds(&self, bounds: &Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push("obs-sync".to_string());
        Ok(json!({"skipped": false, "bounds": bounds}))
    }

    fn reconnect_dyhub(&self) -> Value {
        self.calls
            .lock()
            .unwrap()
            .push("dyhub-reconnect".to_string());
        json!({"reachable": true, "status": "live"})
    }

    fn dyhub_status(&self) -> Value {
        json!({"reachable": true, "status": "live"})
    }

    fn obs_status(&self) -> Value {
        json!({"reachable": true, "scene": "Main"})
    }

    fn danmaku_status(&self) -> Value {
        json!({"state": "ok", "label": "mock", "detail": "mock"})
    }
}

struct ScenarioHost {
    sdk: Value,
    dyhub: Value,
    obs: Value,
}

impl HostActions for ScenarioHost {
    fn window_topmost(&self, _on: bool) -> Result<Value, String> {
        Err("not-used".to_string())
    }

    fn obs_sync_bounds(&self, _bounds: &Value) -> Result<Value, String> {
        Err("not-used".to_string())
    }

    fn reconnect_dyhub(&self) -> Value {
        self.dyhub.clone()
    }

    fn dyhub_status(&self) -> Value {
        self.dyhub.clone()
    }

    fn obs_status(&self) -> Value {
        self.obs.clone()
    }

    fn danmaku_status(&self) -> Value {
        self.sdk.clone()
    }
}

fn request(method: Method, uri: &str, body: impl Into<Body>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.into())
        .unwrap()
}

async fn response_json(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn find_check<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["id"] == id)
        .unwrap_or_else(|| panic!("missing diagnostic check {id}: {body}"))
}

#[tokio::test]
async fn walkman_frame_tracks_the_same_live_state_as_the_console() {
    let app = test_app(json!({
        "layout": {"panel": {"form":"walkman","showArt":true,"showList":true,"barSec":240},
            "ambient": {"on":true,"kind":"sakura"}},
        "statusTexts": {"prestream":"未开播","singing":"演唱中","break":"中场休息"}
    }));
    let frame = || async {
        let response = app
            .router
            .clone()
            .oneshot(request(Method::GET, "/render/walkman.svg", Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "image/svg+xml; charset=utf-8"
        );
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    };
    let action = |command: Value| {
        let router = app.router.clone();
        async move {
            let response = router
                .oneshot(request(Method::POST, "/action", command.to_string()))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
    };
    let idle = frame().await;
    assert!(idle.contains("未开播") && idle.contains(r#"id="play""#));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_ne!(
        idle,
        frame().await,
        "particles should move before going live"
    );
    action(json!({"name":"addSong","args":{"value":"首曲 & 测试"}})).await;
    action(json!({"name":"addSong","args":{"value":"第二首"}})).await;
    action(json!({"name":"F1"})).await;
    let playing = frame().await;
    assert!(playing.contains("演唱中") && playing.contains(r#"id="pause""#));
    assert!(playing.contains("首曲 &amp; 测试") && playing.contains("第二首"));
    assert!(playing.contains(r#"id="row-1""#));
    let disc = |svg: &str| {
        svg.split_once(r#"id="vinyl" transform="rotate("#)
            .unwrap()
            .1
            .split(')')
            .next()
            .unwrap()
            .to_owned()
    };
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let advanced = frame().await;
    assert_ne!(disc(&playing), disc(&advanced));
    assert!(!advanced.contains("00:00 / 04:00"));
    action(json!({"name":"F2"})).await;
    let resting = frame().await;
    assert!(resting.contains("中场休息") && resting.contains(r#"id="play""#));
    assert!(resting.contains(" / 休息 "));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(disc(&resting), disc(&frame().await));
    action(json!({"name":"F2"})).await;
    assert!(frame().await.contains(r#"id="pause""#));
    action(json!({"name":"F1"})).await;
    let next = frame().await;
    assert!(next.contains("第二首") && !next.contains("首曲 &amp; 测试"));
}

#[tokio::test]
async fn redirects_assets_and_cors_match_legacy_paths() {
    let app = test_app(json!({}));
    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(response.headers()[header::LOCATION], "/dock");

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/overlay?edit=1", Body::empty()))
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::LOCATION],
        "/overlay/index.html?edit=1"
    );

    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, "/dock?view=test", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.headers()[header::LOCATION],
        "/dock/index.html?view=test"
    );

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/overlay/index.html", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert!(response.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/html"));

    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, "/overlay/index.html", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/fonts/manifest.json", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/json; charset=utf-8"
    );
    let etag = response.headers()[header::ETAG].clone();
    let response = Request::builder()
        .method(Method::GET)
        .uri("/fonts/manifest.json")
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .unwrap();
    let response = app.router.clone().oneshot(response).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/fonts/NotoSansSC-Regular.ttf",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert!(!response.headers().contains_key(header::ETAG));

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/shared/..%2F..%2FCargo.toml",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        response.status(),
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ));
}

#[tokio::test]
async fn action_state_backup_and_settings_flow() {
    let app = test_app(json!({
        "style":{"opacity":1,"colorText":"#abc"},
        "statusTexts":{"idle":"待机","singing":"演唱中"}
    }));
    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/action",
            json!({"name":"addSong","args":{"value":"晴天"}}).to_string(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["events"][0]["type"], "queue_add");

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/state", Body::empty()))
        .await
        .unwrap();
    let (_, state) = response_json(response).await;
    assert_eq!(state["state"]["queue"][0]["title"], "晴天");
    assert_eq!(state["state"]["N"], 1);

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/action",
            json!({"name":"removeItem","args":{"itemId":"missing"}}).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/action",
            json!({"name":"unknownAction"}).to_string(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "unknown-action");

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/settings",
            json!({
                "style":{"opacity":0.8,"colorTitle":"#fff"},
                "statusTexts":{"idle":"空闲"},
                "custom":{"kept":true}
            })
            .to_string(),
        ))
        .await
        .unwrap();
    let (_, settings) = response_json(response).await;
    assert_eq!(settings["style"]["opacity"], 0.8);
    assert_eq!(settings["style"]["colorTitle"], "#fff");
    assert_eq!(settings["style"]["colorText"], "#abc");
    assert_eq!(settings["statusTexts"]["idle"], "空闲");
    assert_eq!(settings["statusTexts"]["singing"], "演唱中");
    assert_eq!(settings["custom"]["kept"], true);

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/backup", Body::empty()))
        .await
        .unwrap();
    let (_, backup) = response_json(response).await;
    assert_eq!(backup["version"], 1);
    assert_eq!(backup["library"]["songs"].as_array().unwrap().len(), 0);
    let exported_at = backup["exportedAt"].as_str().unwrap();
    assert!(exported_at.ends_with('Z'));
    assert_eq!(
        exported_at.split_once('.').map(|(_, rest)| rest.len()),
        Some(4),
        "exportedAt should match JavaScript ISO millisecond format: {exported_at}"
    );

    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, "/backup", backup.to_string()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["songs"], 0);

    let malformed_library = json!({
        "settings":{"theme":"kept"},
        "library":{"songs":"not-an-array"}
    });
    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/backup",
            malformed_library.to_string(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["songs"], 0);
}

#[tokio::test]
async fn health_includes_legacy_danmaku_timestamp_keys_and_json_headers() {
    let app = test_app(json!({}));
    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/health", Body::empty()))
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/json; charset=utf-8"
    );
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["lastDanmakuAt"]["userscript"], Value::Null);
    assert_eq!(body["lastDanmakuAt"]["dyhub"], Value::Null);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        body["platform"],
        format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
    );
    assert_eq!(body["diagnosticsEndpoint"], "/diagnostics");
}

#[tokio::test]
async fn diagnostics_report_capabilities_redact_credentials_and_separate_playback() {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut runtime = CoreRuntime::fresh(
        json!({
            "anchor": {"roomId": "728800"},
            "dyhubSecret": "super-secret-token-123",
            "dyhubUrl": "http://dyuser:dypass@127.0.0.1:8757?token=abc",
            "autoStartOnLive": true,
            "overlayFit": true
        }),
        SongLibrary::default(),
        1_000,
    );
    runtime
        .perform_action("addSong", json!({"value": "晴天"}), 1_000)
        .unwrap();
    let host = Arc::new(ScenarioHost {
        sdk: json!({
            "state": "live",
            "connected": true,
            "collector": "douyin-sdk",
            "label": "SDK 已连接 · 收到弹幕",
            "detail": "connected with super-secret-token-123 at http://u:p@host?token=abc",
            "roomId": "728800",
            "resolvedRoomId": "7725019966017915675",
            "received": 3,
            "lastAt": 100,
            "lastMessage": "小舟：隐私弹幕内容",
            "recentMessages": [{"text": "隐私弹幕内容"}],
            "recentEvents": [{"text": "隐私弹幕内容"}]
        }),
        dyhub: json!({
            "configured": true,
            "reachable": true,
            "status": "live",
            "step": "listening",
            "msgs": 5,
            "startedAt": 1_000,
            "webhook": "ok",
            "webhookReRegistered": 201,
            "baseUrl": "http://dyuser:dypass@127.0.0.1:8757/private-path?token=abc#frag",
            "roomId": "728800",
            "lastReconnectResult": 202
        }),
        obs: json!({
            "configured": true,
            "reachable": true,
            "processRunning": true,
            "scene": "Main",
            "overlay": true,
            "overlaySize": [1080, 1920],
            "vcam": true
        }),
    });
    let context = ServerContext::new(
        Arc::new(Mutex::new(runtime)),
        assets,
        data.path().to_path_buf(),
    )
    .with_host(host);
    let router = build_router(context);

    let response = router
        .oneshot(request(Method::GET, "/diagnostics", Body::empty()))
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/json; charset=utf-8"
    );
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schemaVersion"], 1);
    assert_eq!(body["ok"], true);
    assert_eq!(body["status"], "warn");
    assert_eq!(body["service"]["name"], "zhouzhou-radio");
    assert_eq!(body["service"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["service"]["platform"]["os"], std::env::consts::OS);
    assert_eq!(body["service"]["platform"]["arch"], std::env::consts::ARCH);
    assert_eq!(body["configuration"]["roomConfigured"], true);
    assert_eq!(body["configuration"]["dyhubSecretConfigured"], true);

    assert_eq!(body["danmakuSdk"]["status"], "connected");
    assert_eq!(body["danmakuSdk"]["connected"], true);
    assert_eq!(body["danmakuSdk"]["received"], 3);
    assert_eq!(body["danmakuSdk"]["resolved"], true);
    assert!(body["danmakuSdk"].get("roomId").is_none());
    assert!(body["danmakuSdk"].get("lastMessage").is_none());
    assert_eq!(body["dyhub"]["reachable"], true);
    assert_eq!(body["dyhub"]["status"], "live");
    assert_eq!(body["dyhub"]["endpointOrigin"], "http://127.0.0.1:8757");
    assert!(body["dyhub"].get("roomId").is_none());
    assert_eq!(body["obs"]["reachable"], true);
    assert_eq!(body["obs"]["overlay"], true);
    assert_eq!(body["obs"]["overlaySize"], json!([1080, 1920]));

    let sdk_connector = &body["connectors"]["douyinSdk"];
    assert_eq!(sdk_connector["supported"], true);
    assert_eq!(sdk_connector["compatibility"]["status"], "compatible");
    assert!(sdk_connector["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("chat-events")));
    let obs_connector = &body["connectors"]["obs"];
    assert_eq!(obs_connector["compatibility"]["status"], "compatible");
    assert!(obs_connector["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("overlay-fit")));
    assert_eq!(body["ingress"]["endpoint"], "/ingest/danmaku");
    assert_eq!(body["ingress"]["dyhubSignature"], "hmac-sha256-required");

    assert_eq!(body["queue"]["queued"], 1);
    assert_eq!(body["playback"]["confirmed"], false);
    assert_eq!(body["playback"]["connected"], true);
    assert_eq!(body["playback"]["queued"], 1);
    assert!(body["playback"]["note"]
        .as_str()
        .unwrap()
        .contains("真实播放已确认"));
    assert_eq!(find_check(&body, "playback.confirmation")["status"], "warn");
    assert_eq!(find_check(&body, "connector.danmaku-sdk")["status"], "ok");
    assert_eq!(find_check(&body, "connector.dyhub")["status"], "ok");
    assert_eq!(find_check(&body, "connector.obs")["status"], "ok");

    let serialized = body.to_string();
    for forbidden in [
        "super-secret-token-123",
        "dyuser",
        "dypass",
        "token=abc",
        "private-path",
        "隐私弹幕内容",
        "728800",
        "7725019966017915675",
        "\"dyhubSecret\":",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "diagnostics leaked {forbidden}: {serialized}"
        );
    }
}

#[tokio::test]
async fn diagnostics_handle_unconfigured_and_offline_connectors_without_500() {
    let app = test_app(json!({}));
    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/diagnostics", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["status"], "warn");
    assert_eq!(body["danmakuSdk"]["status"], "unavailable");
    assert_eq!(body["dyhub"]["configured"], false);
    assert_eq!(body["dyhub"]["status"], "not-configured");
    assert_eq!(body["obs"]["configured"], false);
    assert_eq!(body["obs"]["reachable"], false);
    assert_eq!(body["obs"]["error"], "obs-websocket-not-configured");
    assert_eq!(body["playback"]["confirmed"], false);
    assert_eq!(find_check(&body, "service.http")["status"], "ok");
    for (id, expected) in [
        ("connector.danmaku-sdk", "warn"),
        ("connector.dyhub", "warn"),
        ("connector.obs", "warn"),
        ("playback.confirmation", "warn"),
    ] {
        let check = find_check(&body, id);
        assert_eq!(check["status"], expected);
        assert!(
            check["fix"]
                .as_str()
                .is_some_and(|fix| !fix.trim().is_empty()),
            "{id} must include an actionable fix: {check}"
        );
    }
    for check in body["checks"].as_array().unwrap() {
        let check_status = check["status"].as_str().unwrap();
        assert!(matches!(check_status, "ok" | "warn" | "error"));
        if check_status != "ok" {
            assert!(check["fix"].as_str().is_some_and(|fix| !fix.is_empty()));
        }
    }
}

#[tokio::test]
async fn diagnostics_classify_obs_incompatibility_and_offline_dyhub() {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let runtime = CoreRuntime::fresh(
        json!({
            "anchor": {"roomId": "12345"},
            "dyhubSecret": "secret-abc"
        }),
        SongLibrary::default(),
        1_000,
    );
    let host = Arc::new(ScenarioHost {
        sdk: json!({
            "state": "connecting",
            "connected": false,
            "detail": "secret-abc should never be returned",
            "received": 0
        }),
        dyhub: json!({
            "configured": true,
            "reachable": false,
            "status": "unknown",
            "error": "connection refused with secret-abc"
        }),
        obs: json!({
            "configured": true,
            "reachable": false,
            "processRunning": true,
            "error": "OBS WebSocket protocol error: OBS WebSocket protocol is too old",
            "password": "secret-abc"
        }),
    });
    let router = build_router(
        ServerContext::new(
            Arc::new(Mutex::new(runtime)),
            assets,
            data.path().to_path_buf(),
        )
        .with_host(host),
    );

    let response = router
        .oneshot(request(Method::GET, "/diagnostics", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], false);
    assert_eq!(body["status"], "error");
    assert_eq!(body["obs"]["error"], "obs-websocket-protocol-too-old");
    assert_eq!(
        body["connectors"]["obs"]["compatibility"]["status"],
        "incompatible"
    );
    assert_eq!(body["dyhub"]["status"], "unreachable");
    assert_eq!(body["dyhub"]["error"], "dyhub-unreachable");
    let obs_check = find_check(&body, "connector.obs");
    assert_eq!(obs_check["status"], "error");
    assert!(obs_check["fix"].as_str().unwrap().contains("升级 OBS"));
    assert_eq!(find_check(&body, "connector.dyhub")["status"], "warn");
    assert_eq!(find_check(&body, "connector.danmaku-sdk")["status"], "warn");
    assert!(!body.to_string().contains("secret-abc"));
    assert!(!body.to_string().contains("connection refused"));
}

#[tokio::test]
async fn filesystem_static_assets_allow_nested_files_but_confine_roots() {
    let app = test_app(json!({}));
    let frames = app._data.path().join("frames");
    let nested = frames.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("frame.png"), b"nested-frame").unwrap();
    std::fs::write(app._data.path().join("secret.txt"), b"must-not-leak").unwrap();

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/frames/nested/frame.png",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .as_ref(),
        b"nested-frame"
    );

    for uri in [
        "/frames/..%2Fsecret.txt",
        "/frames/%2e%2e%2fsecret.txt",
        "/frames/..%5Csecret.txt",
    ] {
        let response = app
            .router
            .clone()
            .oneshot(request(Method::GET, uri, Body::empty()))
            .await
            .unwrap();
        assert!(
            matches!(
                response.status(),
                StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST
            ),
            "unexpected status for {uri}: {}",
            response.status()
        );
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(!body
            .windows(b"must-not-leak".len())
            .any(|part| part == b"must-not-leak"));
    }
}

#[tokio::test]
async fn host_hooks_preserve_legacy_response_shapes() {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let runtime = CoreRuntime::fresh(json!({}), SongLibrary::default(), 1_000);
    let host = Arc::new(MockHost::default());
    let context = ServerContext::new(
        Arc::new(Mutex::new(runtime)),
        assets,
        data.path().to_path_buf(),
    )
    .with_host(host.clone());
    let router = build_router(context);

    let response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/window/top",
            json!({"on": true}).to_string(),
        ))
        .await
        .unwrap();
    let (_, body) = response_json(response).await;
    assert_eq!(
        body,
        json!({"ok": true, "on": true, "windows": 2, "topped": 1})
    );

    let response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/layout/bounds",
            json!({"x":10,"y":20,"w":300,"h":400}).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .clone()
        .oneshot(request(Method::POST, "/obs/sync-bounds", Body::empty()))
        .await
        .unwrap();
    let (_, body) = response_json(response).await;
    assert_eq!(body["ok"], true);
    assert_eq!(body["bounds"]["w"], 300);
    assert_eq!(body["fit"]["skipped"], false);

    let response = router
        .clone()
        .oneshot(request(Method::POST, "/fix/reconnect", Body::empty()))
        .await
        .unwrap();
    let (_, body) = response_json(response).await;
    assert_eq!(body, json!({"ok": true}));

    let response = router
        .clone()
        .oneshot(request(Method::GET, "/health", Body::empty()))
        .await
        .unwrap();
    let (_, body) = response_json(response).await;
    assert_eq!(body["obs"]["scene"], "Main");
    assert_eq!(body["dyhub"]["status"], "live");
    let calls = host.calls.lock().unwrap().clone();
    assert!(calls.contains(&"window:true".to_string()));
    assert!(calls.contains(&"obs-sync".to_string()));
    assert!(calls.contains(&"dyhub-reconnect".to_string()));
}

#[tokio::test]
async fn signed_dyhub_webhook_is_routed_and_bad_signature_rejected() {
    let app = test_app(json!({
        "dyhubSecret":"test-secret",
        "anchor":{"roomId":"42"}
    }));
    let payload = serde_json::to_vec(&json!({
        "type":"chat",
        "data":{"content":"[比心] 排队 晴天"},
        "user":{"nickname":"小舟","fansClub":{"name":"舟舟","level":6}},
        "roomId":"42",
        "ts":9999
    }))
    .unwrap();
    let mut mac = Hmac::<Sha256>::new_from_slice(b"test-secret").unwrap();
    mac.update(&payload);
    let signature = format!("sha256={:x}", mac.finalize().into_bytes());

    let mut request_builder = Request::builder()
        .method(Method::POST)
        .uri("/ingest/danmaku");
    request_builder = request_builder
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-dyhub-signature", signature);
    let response = app
        .router
        .clone()
        .oneshot(request_builder.body(Body::from(payload.clone())).unwrap())
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["decision"], "auto");
    assert_eq!(body["events"][0]["type"], "request_auto");

    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, "/ingest/danmaku", payload))
        .await
        .unwrap();
    let (_, body) = response_json(response).await;
    assert_eq!(body["error"], "bad-signature");
}

#[tokio::test]
async fn frame_upload_validates_type_size_and_serves_file() {
    let app = test_app(json!({}));
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend(vec![0u8; 128]);
    let payload = json!({
        "name":"art_测试.png",
        "data":format!("data:image/png;base64,{}", STANDARD.encode(&png))
    });
    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, "/frames", payload.to_string()))
        .await
        .unwrap();
    let (_, body) = response_json(response).await;
    assert_eq!(body["ok"], true);
    let name = body["name"].as_str().unwrap().to_string();
    assert!(name.ends_with(".png"));

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            &format!("/frames/{name}"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .as_ref(),
        png
    );

    let invalid = json!({
        "name":"evil.jpg",
        "data":format!("data:image/jpeg;base64,{}", STANDARD.encode(&png))
    });
    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, "/frames", invalid.to_string()))
        .await
        .unwrap();
    let (_, body) = response_json(response).await;
    assert_eq!(body["ok"], false);
}

#[tokio::test]
async fn sse_sends_initial_state_and_action_notifications() {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let runtime = CoreRuntime::fresh(json!({}), SongLibrary::default(), 1_000);
    let (shutdown_tx, mut shutdown_rx) = watch::channel(());
    let context = ServerContext::new(
        Arc::new(Mutex::new(runtime)),
        assets,
        data.path().to_path_buf(),
    )
    .with_shutdown(shutdown_tx);
    let router = build_router(context);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.changed().await;
            })
            .await
            .unwrap();
    });

    let client = reqwest::Client::new();
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        client.get(format!("http://{address}/events")).send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(response.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "no-cache, no-transform"
    );
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    let mut stream = response.bytes_stream();
    let first = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first_text = String::from_utf8_lossy(&first);
    assert!(first_text.contains("event: state"));
    assert!(first_text.contains("serverTime"));

    let action = client
        .post(format!("http://{address}/action"))
        .json(&json!({"name":"addSong","args":{"value":"晴天"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(action.status(), StatusCode::OK);

    let mut combined = String::new();
    for _ in 0..4 {
        let chunk = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        combined.push_str(&String::from_utf8_lossy(&chunk));
        if combined.contains("event: state") && combined.contains("晴天") {
            break;
        }
    }
    assert!(combined.contains("晴天"));

    let response = client
        .post(format!("http://{address}/shutdown"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let _ = response.bytes().await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(chunk) = stream.next().await {
            chunk.unwrap();
        }
    })
    .await
    .expect("shutdown must release active overlay streams");
    drop(client);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn statistics_endpoint_reports_requests_sung_and_undo() {
    let app = test_app(json!({"autoApproveLevel": 99}));
    let ingest = json!({
        "source":"userscript",
        "nick":"小舟",
        "badge":{"name":"粉丝团","level":1},
        "text":"排队 晴天",
        "ts":123
    });
    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, "/ingest/danmaku", ingest.to_string()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["decision"], "pending");
    assert_eq!(body["events"][0]["type"], "request_in");

    let action = |command: Value| {
        let router = app.router.clone();
        async move {
            let response = router
                .oneshot(request(Method::POST, "/action", command.to_string()))
                .await
                .unwrap();
            let (status, body) = response_json(response).await;
            assert_eq!(status, StatusCode::OK);
            body
        }
    };
    let fetch = |router: axum::Router| async move {
        let response = router
            .oneshot(request(Method::GET, "/statistics", Body::empty()))
            .await
            .unwrap();
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/json; charset=utf-8"
        );
        response_json(response).await
    };

    let approved = action(json!({"name":"approve","args":{}})).await;
    assert_eq!(approved["events"][0]["type"], "request_approve");
    action(json!({"name":"F1","args":{}})).await;
    action(json!({"name":"F1","args":{}})).await;

    let (status, stats) = fetch(app.router.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let start = stats["weekStartMs"].as_i64().unwrap();
    let end = stats["weekEndMs"].as_i64().unwrap();
    let generated = stats["generatedAt"].as_i64().unwrap();
    assert!(start <= generated && generated < end);
    assert!(stats["weekLabel"].as_str().unwrap().contains('月'));
    assert_eq!(stats["sessionCount"], 1);
    assert_eq!(stats["totalRequests"], 1);
    assert_eq!(stats["weeklyRequests"], 1);
    assert_eq!(stats["totalSung"], 1);
    assert_eq!(stats["weeklySung"], 1);
    assert_eq!(stats["songs"][0]["title"], "晴天");
    assert_eq!(stats["songs"][0]["requests"], 1);
    assert_eq!(stats["songs"][0]["sung"], 1);
    assert_eq!(stats["songs"][0]["weeklyRequests"], 1);
    assert_eq!(stats["songs"][0]["weeklySung"], 1);
    assert_eq!(stats["weeklyHottest"][0]["title"], "晴天");
    assert_eq!(stats["fans"][0]["nick"], "小舟");
    assert_eq!(stats["fans"][0]["requests"], 1);
    assert_eq!(stats["fans"][0]["sung"], 1);
    assert_eq!(stats["fans"][0]["weeklyRequests"], 1);
    assert_eq!(stats["fans"][0]["weeklySung"], 1);

    let undone = action(json!({"name":"F4","args":{}})).await;
    assert_eq!(undone["events"][0]["type"], "undo");
    let (status, stats) = fetch(app.router.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stats["totalRequests"], 1);
    assert_eq!(stats["weeklyRequests"], 1);
    assert_eq!(stats["totalSung"], 0);
    assert_eq!(stats["weeklySung"], 0);
    assert_eq!(stats["songs"][0]["requests"], 1);
    assert_eq!(stats["songs"][0]["sung"], 0);
    assert_eq!(stats["songs"][0]["weeklyRequests"], 1);
    assert_eq!(stats["songs"][0]["weeklySung"], 0);
    assert_eq!(stats["weeklyHottest"][0]["title"], "晴天");
    assert_eq!(stats["fans"][0]["requests"], 1);
    assert_eq!(stats["fans"][0]["sung"], 0);
    assert_eq!(stats["fans"][0]["weeklyRequests"], 1);
    assert_eq!(stats["fans"][0]["weeklySung"], 0);
}

struct MemorySessionRecord {
    session_id: String,
    created_at: i64,
    status: String,
    archived_at: Option<i64>,
    events: Vec<StoredEvent>,
}

struct MemoryPersistence {
    current: String,
    sessions: Vec<MemorySessionRecord>,
}

impl MemoryPersistence {
    fn new(current: &str, events: &[StoredEvent]) -> Self {
        Self {
            current: current.to_string(),
            sessions: vec![MemorySessionRecord {
                session_id: current.to_string(),
                created_at: events.first().map(|event| event.t).unwrap_or(0),
                status: "active".to_string(),
                archived_at: None,
                events: events.to_vec(),
            }],
        }
    }
}

impl RuntimePersistence for MemoryPersistence {
    fn append_events(&mut self, session_id: &str, events: &[StoredEvent]) -> Result<(), String> {
        if let Some(record) = self
            .sessions
            .iter_mut()
            .find(|record| record.session_id == session_id)
        {
            record.events.extend_from_slice(events);
        } else {
            self.sessions.push(MemorySessionRecord {
                session_id: session_id.to_string(),
                created_at: events.first().map(|event| event.t).unwrap_or(0),
                status: "active".to_string(),
                archived_at: None,
                events: events.to_vec(),
            });
        }
        self.current = session_id.to_string();
        Ok(())
    }

    fn replace_session(&mut self, session_id: &str, events: &[StoredEvent]) -> Result<(), String> {
        let at = events.first().map(|event| event.t).unwrap_or(0);
        for record in &mut self.sessions {
            if record.session_id == self.current && record.status != "archived" {
                record.status = "archived".to_string();
                record.archived_at = Some(at);
            }
        }
        self.sessions.push(MemorySessionRecord {
            session_id: session_id.to_string(),
            created_at: at,
            status: "active".to_string(),
            archived_at: None,
            events: events.to_vec(),
        });
        self.current = session_id.to_string();
        Ok(())
    }

    fn set_last(&mut self, _last: Option<&LastSession>) -> Result<(), String> {
        Ok(())
    }

    fn dismiss_last(&mut self, _session_id: &str) -> Result<(), String> {
        Ok(())
    }

    fn save_settings(&mut self, _settings: &Value) -> Result<(), String> {
        Ok(())
    }

    fn save_library(&mut self, _library: &SongLibrary) -> Result<(), String> {
        Ok(())
    }

    fn session_exists(&self, session_id: &str) -> Result<bool, String> {
        Ok(self
            .sessions
            .iter()
            .any(|record| record.session_id == session_id))
    }

    fn session_records(&self) -> Result<Vec<StoredSession>, String> {
        Ok(self
            .sessions
            .iter()
            .map(|record| StoredSession {
                session_id: record.session_id.clone(),
                created_at: record.created_at,
                started_at: None,
                ended_at: None,
                status: record.status.clone(),
                archived_at: record.archived_at,
                restored_from: None,
                events: record.events.clone(),
            })
            .collect())
    }

    fn delete_session_record(&mut self, session_id: &str) -> Result<bool, String> {
        if session_id == self.current {
            return Err("不能删除当前正在使用的场次".to_string());
        }
        let before = self.sessions.len();
        self.sessions
            .retain(|record| record.session_id != session_id);
        Ok(self.sessions.len() != before)
    }
}

async fn fetch_json(
    router: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(request(
            method,
            uri,
            body.map(|value| value.to_string()).unwrap_or_default(),
        ))
        .await
        .unwrap();
    response_json(response).await
}

async fn post_action(
    router: &axum::Router,
    command: Value,
    idempotency_header: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/action")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(key) = idempotency_header {
        builder = builder.header("Idempotency-Key", key);
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(command.to_string())).unwrap())
        .await
        .unwrap();
    response_json(response).await
}

#[tokio::test]
async fn idempotency_keys_dedupe_http_actions_and_keep_legacy_calls() {
    let app = test_app(json!({}));

    let (status, first) = post_action(
        &app.router,
        json!({"name":"addSong","args":{"value":"晴天"},"idempotencyKey":"enqueue-1"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["ok"], true);
    assert_eq!(first["events"].as_array().unwrap().len(), 1);
    assert_eq!(first["events"][0]["type"], "queue_add");
    let first_seq = first["events"][0]["seq"].as_i64().unwrap();

    let (status, duplicate) = post_action(
        &app.router,
        json!({"name":"addSong","args":{"value":"晴天"},"idempotencyKey":"enqueue-1"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(duplicate, first);
    assert_eq!(duplicate["events"][0]["seq"], first_seq);

    let (status, state) = fetch_json(&app.router, Method::GET, "/state", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["state"]["queue"].as_array().unwrap().len(), 1);
    assert_eq!(state["state"]["N"], 1);
    assert_eq!(state["state"]["status"], "idle");
    assert_eq!(state["playback"]["confirmed"], false);

    let (status, conflict) = post_action(
        &app.router,
        json!({"name":"addSong","args":{"value":"稻香"},"idempotencyKey":"enqueue-1"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"], "idempotency-conflict");

    let (status, started) =
        post_action(&app.router, json!({"name":"F1","args":{}}), Some("start-1")).await;
    assert_eq!(status, StatusCode::OK);
    let start_events = started["events"].as_array().unwrap();
    assert_eq!(start_events.len(), 2);
    assert_eq!(start_events[0]["type"], "session_start");
    assert_eq!(start_events[1]["type"], "song_start");
    let events_after_start = start_events[1]["seq"].as_i64().unwrap();

    let (status, duplicate_start) =
        post_action(&app.router, json!({"name":"F1","args":{}}), Some("start-1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(duplicate_start, started);

    let (_, state) = fetch_json(&app.router, Method::GET, "/state", None).await;
    assert_eq!(state["state"]["status"], "singing");
    assert_eq!(state["playback"]["confirmed"], true);
    assert_eq!(state["playback"]["state"], "singing");
    assert_eq!(state["state"]["lastSeq"], events_after_start);

    let (status, added_again) = post_action(
        &app.router,
        json!({"name":"addSong","args":{"value":"第二首"}}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(added_again["events"][0]["type"], "queue_add");

    let (status, finished) = post_action(
        &app.router,
        json!({"name":"F1","args":{}}),
        Some("finish-1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(finished["events"][0]["type"], "song_finish");
    let seq_after_finish = finished["events"][0]["seq"].as_i64().unwrap();

    let (status, duplicate_finish) = post_action(
        &app.router,
        json!({"name":"F1","args":{}}),
        Some("finish-1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(duplicate_finish, finished);

    let (_, state) = fetch_json(&app.router, Method::GET, "/state", None).await;
    assert_eq!(state["state"]["status"], "idle");
    assert_eq!(state["state"]["lastSeq"], seq_after_finish);
    assert_eq!(state["state"]["queue"].as_array().unwrap().len(), 1);
    assert_eq!(state["state"]["current"]["title"], "第二首");

    let (status, legacy_one) = post_action(
        &app.router,
        json!({"name":"addSong","args":{"value":"第三首"}}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, legacy_two) = post_action(
        &app.router,
        json!({"name":"addSong","args":{"value":"第三首"}}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(
        legacy_one["events"][0]["seq"],
        legacy_two["events"][0]["seq"]
    );

    let (_, state) = fetch_json(&app.router, Method::GET, "/state", None).await;
    assert_eq!(state["state"]["queue"].as_array().unwrap().len(), 3);

    let long_key = "k".repeat(129);
    let (status, invalid) = post_action(
        &app.router,
        json!({"name":"addSong","args":{"value":"第四首"}}),
        Some(&long_key),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid["error"], "invalid-idempotency-key");

    let options = Request::builder()
        .method(Method::OPTIONS)
        .uri("/action")
        .body(Body::empty())
        .unwrap();
    let response = app.router.clone().oneshot(options).await.unwrap();
    assert!(response.headers()["access-control-allow-headers"]
        .to_str()
        .unwrap()
        .contains("idempotency-key"));
}

#[tokio::test]
async fn session_management_endpoints_support_list_new_export_restore_delete() {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut runtime = CoreRuntime::fresh(json!({}), SongLibrary::default(), 1_000);
    let initial_session = runtime.session_id().to_string();
    runtime.set_persistence(Box::new(MemoryPersistence::new(
        &initial_session,
        runtime.events(),
    )));
    let router = build_router(ServerContext::new(
        Arc::new(Mutex::new(runtime)),
        assets,
        data.path().to_path_buf(),
    ));

    for action in [
        json!({"name":"addSong","args":{"value":"晴天"}}),
        json!({"name":"F1","args":{}}),
        json!({"name":"F1","args":{}}),
    ] {
        let (status, body) = fetch_json(&router, Method::POST, "/action", Some(action)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let (status, list) = fetch_json(&router, Method::GET, "/sessions", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["count"], 1);
    assert_eq!(list["sessions"][0]["sessionId"], initial_session);
    assert_eq!(list["sessions"][0]["current"], true);

    let (status, created) = fetch_json(&router, Method::POST, "/sessions/new", None).await;
    assert_eq!(status, StatusCode::OK);
    let new_session = created["sessionId"].as_str().unwrap().to_string();
    assert_ne!(new_session, initial_session);

    let (_, list) = fetch_json(&router, Method::GET, "/sessions", None).await;
    assert_eq!(list["count"], 2);
    let old = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["sessionId"] == initial_session)
        .unwrap();
    assert_eq!(old["canRestore"], true);
    assert_eq!(old["canDelete"], true);
    assert_eq!(old["summary"]["sung"], 1);

    let (status, export) = fetch_json(
        &router,
        Method::GET,
        &format!("/sessions/{initial_session}/export"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(export["version"], 1);
    assert_eq!(export["session"]["sessionId"], initial_session);
    assert!(export["events"].as_array().unwrap().len() >= 4);
    assert!(export["recap"].as_str().unwrap().contains("晴天"));

    let (status, denied) = fetch_json(
        &router,
        Method::POST,
        &format!("/sessions/{new_session}/delete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(denied["error"].as_str().unwrap().contains("当前"));

    let (status, restored) = fetch_json(
        &router,
        Method::POST,
        &format!("/sessions/{initial_session}/restore"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let restored_session = restored["sessionId"].as_str().unwrap().to_string();
    assert_ne!(restored_session, new_session);

    let (_, list) = fetch_json(&router, Method::GET, "/sessions", None).await;
    assert_eq!(list["count"], 3);
    assert_eq!(list["sessions"][0]["sessionId"], restored_session);
    assert_eq!(list["sessions"][0]["restoredFrom"], initial_session);

    let (_, stats) = fetch_json(&router, Method::GET, "/statistics", None).await;
    assert_eq!(stats["totalSung"], 1);

    let (status, deleted) = fetch_json(
        &router,
        Method::POST,
        &format!("/sessions/{new_session}/delete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["deleted"], new_session);
    let (_, list) = fetch_json(&router, Method::GET, "/sessions", None).await;
    assert_eq!(list["count"], 2);

    let (status, _) = fetch_json(&router, Method::POST, "/sessions/missing/restore", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

struct FailingHistory;

impl RuntimePersistence for FailingHistory {
    fn append_events(&mut self, _session_id: &str, _events: &[StoredEvent]) -> Result<(), String> {
        Ok(())
    }

    fn replace_session(
        &mut self,
        _session_id: &str,
        _events: &[StoredEvent],
    ) -> Result<(), String> {
        Ok(())
    }

    fn set_last(&mut self, _last: Option<&LastSession>) -> Result<(), String> {
        Ok(())
    }

    fn dismiss_last(&mut self, _session_id: &str) -> Result<(), String> {
        Ok(())
    }

    fn save_settings(&mut self, _settings: &Value) -> Result<(), String> {
        Ok(())
    }

    fn save_library(&mut self, _library: &SongLibrary) -> Result<(), String> {
        Ok(())
    }

    fn history_sessions(&self) -> Result<Vec<SessionSlice>, String> {
        Err("history unavailable".to_string())
    }
}

#[tokio::test]
async fn statistics_endpoint_returns_internal_json_on_history_error() {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut runtime = CoreRuntime::fresh(json!({}), SongLibrary::default(), 1_000);
    runtime.set_persistence(Box::new(FailingHistory));
    let context = ServerContext::new(
        Arc::new(Mutex::new(runtime)),
        assets,
        data.path().to_path_buf(),
    );
    let router = build_router(context);
    let response = router
        .oneshot(request(Method::GET, "/statistics", Body::empty()))
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/json; charset=utf-8"
    );
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["error"], "internal");
    assert_eq!(body["message"], "history unavailable");
}
