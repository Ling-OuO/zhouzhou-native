use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Mutex;
use tower::ServiceExt;
use zhouzhou_application::{CoreRuntime, LastSession, RuntimePersistence};
use zhouzhou_domain::{Song, SongLibrary, StoredEvent};
use zhouzhou_lyrics_provider::{
    DurationResolution, LyricLine, LyricWord, LyricsDocument, LyricsLookup, LyricsProvider,
    LyricsStatus, ProviderAttempt, SongMetadata, SongQuery,
};
use zhouzhou_overlay_server::{build_router, ServerContext};

struct TestApp {
    router: axum::Router,
    provider: Arc<MockLyricsProvider>,
    runtime: Arc<Mutex<CoreRuntime>>,
    _data: TempDir,
}

#[derive(Default)]
struct MockLyricsProvider {
    queries: Mutex<Vec<SongQuery>>,
    gate: std::sync::Mutex<Option<Arc<LookupGate>>>,
}

struct LookupGate {
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl LookupGate {
    fn new() -> Self {
        Self {
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        }
    }
}

#[async_trait]
impl LyricsProvider for MockLyricsProvider {
    async fn lookup(&self, query: &SongQuery) -> LyricsLookup {
        self.queries.lock().await.push(query.clone());
        let gate = self
            .gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        if let Some(gate) = gate {
            gate.entered.notify_one();
            gate.release.notified().await;
        }
        LyricsLookup {
            query: query.clone(),
            metadata: Some(SongMetadata {
                provider: "netease".to_string(),
                track_id: "186016".to_string(),
                title: "晴天".to_string(),
                artists: vec!["周杰伦".to_string()],
                album: Some("叶惠美".to_string()),
                duration_ms: Some(269_000),
            }),
            duration: DurationResolution::known(269_000, "netease"),
            lyrics: Some(LyricsDocument {
                provider: "amll-ttml-db".to_string(),
                source_url: "mock://ttml".to_string(),
                track_id: "186016".to_string(),
                format: "ttml".to_string(),
                word_synced: true,
                lines: vec![
                    LyricLine {
                        start_ms: 29_231,
                        end_ms: 32_723,
                        text: "故事".to_string(),
                        translation: Some("The story".to_string()),
                        roman: None,
                        words: vec![
                            LyricWord {
                                text: "故".to_string(),
                                start_ms: 29_231,
                                end_ms: 29_692,
                            },
                            LyricWord {
                                text: "事".to_string(),
                                start_ms: 29_692,
                                end_ms: 30_057,
                            },
                        ],
                        agent: None,
                    },
                    LyricLine {
                        start_ms: 32_723,
                        end_ms: 36_238,
                        text: "从出生那年就飘着".to_string(),
                        translation: None,
                        roman: None,
                        words: Vec::new(),
                        agent: None,
                    },
                ],
                metadata: Default::default(),
            }),
            lyrics_status: LyricsStatus::Found,
            attempts: vec![ProviderAttempt {
                stage: "lyrics".to_string(),
                provider: "mock".to_string(),
                status: "ok".to_string(),
                detail: None,
                elapsed_ms: 0,
            }],
            cached: false,
            generated_at: 1_000,
        }
    }
}

fn test_app() -> TestApp {
    let library = SongLibrary {
        songs: vec![Song {
            id: "s1".to_string(),
            title: "晴天".to_string(),
            tags: Vec::new(),
            extra: json!({"artist": "周杰伦"}).as_object().unwrap().clone(),
        }],
        extra: Default::default(),
    };
    test_app_with_library(library)
}

fn test_app_with_library(library: SongLibrary) -> TestApp {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let runtime = Arc::new(Mutex::new(CoreRuntime::fresh(json!({}), library, 1_000)));
    let provider = Arc::new(MockLyricsProvider::default());
    let context = ServerContext::new(Arc::clone(&runtime), assets, data.path().to_path_buf())
        .with_lyrics_provider(provider.clone());
    TestApp {
        router: build_router(context),
        provider,
        runtime,
        _data: data,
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

async fn response_text(response: axum::response::Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn get_json(app: &TestApp, uri: &str) -> (StatusCode, Value) {
    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, uri, Body::empty()))
        .await
        .unwrap();
    response_json(response).await
}

async fn post_json(app: &TestApp, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .router
        .clone()
        .oneshot(request(Method::POST, uri, body.to_string()))
        .await
        .unwrap();
    response_json(response).await
}

async fn post_with_header(
    app: &TestApp,
    uri: &str,
    body: impl Into<Body>,
    key: &str,
) -> (StatusCode, Value) {
    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", key)
                .body(body.into())
                .unwrap(),
        )
        .await
        .unwrap();
    response_json(response).await
}

async fn add_song(app: &TestApp, title: &str) -> (StatusCode, Value) {
    post_json(
        app,
        "/action",
        json!({"name": "addSong", "args": {"value": title}}),
    )
    .await
}

async fn current_snapshot(app: &TestApp) -> (String, u64, u64) {
    let (status, view) = get_json(app, "/state").await;
    assert_eq!(status, StatusCode::OK);
    let item_id = view["state"]["current"]["itemId"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let revision = view["revision"].as_u64().unwrap();
    let library_revision = view["libraryRevision"].as_u64().unwrap();
    (item_id, revision, library_revision)
}

fn two_song_library() -> SongLibrary {
    SongLibrary {
        songs: vec![
            Song {
                id: "s1".to_string(),
                title: "晴天".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "周杰伦"}).as_object().unwrap().clone(),
            },
            Song {
                id: "s2".to_string(),
                title: "七里香".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "周杰伦"}).as_object().unwrap().clone(),
            },
        ],
        extra: Default::default(),
    }
}

struct FailingLibraryPersistence {
    fail: Arc<AtomicBool>,
}

impl RuntimePersistence for FailingLibraryPersistence {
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
        if self.fail.load(Ordering::SeqCst) {
            Err("disk full".to_string())
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn lyrics_current_get_is_pure_and_post_resolves_metadata() {
    let app = test_app();
    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/action",
            json!({"name": "addSong", "args": {"value": "晴天"}}).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/state", Body::empty()))
        .await
        .unwrap();
    let (_, state) = response_json(response).await;
    assert_eq!(state["state"]["status"], "idle");
    assert_eq!(state["state"]["current"]["title"], "晴天");
    let expected_binding = if state["state"]["current"]["songId"] == json!("s1") {
        "song_id"
    } else {
        "title_artist"
    };

    let (revision_before, library_revision_before, mut receiver) = {
        let runtime = app.runtime.lock().await;
        (
            runtime.revision(),
            runtime.library_revision(),
            runtime.subscribe(),
        )
    };

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["metadataSaved"], false);
    assert_eq!(body["binding"]["status"], expected_binding);
    assert_eq!(body["binding"]["songId"], "s1");
    assert_eq!(body["lookup"]["duration"]["durationMs"], 269_000);
    assert_eq!(body["lookup"]["duration"]["source"], "netease");
    assert_eq!(body["lookup"]["lyrics"]["provider"], "amll-ttml-db");
    assert_eq!(body["lookup"]["lyrics"]["wordSynced"], true);
    assert_eq!(body["lookup"]["lyrics"]["lines"][0]["text"], "故事");
    assert_eq!(
        body["lookup"]["lyrics"]["lines"][0]["translation"],
        "The story"
    );
    {
        let runtime = app.runtime.lock().await;
        assert_eq!(runtime.revision(), revision_before);
        assert_eq!(runtime.library_revision(), library_revision_before);
    }
    assert!(
        receiver.try_recv().is_err(),
        "GET /lyrics/current must not push SSE updates"
    );

    let queries = app.provider.queries.lock().await.clone();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0].title, "晴天");
    assert_eq!(queries[0].artist.as_deref(), Some("周杰伦"));
    assert_eq!(queries[0].duration_ms, None);

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/library", Body::empty()))
        .await
        .unwrap();
    let (_, library) = response_json(response).await;
    assert!(library["songs"][0].get("durationMs").is_none());
    assert!(library["songs"][0].get("durationSec").is_none());
    assert!(library["songs"][0].get("durationSource").is_none());
    assert!(library["songs"][0].get("ncmId").is_none());

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/lyrics/current/resolve",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["metadataSaved"], true);
    assert_eq!(body["binding"]["status"], expected_binding);
    assert_eq!(body["lookup"]["duration"]["durationMs"], 269_000);
    {
        let runtime = app.runtime.lock().await;
        assert!(runtime.revision() > revision_before);
        assert!(runtime.library_revision() > library_revision_before);
    }
    assert!(
        receiver.try_recv().is_ok(),
        "explicit POST resolve should emit a state update"
    );

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/library", Body::empty()))
        .await
        .unwrap();
    let (_, library) = response_json(response).await;
    assert_eq!(library["songs"][0]["durationMs"], 269_000);
    assert_eq!(library["songs"][0]["durationSec"], 269);
    assert_eq!(library["songs"][0]["durationSource"], "netease");
    assert_eq!(library["songs"][0]["artist"], "周杰伦");
    assert_eq!(library["songs"][0]["ncmId"], "186016");

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let queries = app.provider.queries.lock().await.clone();
    assert_eq!(queries.len(), 3);
    assert_eq!(queries[1].duration_ms, None);
    assert_eq!(queries[2].duration_ms, Some(269_000));
    assert_eq!(queries[2].duration_source.as_deref(), Some("netease"));

    let revision_after_resolve = app.runtime.lock().await.revision();
    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["metadataSaved"], false);
    assert_eq!(app.runtime.lock().await.revision(), revision_after_resolve);
    assert!(receiver.try_recv().is_err());
}

#[tokio::test]
async fn ambiguous_same_title_refuses_binding_lookup_and_writeback() {
    let app = test_app_with_library(SongLibrary {
        songs: vec![
            Song {
                id: "s1".to_string(),
                title: "晴天".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "周杰伦"}).as_object().unwrap().clone(),
            },
            Song {
                id: "s2".to_string(),
                title: "晴天".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "RyaVocal"}).as_object().unwrap().clone(),
            },
        ],
        extra: Default::default(),
    });
    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/action",
            json!({"name": "addSong", "args": {"value": "晴天"}}).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (revision_before, library_revision_before) = {
        let runtime = app.runtime.lock().await;
        (runtime.revision(), runtime.library_revision())
    };

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["metadataSaved"], false);
    assert_eq!(body["binding"]["status"], "ambiguous");
    assert_eq!(body["binding"]["songId"], Value::Null);
    assert_eq!(body["lookup"]["lyricsStatus"], "not_found");
    assert!(app.provider.queries.lock().await.is_empty());

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/lyrics/current/resolve",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["metadataSaved"], false);
    assert_eq!(body["metadataWarning"], "ambiguous-song-binding");
    assert!(app.provider.queries.lock().await.is_empty());
    {
        let runtime = app.runtime.lock().await;
        assert_eq!(runtime.revision(), revision_before);
        assert_eq!(runtime.library_revision(), library_revision_before);
        assert!(runtime
            .library()
            .songs
            .iter()
            .all(|song| song.duration_ms().is_none()));
    }
}

#[tokio::test]
async fn stable_song_id_binds_exact_song_and_only_resolves_that_song() {
    let library = SongLibrary {
        songs: vec![
            Song {
                id: "s1".to_string(),
                title: "晴天".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "周杰伦"}).as_object().unwrap().clone(),
            },
            Song {
                id: "s2".to_string(),
                title: "晴天".to_string(),
                tags: Vec::new(),
                extra: Default::default(),
            },
        ],
        extra: Default::default(),
    };
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut runtime = CoreRuntime::fresh(json!({}), library.clone(), 1_000);
    runtime.replace_loaded_state(
        json!({}),
        json!({}),
        library,
        vec![
            StoredEvent {
                seq: 1,
                t: 1_000,
                kind: "queue_add".to_string(),
                p: json!({"kind": "song", "value": "晴天"}),
            },
            StoredEvent {
                seq: 2,
                t: 2_000,
                kind: "blindbox_draw".to_string(),
                p: json!({"songId": "s2", "title": "晴天"}),
            },
        ],
        "session-1".to_string(),
        None,
    );
    let runtime = Arc::new(Mutex::new(runtime));
    let provider = Arc::new(MockLyricsProvider::default());
    let context = ServerContext::new(Arc::clone(&runtime), assets, data.path().to_path_buf())
        .with_lyrics_provider(provider.clone());
    let app = TestApp {
        router: build_router(context),
        provider,
        runtime,
        _data: data,
    };

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/state", Body::empty()))
        .await
        .unwrap();
    let (_, state) = response_json(response).await;
    assert_eq!(state["state"]["current"]["songId"], "s2");

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["metadataSaved"], false);
    assert_eq!(body["binding"]["status"], "song_id");
    assert_eq!(body["binding"]["songId"], "s2");
    let queries = app.provider.queries.lock().await.clone();
    assert_eq!(queries.len(), 1);
    assert_eq!(
        queries[0].artist, None,
        "stable songId must not borrow the first same-title song's credit artist"
    );
    assert_eq!(queries[0].duration_ms, None);

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/lyrics/current/resolve",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["metadataSaved"], true);
    let runtime = app.runtime.lock().await;
    let first = runtime
        .library()
        .songs
        .iter()
        .find(|song| song.id == "s1")
        .unwrap();
    let second = runtime
        .library()
        .songs
        .iter()
        .find(|song| song.id == "s2")
        .unwrap();
    assert!(first.duration_ms().is_none());
    assert_eq!(second.duration_ms(), Some(269_000));
    assert_eq!(second.ncm_id(), Some("186016"));
    assert_eq!(second.extra["artist"], json!("周杰伦"));
}

#[tokio::test]
async fn lyrics_lookup_and_new_overlay_routes_preserve_legacy_overlay() {
    let app = test_app();
    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics?title=%E6%99%B4%E5%A4%A9&artist=%E5%91%A8%E6%9D%B0%E4%BC%A6",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["lookup"]["lyricsStatus"], "found");

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["ok"], false);

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics-overlay", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.headers()[header::LOCATION],
        "/lyrics-overlay/index.html"
    );

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics-overlay/index.html",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, html) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("舟粥电台"));
    assert!(html.contains("lyrics.js"));

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics-overlay/lyrics.js",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, js) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(js.contains("/lyrics/current"));
    assert!(js.contains("时长未知"));

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/overlay", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(response.headers()[header::LOCATION], "/overlay/index.html");
    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/overlay/index.html", Body::empty()))
        .await
        .unwrap();
    let (status, old_html) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(old_html.contains("walkman-svg"));
}

#[tokio::test]
async fn lyrics_overlay_presets_config_and_assets_contract() {
    let app = test_app();
    let presets = ["amll_like", "clean_transparent", "ktv_glow", "soft_neon"];

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/config", Body::empty()))
        .await
        .unwrap();
    let (status, config) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(config["defaultPreset"], "amll_like");
    let configured = config["presets"].as_array().unwrap();
    let ids: Vec<&str> = configured
        .iter()
        .map(|preset| preset["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, presets);
    for preset in configured {
        let id = preset["id"].as_str().unwrap();
        assert!(preset["label"]
            .as_str()
            .is_some_and(|value| !value.is_empty()));
        assert!(preset["description"]
            .as_str()
            .is_some_and(|value| !value.is_empty()));
        let variables = preset["variables"].as_object().unwrap();
        for key in [
            "--ly-font-size",
            "--ly-align",
            "--ly-active-scale",
            "--ly-accent",
            "--ly-accent-2",
            "--ly-glow-color",
            "--ly-stroke-width",
            "--ly-panel-bg",
            "--ly-card-bg",
            "--ly-fade-top",
            "--ly-fade-bottom",
            "--ly-safe-x",
            "--ly-progress-color",
            "--ly-focus-ratio",
            "--ly-ktv-base",
            "--ly-ktv-fill",
        ] {
            assert!(
                variables
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty()),
                "preset {id} is missing variable {key}"
            );
        }
    }

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics-overlay/presets.json",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, static_config) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(static_config["defaultPreset"], "amll_like");
    assert_eq!(static_config["presets"].as_array().unwrap().len(), 4);

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics-overlay/lyrics.css",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, css) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    for id in presets {
        assert!(
            css.contains(&format!("body[data-preset=\"{id}\"]")),
            "css missing preset block {id}"
        );
    }
    assert!(css.contains("data-amll-role"));
    assert!(css.contains("calc(var(--ly-font-size) * var(--ly-line-scale, 1))"));
    assert!(css.contains("overflow-wrap: anywhere"));
    assert!(css.contains("white-space: pre-wrap"));
    assert!(css.contains("--ly-line-progress"));
    assert!(css.contains("--ly-word-progress"));
    assert!(css.contains("-webkit-text-stroke"));
    assert!(css.contains("@media (max-aspect-ratio: 1/1)"));
    assert!(css.contains("prefers-reduced-motion"));
    assert!(!css.contains("color-mix("));

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics-overlay/index.html",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, html) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("data-preset=\"amll_like\""));
    for role in [
        "now-playing",
        "cover",
        "song-title",
        "artist",
        "progress",
        "lyrics-panel",
        "lyrics-track",
        "empty-state",
    ] {
        assert!(
            html.contains(&format!("data-amll-role=\"{role}\"")),
            "html missing data-amll-role={role}"
        );
    }

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics-overlay/lyrics.js",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, js) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(js.contains("overlay-presets.js"));
    assert!(js.contains("/lyrics/config"));
    assert!(js.contains("dataset.amllRole"));
    assert!(js.contains("fitLines"));
    assert!(js.contains("lineProgress"));
    assert!(js.contains("planLyricsRetry("));
    assert!(js.contains("nextReconnectDelay("));
    assert!(js.contains("shouldRetryLyrics("));
    assert!(!js.contains("setTimeout(connect, 2000)"));
    assert!(js.contains("时长未知"));
    assert!(!js.contains("240000"));

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/lyrics-overlay/overlay-presets.js",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, module) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(module.contains("export function parseOverlayOptions"));
    assert!(module.contains("export function fitLineScale"));
    assert!(module.contains("export function derivePlayback"));
    assert!(module.contains("export function shouldRetryLyrics"));
    assert!(module.contains("export function nextRetryDelay"));
    assert!(module.contains("export function planLyricsRetry"));
    assert!(module.contains("export function nextReconnectDelay"));

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/overlay/index.html", Body::empty()))
        .await
        .unwrap();
    let (status, old_html) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(old_html.contains("walkman-svg"));
    assert!(!old_html.contains("lyrics-overlay"));
}

fn resolve_body(item_id: &str, revision: u64, key: &str) -> Value {
    json!({
        "itemId": item_id,
        "songId": "s1",
        "title": "晴天",
        "artist": "周杰伦",
        "expectedRevision": revision,
        "idempotencyKey": key,
    })
}

#[tokio::test]
async fn resolve_with_body_is_idempotent_and_writes_once() {
    let app = test_app();
    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    let (item_id, revision, library_revision) = current_snapshot(&app).await;
    assert!(!item_id.is_empty());

    let body = resolve_body(&item_id, revision, "resolve-s1-once");
    let (status, first) = post_json(&app, "/lyrics/current/resolve", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["ok"], true);
    assert_eq!(first["metadataSaved"], true);
    assert_eq!(first["idempotencyKey"], "resolve-s1-once");
    assert_eq!(first["binding"]["songId"], "s1");
    assert_eq!(first["revision"], json!(revision + 1));
    assert_eq!(first["libraryRevision"], json!(library_revision + 1));
    assert_eq!(app.provider.queries.lock().await.len(), 1);

    let (status, second) = post_json(&app, "/lyrics/current/resolve", body).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second, first);
    assert_eq!(
        app.provider.queries.lock().await.len(),
        1,
        "idempotent replay must not call the provider again"
    );
    let runtime = app.runtime.lock().await;
    assert_eq!(runtime.revision(), revision + 1);
    assert_eq!(runtime.library_revision(), library_revision + 1);
    assert_eq!(runtime.library().songs[0].duration_ms(), Some(269_000));
    assert_eq!(runtime.library().songs[0].ncm_id(), Some("186016"));
}

#[tokio::test]
async fn resolve_rejects_stale_revision_and_wrong_identity() {
    let app = test_app();
    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    let (item_id, revision, library_revision) = current_snapshot(&app).await;

    let stale_revision = resolve_body(&item_id, revision.saturating_sub(1), "k-stale-rev");
    let (status, body) = post_json(&app, "/lyrics/current/resolve", stale_revision).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "stale_revision");
    assert_eq!(body["revision"], json!(revision));
    assert_eq!(body["libraryRevision"], json!(library_revision));

    let wrong_item = json!({
        "itemId": "q_missing",
        "songId": "s1",
        "title": "晴天",
        "artist": "周杰伦",
        "expectedRevision": revision,
        "idempotencyKey": "k-wrong-item",
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", wrong_item).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");

    let wrong_song = json!({
        "itemId": item_id,
        "songId": "s-other",
        "title": "晴天",
        "artist": "周杰伦",
        "expectedRevision": revision,
        "idempotencyKey": "k-wrong-song",
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", wrong_song).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "song_binding_mismatch");

    let wrong_title = json!({
        "itemId": item_id,
        "songId": "s1",
        "title": "七里香",
        "artist": "周杰伦",
        "expectedRevision": revision,
        "idempotencyKey": "k-wrong-title",
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", wrong_title).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");

    let wrong_artist = json!({
        "itemId": item_id,
        "songId": "s1",
        "title": "晴天",
        "artist": "别的歌手",
        "expectedRevision": revision,
        "idempotencyKey": "k-wrong-artist",
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", wrong_artist).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");

    let runtime = app.runtime.lock().await;
    assert_eq!(runtime.revision(), revision);
    assert_eq!(runtime.library_revision(), library_revision);
    assert!(runtime
        .library()
        .songs
        .iter()
        .all(|song| song.duration_ms().is_none()));
    drop(runtime);
    assert!(app.provider.queries.lock().await.is_empty());
}

#[tokio::test]
async fn resolve_rechecks_current_item_after_provider_lookup() {
    let app = test_app_with_library(two_song_library());
    let gate = Arc::new(LookupGate::new());
    *app.provider.gate.lock().unwrap() = Some(gate.clone());

    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    assert_eq!(add_song(&app, "七里香").await.0, StatusCode::OK);
    let (item_id, revision, _) = current_snapshot(&app).await;
    let body = resolve_body(&item_id, revision, "k-switch-during-lookup");

    let router = app.router.clone();
    let request_body = body.to_string();
    let pending = tokio::spawn(async move {
        let response = router
            .oneshot(request(
                Method::POST,
                "/lyrics/current/resolve",
                request_body,
            ))
            .await
            .unwrap();
        response_json(response).await
    });

    gate.entered.notified().await;
    let (status, _) = post_json(
        &app,
        "/action",
        json!({"name": "removeItem", "args": {"itemId": item_id}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (next_item_id, revision_after_switch, _) = current_snapshot(&app).await;
    assert_ne!(next_item_id, item_id);
    gate.release.notify_one();

    let (status, body) = pending.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "stale_current");
    assert_eq!(body["revision"], json!(revision_after_switch));

    let runtime = app.runtime.lock().await;
    assert_eq!(runtime.revision(), revision_after_switch);
    assert!(runtime
        .library()
        .songs
        .iter()
        .all(|song| song.duration_ms().is_none()));
}

#[tokio::test]
async fn resolve_persistence_failure_rolls_back_library_and_revision() {
    let data = tempfile::tempdir().unwrap();
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let library = SongLibrary {
        songs: vec![Song {
            id: "s1".to_string(),
            title: "晴天".to_string(),
            tags: Vec::new(),
            extra: json!({"artist": "周杰伦"}).as_object().unwrap().clone(),
        }],
        extra: Default::default(),
    };
    let mut runtime = CoreRuntime::fresh(json!({}), library, 1_000);
    let fail = Arc::new(AtomicBool::new(true));
    runtime.set_persistence(Box::new(FailingLibraryPersistence { fail: fail.clone() }));
    let runtime = Arc::new(Mutex::new(runtime));
    let provider = Arc::new(MockLyricsProvider::default());
    let context = ServerContext::new(Arc::clone(&runtime), assets, data.path().to_path_buf())
        .with_lyrics_provider(provider.clone());
    let app = TestApp {
        router: build_router(context),
        provider,
        runtime,
        _data: data,
    };

    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    let (item_id, revision, library_revision) = current_snapshot(&app).await;
    let mut receiver = app.runtime.lock().await.subscribe();
    let body = resolve_body(&item_id, revision, "k-persist-fail");

    let (status, response) = post_json(&app, "/lyrics/current/resolve", body.clone()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{response}");
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"], "persistence_failed");
    assert_eq!(response["revision"], json!(revision));
    assert_eq!(response["libraryRevision"], json!(library_revision));
    {
        let runtime = app.runtime.lock().await;
        assert_eq!(runtime.revision(), revision);
        assert_eq!(runtime.library_revision(), library_revision);
        assert!(runtime
            .library()
            .songs
            .iter()
            .all(|song| song.duration_ms().is_none()));
    }
    assert!(
        receiver.try_recv().is_err(),
        "failed writeback must not emit an SSE state update"
    );

    fail.store(false, Ordering::SeqCst);
    let (status, response) = post_json(&app, "/lyrics/current/resolve", body).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["metadataSaved"], true);
    assert_eq!(response["revision"], json!(revision + 1));
    assert_eq!(response["libraryRevision"], json!(library_revision + 1));
    assert_eq!(app.provider.queries.lock().await.len(), 2);
    assert!(
        receiver.try_recv().is_ok(),
        "successful retry after a transient persistence failure should emit SSE"
    );
}

#[tokio::test]
async fn resolve_concurrent_same_key_writes_once() {
    let app = test_app();
    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    let (item_id, revision, library_revision) = current_snapshot(&app).await;
    let body = resolve_body(&item_id, revision, "k-concurrent").to_string();

    let mut tasks = Vec::new();
    for _ in 0..20 {
        let router = app.router.clone();
        let body = body.clone();
        tasks.push(tokio::spawn(async move {
            let response = router
                .oneshot(request(Method::POST, "/lyrics/current/resolve", body))
                .await
                .unwrap();
            response_json(response).await
        }));
    }
    let mut responses = Vec::new();
    for task in tasks {
        let (status, body) = task.await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        responses.push(body);
    }
    for body in &responses {
        assert_eq!(body, &responses[0]);
    }
    assert_eq!(responses[0]["metadataSaved"], true);
    assert_eq!(
        app.provider.queries.lock().await.len(),
        1,
        "concurrent identical idempotency keys must execute the provider once"
    );
    let runtime = app.runtime.lock().await;
    assert_eq!(runtime.revision(), revision + 1);
    assert_eq!(runtime.library_revision(), library_revision + 1);
}

#[tokio::test]
async fn resolve_legacy_empty_body_is_marked_deprecated() {
    let app = test_app();
    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/lyrics/current/resolve",
            Body::empty(),
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["deprecated"], true);
    assert_eq!(body["warning"], "legacy-resolve-body-deprecated");
    assert_eq!(body["metadataSaved"], true);
    assert!(body.get("idempotencyKey").is_none());
    assert_eq!(body["revision"], json!(body["revision"].as_u64().unwrap()));
}

#[tokio::test]
async fn resolve_validates_key_and_rejects_conflicting_replays() {
    let app = test_app();
    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    let (item_id, revision, _) = current_snapshot(&app).await;

    let missing_key = json!({
        "itemId": item_id,
        "songId": "s1",
        "title": "晴天",
        "artist": "周杰伦",
        "expectedRevision": revision,
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", missing_key).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "idempotency-key-required");

    let invalid_key = json!({
        "itemId": item_id,
        "expectedRevision": revision,
        "idempotencyKey": "k".repeat(200),
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", invalid_key).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "invalid-idempotency-key");

    let response = app
        .router
        .clone()
        .oneshot(request(
            Method::POST,
            "/lyrics/current/resolve",
            "{not-json",
        ))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "invalid_json");

    let mismatch = post_with_header(
        &app,
        "/lyrics/current/resolve",
        json!({
            "itemId": item_id,
            "expectedRevision": revision,
            "idempotencyKey": "k-body",
        })
        .to_string(),
        "k-header",
    )
    .await;
    assert_eq!(mismatch.0, StatusCode::BAD_REQUEST, "{}", mismatch.1);
    assert_eq!(mismatch.1["error"], "invalid-idempotency-key");

    let first = post_with_header(
        &app,
        "/lyrics/current/resolve",
        json!({
            "itemId": item_id,
            "songId": "s1",
            "title": "晴天",
            "artist": "周杰伦",
            "expectedRevision": revision,
        })
        .to_string(),
        "k-header",
    )
    .await;
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    assert_eq!(first.1["idempotencyKey"], "k-header");
    assert_eq!(first.1["metadataSaved"], true);

    let replay = post_with_header(
        &app,
        "/lyrics/current/resolve",
        json!({
            "itemId": item_id,
            "songId": "s1",
            "title": "晴天",
            "artist": "周杰伦",
            "expectedRevision": revision,
        })
        .to_string(),
        "k-header",
    )
    .await;
    assert_eq!(replay.0, StatusCode::OK, "{}", replay.1);
    assert_eq!(replay.1, first.1);
    assert_eq!(app.provider.queries.lock().await.len(), 1);

    let conflict = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "itemId": item_id,
            "songId": "s1",
            "title": "晴天",
            "artist": "周杰伦",
            "expectedRevision": revision + 1,
            "idempotencyKey": "k-header",
        }),
    )
    .await;
    assert_eq!(conflict.0, StatusCode::CONFLICT, "{}", conflict.1);
    assert_eq!(conflict.1["error"], "idempotency_conflict");
}

#[tokio::test]
async fn resolve_without_current_song_returns_empty_lookup() {
    let app = test_app();
    let (_, revision, library_revision) = current_snapshot(&app).await;

    let stale_item = json!({
        "itemId": "q_1",
        "expectedRevision": revision,
        "idempotencyKey": "k-no-current-stale",
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", stale_item).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");

    let (status, body) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({"expectedRevision": revision, "idempotencyKey": "k-no-current"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["lookup"], Value::Null);
    assert_eq!(body["metadataSaved"], false);
    assert_eq!(body["revision"], json!(revision));
    assert_eq!(body["libraryRevision"], json!(library_revision));
    assert!(app.provider.queries.lock().await.is_empty());
}
