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
use futures_util::StreamExt;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Mutex;
use tower::ServiceExt;
use zhouzhou_application::{CoreRuntime, LastSession, RuntimePersistence, SystemRandom};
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
    mode: std::sync::Mutex<MockLyricsMode>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MockLyricsMode {
    #[default]
    Fixed,
    Echo,
    Status(LyricsStatus),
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
        let mode = *self
            .mode
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match mode {
            MockLyricsMode::Echo => return echo_lookup(query),
            MockLyricsMode::Status(status) => return status_lookup(query, status),
            MockLyricsMode::Fixed => {}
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

fn echo_lookup(query: &SongQuery) -> LyricsLookup {
    let artist = query
        .artist
        .clone()
        .unwrap_or_else(|| "未知歌手".to_string());
    LyricsLookup {
        query: query.clone(),
        metadata: Some(SongMetadata {
            provider: "netease".to_string(),
            track_id: format!("mock-{}", artist),
            title: query.title.clone(),
            artists: vec![artist],
            album: Some("虚构专辑".to_string()),
            duration_ms: Some(200_000),
        }),
        duration: DurationResolution::known(200_000, "netease"),
        lyrics: Some(LyricsDocument {
            provider: "amll-ttml-db".to_string(),
            source_url: "mock://echo".to_string(),
            track_id: format!("mock-{}", query.title),
            format: "ttml".to_string(),
            word_synced: true,
            lines: vec![
                LyricLine {
                    start_ms: 0,
                    end_ms: 4_000,
                    text: "虚构合成歌词第一行".to_string(),
                    translation: None,
                    roman: None,
                    words: Vec::new(),
                    agent: None,
                },
                LyricLine {
                    start_ms: 4_000,
                    end_ms: 8_000,
                    text: "虚构合成歌词第二行".to_string(),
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
            provider: "mock-echo".to_string(),
            status: "ok".to_string(),
            detail: Some(format!(
                "artist={}",
                query.artist.clone().unwrap_or_default()
            )),
            elapsed_ms: 0,
        }],
        cached: false,
        generated_at: 1_000,
    }
}

fn status_lookup(query: &SongQuery, status: LyricsStatus) -> LyricsLookup {
    LyricsLookup {
        query: query.clone(),
        metadata: None,
        duration: DurationResolution::unknown(),
        lyrics: None,
        lyrics_status: status,
        attempts: vec![ProviderAttempt {
            stage: "lyrics".to_string(),
            provider: "mock-status".to_string(),
            status: status.as_str().to_string(),
            detail: Some(format!("synthetic {}", status.as_str())),
            elapsed_ms: 0,
        }],
        cached: false,
        generated_at: 1_000,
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

fn app_with_data_and_runtime(
    data_path: &std::path::Path,
    runtime: CoreRuntime,
    mode: MockLyricsMode,
) -> TestApp {
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let runtime = Arc::new(Mutex::new(runtime));
    let provider = Arc::new(MockLyricsProvider::default());
    *provider.mode.lock().unwrap() = mode;
    let context = ServerContext::new(Arc::clone(&runtime), assets, data_path.to_path_buf())
        .with_lyrics_provider(provider.clone());
    TestApp {
        router: build_router(context),
        provider,
        runtime,
        _data: tempfile::tempdir().unwrap(),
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

async fn current_session(app: &TestApp) -> String {
    let (status, view) = get_json(app, "/state").await;
    assert_eq!(status, StatusCode::OK);
    view["sessionId"].as_str().unwrap_or("").to_string()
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

fn resolve_body(session_id: &str, item_id: &str, revision: u64, key: &str) -> Value {
    json!({
        "sessionId": session_id,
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
    let session_id = current_session(&app).await;
    let (item_id, revision, library_revision) = current_snapshot(&app).await;
    assert!(!item_id.is_empty());

    let body = resolve_body(&session_id, &item_id, revision, "resolve-s1-once");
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
    let session_id = current_session(&app).await;
    let (item_id, revision, library_revision) = current_snapshot(&app).await;

    let stale_revision = resolve_body(
        &session_id,
        &item_id,
        revision.saturating_sub(1),
        "k-stale-rev",
    );
    let (status, body) = post_json(&app, "/lyrics/current/resolve", stale_revision).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "stale_revision");
    assert_eq!(body["revision"], json!(revision));
    assert_eq!(body["libraryRevision"], json!(library_revision));

    let wrong_item = json!({
        "sessionId": session_id,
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
        "sessionId": session_id,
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
        "sessionId": session_id,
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
        "sessionId": session_id,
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

    let wrong_session = resolve_body("other-session", &item_id, revision, "k-wrong-session");
    let (status, body) = post_json(&app, "/lyrics/current/resolve", wrong_session).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");
}

#[tokio::test]
async fn resolve_rechecks_current_item_after_provider_lookup() {
    let app = test_app_with_library(two_song_library());
    let gate = Arc::new(LookupGate::new());
    *app.provider.gate.lock().unwrap() = Some(gate.clone());

    assert_eq!(add_song(&app, "晴天").await.0, StatusCode::OK);
    assert_eq!(add_song(&app, "七里香").await.0, StatusCode::OK);
    let session_id = current_session(&app).await;
    let (item_id, revision, _) = current_snapshot(&app).await;
    let body = resolve_body(&session_id, &item_id, revision, "k-switch-during-lookup");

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
    let session_id = current_session(&app).await;
    let (item_id, revision, library_revision) = current_snapshot(&app).await;
    let mut receiver = app.runtime.lock().await.subscribe();
    let body = resolve_body(&session_id, &item_id, revision, "k-persist-fail");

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
    let session_id = current_session(&app).await;
    let (item_id, revision, library_revision) = current_snapshot(&app).await;
    let body = resolve_body(&session_id, &item_id, revision, "k-concurrent").to_string();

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
    let session_id = current_session(&app).await;
    let (item_id, revision, _) = current_snapshot(&app).await;

    let missing_key = json!({
        "sessionId": session_id,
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
            "sessionId": session_id,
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
            "sessionId": session_id,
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
            "sessionId": session_id,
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
            "sessionId": session_id,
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
    let session_id = current_session(&app).await;
    let (_, revision, library_revision) = current_snapshot(&app).await;

    let stale_item = json!({
        "sessionId": session_id,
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
        json!({"sessionId": session_id, "expectedRevision": revision, "idempotencyKey": "k-no-current"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "item_id_required");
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
    assert_eq!(body["lookup"], Value::Null);
    assert_eq!(body["metadataSaved"], false);
    assert_eq!(body["revision"], json!(revision));
    assert_eq!(body["libraryRevision"], json!(library_revision));
    assert!(app.provider.queries.lock().await.is_empty());
}

#[tokio::test]
async fn lyrics_sources_and_previews_are_explicit_and_local() {
    let app = test_app();
    let (status, sources) = get_json(&app, "/lyrics/sources").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sources["ok"], true);
    assert_eq!(sources["loginSupported"], false);
    assert_eq!(sources["qrSupported"], false);
    assert!(sources["authNote"]
        .as_str()
        .unwrap()
        .contains("没有第三方账号登录"));
    let ids = sources["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|source| source["id"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["local-import", "amll-ttml-db", "netease-lrc"]);

    let (status, fixture) = get_json(&app, "/lyrics/preview?mode=fixture").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fixture["fixture"], true);
    assert_eq!(fixture["preview"], true);
    assert_eq!(fixture["previewMode"], "fixture");
    assert_eq!(fixture["source"]["kind"], "fixture");
    assert_eq!(fixture["lookup"]["lyrics"]["provider"], "test-fixture");
    assert_eq!(fixture["lookup"]["duration"]["durationMs"], 16_000);
    assert!(fixture["lookup"]["lyrics"]["lines"][0]["text"]
        .as_str()
        .unwrap()
        .starts_with("原创测试"));

    let (status, empty) = get_json(&app, "/lyrics/preview?mode=empty").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["fixture"], true);
    assert_eq!(empty["previewMode"], "empty");
    assert_eq!(empty["source"]["kind"], "empty");
    assert_eq!(empty["lookup"]["lyrics"], Value::Null);
    assert_eq!(empty["lookup"]["duration"]["durationMs"], Value::Null);
    assert_eq!(empty["lookup"]["duration"]["status"], "unknown");
    assert!(app.provider.queries.lock().await.is_empty());
}

#[tokio::test]
async fn lyrics_current_local_only_never_calls_provider_and_never_leaks_across_songs() {
    let app = test_app_with_library(two_song_library());
    add_song(&app, "晴天").await;
    let session_id = current_session(&app).await;
    let (first_item, _, _) = current_snapshot(&app).await;

    let (status, miss) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(status, StatusCode::OK, "{miss}");
    assert_eq!(miss["source"]["kind"], "local-miss");
    assert_eq!(miss["lookup"]["lyricsStatus"], "not_found");
    assert_eq!(miss["lookup"]["lyrics"], Value::Null);
    assert!(
        app.provider.queries.lock().await.is_empty(),
        "localOnly must never call the external provider"
    );

    let (status, receipt) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": first_item,
            "songId": "s1",
            "title": "晴天",
            "text": "[00:01.00]晴天专属原创歌词\n[00:05.00]第二行\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{receipt}");

    let (status, hit) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(status, StatusCode::OK, "{hit}");
    assert_eq!(hit["source"]["kind"], "local-import");
    assert_eq!(
        hit["lookup"]["lyrics"]["lines"][0]["text"],
        "晴天专属原创歌词"
    );
    assert!(app.provider.queries.lock().await.is_empty());

    add_song(&app, "七里香").await;
    let (status, body) = post_json(&app, "/action", json!({"name": "F1", "args": {}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = post_json(&app, "/action", json!({"name": "F1", "args": {}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (second_item, _, _) = current_snapshot(&app).await;
    assert_ne!(second_item, first_item);

    let (status, switched) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    assert_eq!(switched["song"]["itemId"], json!(second_item));
    assert_eq!(switched["source"]["kind"], "local-miss");
    assert_eq!(switched["lookup"]["lyricsStatus"], "not_found");
    assert_eq!(switched["lookup"]["lyrics"], Value::Null);
    assert!(
        app.provider.queries.lock().await.is_empty(),
        "localOnly lookup after switching songs must not call the provider"
    );

    let (status, full) = get_json(&app, "/lyrics/current").await;
    assert_eq!(status, StatusCode::OK, "{full}");
    assert_eq!(app.provider.queries.lock().await.len(), 1);
}

#[tokio::test]
async fn lyrics_import_binds_current_item_uses_local_source_and_preserves_unknown_duration() {
    let app = test_app();
    add_song(&app, "晴天").await;
    let session_id = current_session(&app).await;
    let (item_id, _, _) = current_snapshot(&app).await;
    let lrc = "[ti:原创虚构测试]\n[00:01.00]原创第一行\n[00:05.00]原创第二行\n";
    let (status, receipt) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "songId": "s1",
            "title": "晴天",
            "artist": "周杰伦",
            "text": lrc,
            "filename": "C:\\private\\fixture.lrc"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(receipt["imported"], true);
    assert_eq!(receipt["lineCount"], 2);
    assert_eq!(receipt["timed"], true);
    assert_eq!(receipt["filename"], "fixture.lrc");
    assert_eq!(receipt["source"]["kind"], "local-import");
    assert_eq!(receipt["duration"]["durationMs"], Value::Null);
    assert_eq!(receipt["duration"]["status"], "unknown");

    let (status, current) = get_json(&app, "/lyrics/current").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(current["source"]["kind"], "local-import");
    assert_eq!(current["lookup"]["lyrics"]["provider"], "local-import");
    assert_eq!(current["lookup"]["lyrics"]["format"], "lrc");
    assert_eq!(
        current["lookup"]["lyrics"]["lines"][0]["text"],
        "原创第一行"
    );
    assert_eq!(current["lookup"]["duration"]["durationMs"], Value::Null);
    assert_eq!(current["lookup"]["duration"]["status"], "unknown");
    assert_eq!(current["lookup"]["duration"]["fallback"], false);
    assert!(
        app.provider.queries.lock().await.is_empty(),
        "local import must take priority without calling the third-party provider"
    );

    let (status, receipt) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "text": "[ti:虚构]\n第一行纯文本\n第二行纯文本\n",
            "filename": "fixture.txt"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(receipt["timed"], false);
    let (_, current) = get_json(&app, "/lyrics/current").await;
    assert_eq!(current["lookup"]["lyrics"]["format"], "text");
    assert_eq!(
        current["lookup"]["lyrics"]["lines"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(current["lookup"]["lyrics"]["lines"][0]["startMs"], 0);
    assert_eq!(current["lookup"]["duration"]["durationMs"], Value::Null);
    assert!(app.provider.queries.lock().await.is_empty());
}

#[tokio::test]
async fn lyrics_import_rejects_wrong_identity_and_switching_song_never_leaks_old_lyrics() {
    let app = test_app_with_library(two_song_library());
    add_song(&app, "晴天").await;
    add_song(&app, "七里香").await;
    let session_id = current_session(&app).await;
    let (first_item, _, _) = current_snapshot(&app).await;

    let (status, body) = post_json(
        &app,
        "/lyrics/import",
        json!({"sessionId": session_id, "itemId": "other-item", "text": "不应导入"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");

    let (status, body) = post_json(
        &app,
        "/lyrics/import",
        json!({"sessionId": session_id, "itemId": first_item, "songId": "s2", "text": "不应导入"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "song_binding_mismatch");

    let (status, body) = post_json(
        &app,
        "/lyrics/import",
        json!({"sessionId": session_id, "text": "缺少 itemId"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "item_id_required");

    let (status, body) = post_json(
        &app,
        "/lyrics/import",
        json!({"itemId": first_item, "text": "缺少 sessionId"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "session_id_required");

    let (status, body) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": first_item,
            "songId": "s1",
            "title": "晴天",
            "artist": "周杰伦",
            "text": "[00:01.00]晴天专属原创歌词\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, current) = get_json(&app, "/lyrics/current").await;
    assert_eq!(current["source"]["kind"], "local-import");

    let start = post_json(&app, "/action", json!({"name": "F1", "args": {}})).await;
    assert_eq!(start.0, StatusCode::OK, "{}", start.1);
    let finish = post_json(&app, "/action", json!({"name": "F1", "args": {}})).await;
    assert_eq!(finish.0, StatusCode::OK, "{}", finish.1);
    let (_, state) = get_json(&app, "/state").await;
    assert_eq!(state["state"]["current"]["title"], "七里香");

    let (_, current) = get_json(&app, "/lyrics/current").await;
    assert_eq!(current["song"]["title"], "七里香");
    assert_eq!(
        current["song"]["itemId"],
        state["state"]["current"]["itemId"]
    );
    assert_ne!(current["source"]["kind"], "local-import");
    assert_ne!(
        current["lookup"]["lyrics"]["lines"][0]["text"],
        "晴天专属原创歌词"
    );
    assert_eq!(app.provider.queries.lock().await.len(), 1);

    let (status, body) = post_json(
        &app,
        "/lyrics/import",
        json!({"sessionId": session_id, "itemId": first_item, "text": "切换后不应写回旧曲目"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");
}

fn synthetic_same_title_library() -> SongLibrary {
    SongLibrary {
        songs: vec![
            Song {
                id: "s1".to_string(),
                title: "同名虚构曲".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "甲歌手"}).as_object().unwrap().clone(),
            },
            Song {
                id: "s2".to_string(),
                title: "同名虚构曲".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "乙歌手"}).as_object().unwrap().clone(),
            },
            Song {
                id: "s3".to_string(),
                title: "另一虚构曲".to_string(),
                tags: Vec::new(),
                extra: json!({"artist": "丙歌手"}).as_object().unwrap().clone(),
            },
        ],
        extra: Default::default(),
    }
}

fn synthetic_single_library() -> SongLibrary {
    SongLibrary {
        songs: vec![Song {
            id: "s1".to_string(),
            title: "状态虚构曲".to_string(),
            tags: Vec::new(),
            extra: json!({"artist": "状态歌手"}).as_object().unwrap().clone(),
        }],
        extra: Default::default(),
    }
}

#[tokio::test]
async fn candidate_selection_is_read_only_on_get_and_explicit_on_resolve() {
    let app = test_app_with_library(synthetic_same_title_library());
    *app.provider.mode.lock().unwrap() = MockLyricsMode::Echo;
    let (status, added) = add_song(&app, "同名虚构曲").await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let session_id = current_session(&app).await;
    let (item_id, revision, _) = current_snapshot(&app).await;

    let (status, ambiguous) = get_json(&app, "/lyrics/current").await;
    assert_eq!(status, StatusCode::OK, "{ambiguous}");
    assert_eq!(ambiguous["binding"]["status"], "ambiguous");
    assert_eq!(ambiguous["binding"]["songId"], Value::Null);
    assert_eq!(ambiguous["binding"]["rawSongId"], Value::Null);
    assert_eq!(
        ambiguous["binding"]["candidates"].as_array().unwrap().len(),
        2
    );
    assert_eq!(ambiguous["binding"]["candidates"][0]["songId"], "s1");
    assert_eq!(ambiguous["binding"]["candidates"][1]["artist"], "乙歌手");
    assert_eq!(ambiguous["source"]["kind"], "ambiguous");
    assert!(app.provider.queries.lock().await.is_empty());

    let (status, selected) = get_json(&app, "/lyrics/current?candidateSongId=s2").await;
    assert_eq!(status, StatusCode::OK, "{selected}");
    assert_eq!(selected["binding"]["status"], "selected_candidate");
    assert_eq!(selected["binding"]["songId"], "s2");
    assert_eq!(selected["song"]["songId"], "s2");
    assert_eq!(selected["song"]["rawSongId"], Value::Null);
    assert_eq!(selected["song"]["sessionId"], session_id);
    assert_eq!(selected["bindingSaved"], false);
    assert_eq!(selected["metadataSaved"], false);
    assert_eq!(selected["lookup"]["lyricsStatus"], "found");
    let queries = app.provider.queries.lock().await.clone();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0].artist.as_deref(), Some("乙歌手"));
    let (_, library) = get_json(&app, "/library").await;
    assert!(library["songs"][0].get("durationMs").is_none());
    assert!(library["songs"][1].get("durationMs").is_none());

    let (status, invalid) = get_json(&app, "/lyrics/current?candidateSongId=does-not-exist").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
    assert_eq!(invalid["error"], "candidate_not_found");

    let (status, missing_key) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({"sessionId": session_id, "candidateSongId": "s2", "itemId": item_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing_key}");
    assert_eq!(missing_key["error"], "idempotency-key-required");

    let (status, resolved) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "sessionId": session_id,
            "candidateSongId": "s2",
            "itemId": item_id,
            "title": "同名虚构曲",
            "songId": Value::Null,
            "expectedRevision": revision,
            "idempotencyKey": "candidate-s2"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["bindingSaved"], true);
    assert_eq!(resolved["metadataSaved"], true);
    assert_eq!(resolved["binding"]["songId"], "s2");
    assert_eq!(resolved["binding"]["rawSongId"], "s2");
    assert_eq!(resolved["binding"]["sessionId"], session_id);
    assert_eq!(resolved["song"]["rawSongId"], "s2");
    let (_, library) = get_json(&app, "/library").await;
    assert!(library["songs"][0].get("durationMs").is_none());
    assert_eq!(library["songs"][1]["durationMs"], 200_000);
    assert_eq!(library["songs"][1]["artist"], "乙歌手");

    let (_, state) = get_json(&app, "/state").await;
    assert_eq!(state["state"]["current"]["songId"], "s2");
    assert_eq!(state["state"]["queue"][0]["songId"], "s2");
    let (_, rebound) = get_json(&app, "/lyrics/current").await;
    assert_eq!(rebound["binding"]["status"], "song_id");
    assert_eq!(rebound["binding"]["songId"], "s2");
    assert_eq!(rebound["binding"]["rawSongId"], "s2");
    assert_eq!(rebound["song"]["songId"], "s2");
    assert!(rebound["binding"]
        .get("candidates")
        .is_none_or(|candidates| candidates.as_array().is_some_and(Vec::is_empty)));
    let queries_after_resolve = app.provider.queries.lock().await.len();

    let (status, replayed) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "sessionId": session_id,
            "candidateSongId": "s2",
            "itemId": item_id,
            "title": "同名虚构曲",
            "songId": Value::Null,
            "expectedRevision": revision,
            "idempotencyKey": "candidate-s2"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replayed}");
    assert_eq!(replayed, resolved);
    assert_eq!(
        app.provider.queries.lock().await.len(),
        queries_after_resolve,
        "idempotent candidate replay must not query provider again or write twice"
    );
    let (_, state_after_replay) = get_json(&app, "/state").await;
    assert_eq!(state_after_replay["revision"], state["revision"]);
}

#[tokio::test]
async fn candidate_binding_persists_across_restart_and_does_not_leak_to_another_item() {
    let data = tempfile::tempdir().unwrap();
    let library = synthetic_same_title_library();
    let runtime = CoreRuntime::fresh(json!({}), library.clone(), 1_800_000_000_000);
    let app = app_with_data_and_runtime(data.path(), runtime, MockLyricsMode::Echo);
    assert_eq!(add_song(&app, "同名虚构曲").await.0, StatusCode::OK);
    assert_eq!(add_song(&app, "同名虚构曲").await.0, StatusCode::OK);
    let session_id = current_session(&app).await;
    let (item_id, revision, _) = current_snapshot(&app).await;

    let (_, initial) = get_json(&app, "/state").await;
    assert_eq!(initial["state"]["queue"].as_array().unwrap().len(), 2);
    assert_eq!(initial["state"]["current"]["songId"], Value::Null);
    assert_eq!(initial["state"]["queue"][0]["songId"], Value::Null);
    assert_eq!(initial["state"]["queue"][1]["songId"], Value::Null);
    let (_, ambiguous) = get_json(&app, "/lyrics/current").await;
    assert_eq!(ambiguous["binding"]["status"], "ambiguous");
    assert_eq!(ambiguous["binding"]["songId"], Value::Null);
    assert_eq!(
        ambiguous["binding"]["candidates"].as_array().unwrap().len(),
        2
    );
    assert!(app.provider.queries.lock().await.is_empty());

    let (status, resolved) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "songId": Value::Null,
            "candidateSongId": "s2",
            "title": "同名虚构曲",
            "expectedRevision": revision,
            "idempotencyKey": "restart-bind-s2"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["bindingSaved"], true);
    assert_eq!(resolved["song"]["songId"], "s2");
    let (_, bound_state) = get_json(&app, "/state").await;
    assert_eq!(bound_state["state"]["queue"][0]["itemId"], item_id);
    assert_eq!(bound_state["state"]["queue"][0]["songId"], "s2");
    assert_eq!(bound_state["state"]["queue"][1]["songId"], Value::Null);
    assert_eq!(bound_state["state"]["current"]["songId"], "s2");

    let (events, library_after, session_after) = {
        let runtime = app.runtime.lock().await;
        (
            runtime.events().to_vec(),
            runtime.library().clone(),
            runtime.session_id().to_string(),
        )
    };
    drop(app);
    let restarted = CoreRuntime::from_parts(
        json!({}),
        json!({}),
        library_after,
        events,
        session_after,
        None,
        Box::new(SystemRandom),
        None,
    );
    let app = app_with_data_and_runtime(data.path(), restarted, MockLyricsMode::Echo);
    let (_, reloaded) = get_json(&app, "/state").await;
    assert_eq!(reloaded["sessionId"], session_id);
    assert_eq!(reloaded["state"]["queue"].as_array().unwrap().len(), 2);
    assert_eq!(reloaded["state"]["queue"][0]["songId"], "s2");
    assert_eq!(reloaded["state"]["queue"][1]["songId"], Value::Null);
    let (_, rebound) = get_json(&app, "/lyrics/current").await;
    assert_eq!(rebound["binding"]["status"], "song_id");
    assert_eq!(rebound["binding"]["songId"], "s2");
    assert_eq!(rebound["binding"]["rawSongId"], "s2");
    assert_eq!(rebound["song"]["songId"], "s2");
    assert_eq!(rebound["song"]["artist"], "乙歌手");

    // Advance to the second same-title queue item. It must still be ambiguous,
    // not inherit the first item's explicit binding.
    assert_eq!(
        post_json(&app, "/action", json!({"name": "F1", "args": {}}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        post_json(&app, "/action", json!({"name": "F1", "args": {}}))
            .await
            .0,
        StatusCode::OK
    );
    let (_, state) = get_json(&app, "/state").await;
    let second_item = state["state"]["current"]["itemId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(second_item, item_id);
    assert_eq!(state["state"]["current"]["songId"], Value::Null);
    let (_, second_ambiguous) = get_json(&app, "/lyrics/current").await;
    assert_eq!(second_ambiguous["binding"]["status"], "ambiguous");
    assert_eq!(second_ambiguous["binding"]["songId"], Value::Null);
    assert_eq!(second_ambiguous["song"]["itemId"], second_item);

    let revision = state["revision"].as_u64().unwrap();
    let (status, second_resolved) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "sessionId": session_id,
            "itemId": second_item,
            "songId": Value::Null,
            "candidateSongId": "s1",
            "title": "同名虚构曲",
            "expectedRevision": revision,
            "idempotencyKey": "restart-bind-s1"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second_resolved}");
    assert_eq!(second_resolved["bindingSaved"], true);
    assert_eq!(second_resolved["song"]["songId"], "s1");
    let (_, state) = get_json(&app, "/state").await;
    assert_eq!(state["state"]["current"]["songId"], "s1");
    assert_eq!(state["state"]["sung"][0]["itemId"], item_id);
    assert_eq!(state["state"]["queue"][0]["songId"], "s1");
}

#[tokio::test]
async fn explicit_candidate_binding_migrates_item_local_import_without_provider_call() {
    let app = test_app_with_library(synthetic_same_title_library());
    *app.provider.mode.lock().unwrap() = MockLyricsMode::Fixed;
    assert_eq!(add_song(&app, "同名虚构曲").await.0, StatusCode::OK);
    let session_id = current_session(&app).await;
    let (item_id, revision, _) = current_snapshot(&app).await;

    let (status, imported) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "title": "同名虚构曲",
            "text": "[00:01.00]候选绑定前导入的原创歌词\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert_eq!(imported["lyricsRevision"], 1);

    let (status, preview) = get_json(&app, "/lyrics/current?candidateSongId=s2&localOnly=1").await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["source"]["kind"], "local-import");
    assert_eq!(preview["binding"]["status"], "selected_candidate");
    assert_eq!(preview["binding"]["songId"], "s2");
    assert_eq!(preview["bindingSaved"], false);
    assert_eq!(
        preview["lookup"]["lyrics"]["lines"][0]["text"],
        "候选绑定前导入的原创歌词"
    );
    assert!(app.provider.queries.lock().await.is_empty());
    let (_, before_resolve) = get_json(&app, "/state").await;
    assert_eq!(before_resolve["revision"], json!(revision));
    assert_eq!(before_resolve["state"]["queue"][0]["songId"], Value::Null);

    let (status, resolved) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "songId": Value::Null,
            "candidateSongId": "s2",
            "title": "同名虚构曲",
            "expectedRevision": revision,
            "idempotencyKey": "migrate-local-binding-s2"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["bindingSaved"], true);
    assert_eq!(resolved["metadataSaved"], false);
    assert_eq!(resolved["source"]["kind"], "local-import");
    assert_eq!(
        resolved["lookup"]["lyrics"]["lines"][0]["text"],
        "候选绑定前导入的原创歌词"
    );
    assert_eq!(resolved["binding"]["songId"], "s2");
    assert_eq!(resolved["song"]["rawSongId"], "s2");
    assert_eq!(resolved["song"]["artist"], "乙歌手");
    assert_eq!(resolved["lyricsRevision"], 2);
    assert!(app.provider.queries.lock().await.is_empty());

    let (_, current) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(current["source"]["kind"], "local-import");
    assert_eq!(
        current["lookup"]["lyrics"]["lines"][0]["text"],
        "候选绑定前导入的原创歌词"
    );
    assert_eq!(current["binding"]["status"], "song_id");
    assert_eq!(current["binding"]["songId"], "s2");
    assert_eq!(current["lyricsRevision"], 2);

    let saved: Value =
        serde_json::from_slice(&std::fs::read(app._data.path().join("local-lyrics.json")).unwrap())
            .unwrap();
    assert_eq!(saved["entries"][0]["sessionId"], session_id);
    assert_eq!(saved["entries"][0]["itemId"], item_id);
    assert_eq!(saved["entries"][0]["songId"], "s2");
    assert_eq!(saved["entries"][0]["revision"], 2);
}

#[tokio::test]
async fn stale_candidate_resolve_is_rejected_before_provider_binding_or_metadata_write() {
    let app = test_app_with_library(synthetic_same_title_library());
    *app.provider.mode.lock().unwrap() = MockLyricsMode::Echo;
    assert_eq!(add_song(&app, "同名虚构曲").await.0, StatusCode::OK);
    assert_eq!(add_song(&app, "另一虚构曲").await.0, StatusCode::OK);
    let session_id = current_session(&app).await;
    let (item_id, revision, library_revision) = current_snapshot(&app).await;

    let stale_revision = json!({
        "sessionId": session_id,
        "itemId": item_id,
        "songId": Value::Null,
        "candidateSongId": "s2",
        "title": "同名虚构曲",
        "expectedRevision": revision.saturating_sub(1),
        "idempotencyKey": "stale-candidate-revision"
    });
    let (status, body) = post_json(&app, "/lyrics/current/resolve", stale_revision).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_revision");
    let (status, body) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "sessionId": session_id,
            "itemId": "q_other",
            "candidateSongId": "s2",
            "title": "同名虚构曲",
            "expectedRevision": revision,
            "idempotencyKey": "stale-candidate-item"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");
    let (status, body) = post_json(
        &app,
        "/lyrics/current/resolve",
        json!({
            "sessionId": "other-session",
            "itemId": item_id,
            "candidateSongId": "s2",
            "title": "同名虚构曲",
            "expectedRevision": revision,
            "idempotencyKey": "stale-candidate-session"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");
    assert!(app.provider.queries.lock().await.is_empty());
    let (_, state) = get_json(&app, "/state").await;
    assert_eq!(state["state"]["current"]["songId"], Value::Null);
    assert_eq!(state["state"]["queue"][0]["songId"], Value::Null);
    assert_eq!(state["revision"], json!(revision));
    assert_eq!(state["libraryRevision"], json!(library_revision));
    {
        let runtime = app.runtime.lock().await;
        assert!(runtime
            .library()
            .songs
            .iter()
            .all(|song| { song.id != "s1" && song.id != "s2" || song.duration_ms().is_none() }));
    }

    let gate = Arc::new(LookupGate::new());
    *app.provider.gate.lock().unwrap() = Some(Arc::clone(&gate));
    let router = app.router.clone();
    let request_body = json!({
        "sessionId": session_id,
        "itemId": item_id,
        "songId": Value::Null,
        "candidateSongId": "s2",
        "title": "同名虚构曲",
        "expectedRevision": revision,
        "idempotencyKey": "race-candidate-item-a"
    })
    .to_string();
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
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.entered.notified())
        .await
        .expect("candidate provider lookup should start");
    let (status, _) = post_json(
        &app,
        "/action",
        json!({"name": "removeItem", "args": {"itemId": item_id}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (next_item, revision_after_switch, library_after_switch) = current_snapshot(&app).await;
    assert_ne!(next_item, item_id);
    let (_, state_after_switch) = get_json(&app, "/state").await;
    gate.release.notify_one();
    let (status, body) = pending.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "stale_current");
    assert_eq!(body["revision"], json!(revision_after_switch));

    let (_, state) = get_json(&app, "/state").await;
    assert_eq!(state["state"]["current"]["itemId"], next_item);
    assert_eq!(state["state"]["current"]["title"], "另一虚构曲");
    assert_eq!(
        state["state"]["current"]["songId"],
        state_after_switch["state"]["current"]["songId"]
    );
    assert_eq!(
        state["state"]["queue"],
        state_after_switch["state"]["queue"]
    );
    assert_eq!(state["revision"], state_after_switch["revision"]);
    assert_eq!(
        state["libraryRevision"],
        state_after_switch["libraryRevision"]
    );
    assert!(state["state"]["queue"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["songId"] != "s2"));
    let runtime = app.runtime.lock().await;
    assert_eq!(runtime.revision(), revision_after_switch);
    assert_eq!(runtime.library_revision(), library_after_switch);
    assert!(runtime
        .library()
        .songs
        .iter()
        .all(|song| { song.id != "s1" && song.id != "s2" || song.duration_ms().is_none() }));
}

#[tokio::test]
async fn local_lyrics_are_scoped_per_session_ignore_legacy_entries_and_survive_restart() {
    let data = tempfile::tempdir().unwrap();
    let mut runtime_a =
        CoreRuntime::fresh(json!({}), synthetic_same_title_library(), 1_800_000_000_000);
    let outcome = runtime_a
        .perform_action("addSong", json!({"value": "同名虚构曲"}), 1_800_000_000_000)
        .unwrap();
    assert!(outcome.ok, "{:?}", outcome.body);
    let item_a = runtime_a
        .state()
        .current
        .as_ref()
        .expect("song should be queued")
        .item_id
        .clone();
    let legacy = json!({
        "version": 2,
        "revision": 1,
        "entries": [{
            "itemId": item_a,
            "songId": null,
            "title": "同名虚构曲",
            "artist": null,
            "filename": "legacy-v2.lrc",
            "importedAtMs": 1_000,
            "revision": 1,
            "document": {
                "provider": "local-import",
                "sourceUrl": "",
                "trackId": "",
                "format": "lrc",
                "wordSynced": false,
                "lines": [{
                    "startMs": 0,
                    "endMs": 1_000,
                    "text": "旧版未分场次歌词",
                    "translation": null,
                    "roman": null,
                    "words": [],
                    "agent": null
                }],
                "metadata": {}
            }
        }]
    });
    std::fs::write(
        data.path().join("local-lyrics.json"),
        serde_json::to_vec_pretty(&legacy).unwrap(),
    )
    .unwrap();

    let app_a = app_with_data_and_runtime(data.path(), runtime_a, MockLyricsMode::Fixed);
    let (item_a, _, _) = current_snapshot(&app_a).await;
    let session_a = current_session(&app_a).await;
    let (_, legacy_miss) = get_json(&app_a, "/lyrics/current?localOnly=1").await;
    assert_eq!(legacy_miss["source"]["kind"], "ambiguous");
    assert!(legacy_miss["lookup"]["lyrics"].is_null());
    assert_eq!(legacy_miss["lyricsRevision"], 0);
    let (_, state_a) = get_json(&app_a, "/state").await;
    assert_eq!(state_a["lyricsRevision"], 0);

    let (status, imported_a) = post_json(
        &app_a,
        "/lyrics/import",
        json!({
            "sessionId": session_a,
            "itemId": item_a,
            "title": "同名虚构曲",
            "text": "[00:01.00]A 场次原创歌词\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported_a}");
    assert_eq!(imported_a["lyricsRevision"], 2);
    assert_eq!(imported_a["song"]["sessionId"], session_a);
    let (_, hit_a) = get_json(&app_a, "/lyrics/current?localOnly=1").await;
    assert_eq!(
        hit_a["lookup"]["lyrics"]["lines"][0]["text"],
        "A 场次原创歌词"
    );
    assert_eq!(hit_a["song"]["sessionId"], session_a);

    let saved: Value =
        serde_json::from_slice(&std::fs::read(data.path().join("local-lyrics.json")).unwrap())
            .unwrap();
    assert_eq!(saved["version"], 3);
    assert_eq!(saved["entries"].as_array().unwrap().len(), 2);
    assert!(saved["entries"][0].get("sessionId").is_none());
    assert_eq!(saved["entries"][1]["sessionId"], session_a);

    let runtime_b =
        CoreRuntime::fresh(json!({}), synthetic_same_title_library(), 1_800_000_005_000);
    let app_b = app_with_data_and_runtime(data.path(), runtime_b, MockLyricsMode::Fixed);
    assert_eq!(add_song(&app_b, "同名虚构曲").await.0, StatusCode::OK);
    let (item_b, _, _) = current_snapshot(&app_b).await;
    assert_eq!(item_b, item_a, "new session reuses the same q_N item id");
    let session_b = current_session(&app_b).await;
    assert_ne!(session_b, session_a);
    let (_, miss_b) = get_json(&app_b, "/lyrics/current?localOnly=1").await;
    assert_eq!(miss_b["source"]["kind"], "ambiguous");
    assert!(miss_b["lookup"]["lyrics"].is_null());
    assert_eq!(miss_b["lyricsRevision"], 0);
    let (_, state_b) = get_json(&app_b, "/state").await;
    assert_eq!(state_b["lyricsRevision"], 0);
    assert_eq!(state_b["sessionId"], session_b);

    let (status, imported_b) = post_json(
        &app_b,
        "/lyrics/import",
        json!({
            "sessionId": session_b,
            "itemId": item_b,
            "title": "同名虚构曲",
            "text": "[00:01.00]B 场次原创歌词\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported_b}");
    assert_eq!(imported_b["lyricsRevision"], 3);
    let (_, hit_b) = get_json(&app_b, "/lyrics/current?localOnly=1").await;
    assert_eq!(
        hit_b["lookup"]["lyrics"]["lines"][0]["text"],
        "B 场次原创歌词"
    );
    let (_, still_a) = get_json(&app_a, "/lyrics/current?localOnly=1").await;
    assert_eq!(
        still_a["lookup"]["lyrics"]["lines"][0]["text"],
        "A 场次原创歌词"
    );
    assert_eq!(still_a["lyricsRevision"], 2);

    let (events_a, library_a) = {
        let runtime = app_a.runtime.lock().await;
        (runtime.events().to_vec(), runtime.library().clone())
    };
    drop(app_a);
    let restarted_a = CoreRuntime::from_parts(
        json!({}),
        json!({}),
        library_a,
        events_a,
        session_a.clone(),
        None,
        Box::new(SystemRandom),
        None,
    );
    let app_a_restarted =
        app_with_data_and_runtime(data.path(), restarted_a, MockLyricsMode::Fixed);
    let (_, restarted_hit) = get_json(&app_a_restarted, "/lyrics/current?localOnly=1").await;
    assert_eq!(restarted_hit["song"]["sessionId"], session_a);
    assert_eq!(restarted_hit["song"]["itemId"], item_a);
    assert_eq!(
        restarted_hit["lookup"]["lyrics"]["lines"][0]["text"],
        "A 场次原创歌词"
    );
    assert_eq!(restarted_hit["lyricsRevision"], 2);
}

#[tokio::test]
async fn local_import_prioritizes_over_ambiguous_block_and_notifies_revision() {
    let app = test_app_with_library(synthetic_same_title_library());
    let (status, added) = add_song(&app, "同名虚构曲").await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let session_id = current_session(&app).await;
    let (item_id, _, _) = current_snapshot(&app).await;
    let mut receiver = app.runtime.lock().await.subscribe();

    let (status, first_import) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "title": "同名虚构曲",
            "text": "[00:01.00]虚构本地第一版\n[00:05.00]虚构本地第二行\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first_import}");
    assert_eq!(first_import["lyricsRevision"], 1);
    assert_eq!(first_import["song"]["rawSongId"], Value::Null);
    assert_eq!(first_import["song"]["songId"], Value::Null);
    let event = receiver.try_recv().expect("import must notify lyrics SSE");
    assert_eq!(event.event, "lyrics");
    assert_eq!(event.data["itemId"], item_id);
    assert_eq!(event.data["lyricsRevision"], 1);

    for uri in ["/lyrics/current?localOnly=1", "/lyrics/current"] {
        let (status, body) = get_json(&app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert_eq!(body["source"]["kind"], "local-import", "{uri}");
        assert_eq!(body["lookup"]["lyricsStatus"], "found", "{uri}");
        assert_eq!(body["binding"]["status"], "ambiguous", "{uri}");
        assert_eq!(body["lyricsRevision"], 1, "{uri}");
        assert_eq!(
            body["lookup"]["lyrics"]["lines"][0]["text"], "虚构本地第一版",
            "{uri}"
        );
    }
    assert!(app.provider.queries.lock().await.is_empty());

    let (status, second_import) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "title": "同名虚构曲",
            "text": "[00:01.00]虚构本地替换版\n[00:05.00]替换第二行\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second_import}");
    assert_eq!(second_import["lyricsRevision"], 2);
    let event = receiver.try_recv().expect("replace must notify lyrics SSE");
    assert_eq!(event.event, "lyrics");
    assert_eq!(event.data["lyricsRevision"], 2);

    let (_, current) = get_json(&app, "/lyrics/current").await;
    assert_eq!(current["lyricsRevision"], 2);
    assert_eq!(
        current["lookup"]["lyrics"]["lines"][0]["text"],
        "虚构本地替换版"
    );
    let (_, state) = get_json(&app, "/state").await;
    assert_eq!(state["lyricsRevision"], 2);
    assert!(state["lyricsGlobalRevision"].as_u64().unwrap() >= 2);

    let (status, _) = add_song(&app, "另一虚构曲").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post_json(&app, "/action", json!({"name": "F1", "args": {}})).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post_json(&app, "/action", json!({"name": "F1", "args": {}})).await;
    assert_eq!(status, StatusCode::OK);
    let (_, state) = get_json(&app, "/state").await;
    assert_eq!(state["state"]["current"]["title"], "另一虚构曲");

    let (status, local_only) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(status, StatusCode::OK, "{local_only}");
    assert_eq!(local_only["source"]["kind"], "local-miss");
    assert_eq!(local_only["lookup"]["lyrics"], Value::Null);
    assert!(app.provider.queries.lock().await.is_empty());

    let (status, full) = get_json(&app, "/lyrics/current").await;
    assert_eq!(status, StatusCode::OK, "{full}");
    assert_ne!(full["source"]["kind"], "local-import");
    assert_eq!(full["song"]["title"], "另一虚构曲");
    assert_ne!(
        full["lookup"]["lyrics"]["lines"][0]["text"],
        "虚构本地替换版"
    );
}

#[tokio::test]
async fn provider_failure_states_are_reported_truthfully() {
    let app = test_app_with_library(synthetic_single_library());
    let (status, added) = add_song(&app, "状态虚构曲").await;
    assert_eq!(status, StatusCode::OK, "{added}");

    let cases = [
        (LyricsStatus::Timeout, "timeout", "超时"),
        (LyricsStatus::RateLimited, "rate-limited", "限流"),
        (LyricsStatus::Unauthorized, "unauthorized", "授权"),
        (LyricsStatus::Unavailable, "unavailable", "不可用"),
        (LyricsStatus::NotFound, "not-found", "未收录"),
    ];
    for (provider_status, expected_kind, label_fragment) in cases {
        *app.provider.mode.lock().unwrap() = MockLyricsMode::Status(provider_status);
        let (status, body) = get_json(&app, "/lyrics/current").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["lookup"]["lyricsStatus"], provider_status.as_str());
        assert_eq!(body["source"]["kind"], expected_kind);
        assert!(
            body["source"]["label"]
                .as_str()
                .unwrap()
                .contains(label_fragment),
            "{body}"
        );
    }
    let queries_before = app.provider.queries.lock().await.len();
    let (status, local_only) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(status, StatusCode::OK, "{local_only}");
    assert_eq!(local_only["source"]["kind"], "local-miss");
    assert_eq!(app.provider.queries.lock().await.len(), queries_before);
}

#[tokio::test]
async fn import_completes_while_provider_lookup_is_in_flight() {
    let app = test_app_with_library(SongLibrary {
        songs: vec![Song {
            id: "s1".to_string(),
            title: "并发虚构曲".to_string(),
            tags: Vec::new(),
            extra: json!({"artist": "并发歌手"}).as_object().unwrap().clone(),
        }],
        extra: Default::default(),
    });
    *app.provider.mode.lock().unwrap() = MockLyricsMode::Echo;
    let (status, added) = add_song(&app, "并发虚构曲").await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let session_id = current_session(&app).await;
    let (item_id, _, _) = current_snapshot(&app).await;
    let gate = Arc::new(LookupGate::new());
    *app.provider.gate.lock().unwrap() = Some(Arc::clone(&gate));

    let router = app.router.clone();
    let pending = tokio::spawn(async move {
        router
            .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
            .await
            .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.entered.notified())
        .await
        .expect("provider lookup should start");
    *app.provider.gate.lock().unwrap() = None;

    let started = std::time::Instant::now();
    let (status, imported) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "title": "并发虚构曲",
            "text": "[00:01.00]并发导入虚构歌词\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "import must not wait for an in-flight provider lookup"
    );
    gate.release.notify_waiters();
    let response = tokio::time::timeout(std::time::Duration::from_secs(2), pending)
        .await
        .expect("pending lookup should finish")
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    for uri in ["/lyrics/current?localOnly=1", "/lyrics/current"] {
        let (status, body) = get_json(&app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert_eq!(body["source"]["kind"], "local-import", "{uri}");
        assert_eq!(
            body["lookup"]["lyrics"]["lines"][0]["text"], "并发导入虚构歌词",
            "{uri}"
        );
    }
}

fn take_sse_frame(pending: &mut String) -> Option<(String, Value)> {
    while let Some(index) = pending.find("\n\n") {
        let frame: String = pending.drain(..index + 2).collect();
        let event = frame.lines().find_map(|line| {
            line.strip_prefix("event:")
                .map(|value| value.trim().to_string())
        });
        let data = frame
            .lines()
            .filter_map(|line| line.strip_prefix("data:").map(str::trim))
            .collect::<Vec<_>>()
            .join("\n");
        if let (Some(event), Ok(value)) = (event, serde_json::from_str::<Value>(&data)) {
            return Some((event, value));
        }
    }
    None
}

#[tokio::test]
async fn real_serialized_view_and_sse_frames_match_overlay_js_contract() {
    let app = test_app_with_library(synthetic_same_title_library());
    assert_eq!(add_song(&app, "同名虚构曲").await.0, StatusCode::OK);
    let session_id = current_session(&app).await;
    let (item_id, _, _) = current_snapshot(&app).await;

    let (status, http_initial_state) = get_json(&app, "/state").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(http_initial_state["sessionId"], session_id);
    assert_eq!(http_initial_state["lyricsRevision"], 0);
    assert!(http_initial_state["state"].get("lyricsRevision").is_none());

    let (status, old_lookup) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(old_lookup["lyricsRevision"], 0);
    assert!(old_lookup["lookup"]["lyrics"].is_null());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = app.router.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let client = reqwest::Client::new();
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        client.get(format!("http://{address}/events")).send(),
    )
    .await
    .expect("SSE connect should return")
    .expect("SSE connect should succeed");
    let mut stream = response.bytes_stream();
    let mut pending = String::new();
    let mut initial_state = None;
    while initial_state.is_none() {
        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
            .await
            .expect("initial SSE state frame should arrive")
            .expect("SSE stream should stay open")
            .expect("SSE chunk should be readable");
        pending.push_str(&String::from_utf8_lossy(&chunk).replace("\r\n", "\n"));
        while let Some((event, value)) = take_sse_frame(&mut pending) {
            if event == "state" {
                initial_state = Some(value);
                break;
            }
        }
    }
    let initial_state = initial_state.unwrap();
    assert_eq!(initial_state["sessionId"], session_id);
    assert_eq!(initial_state["lyricsRevision"], 0);
    assert!(initial_state["state"].get("lyricsRevision").is_none());

    let (status, imported) = post_json(
        &app,
        "/lyrics/import",
        json!({
            "sessionId": session_id,
            "itemId": item_id,
            "title": "同名虚构曲",
            "text": "[00:01.00]契约测试原创虚构歌词\n"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert_eq!(imported["lyricsRevision"], 1);

    let mut lyrics_event = None;
    while lyrics_event.is_none() {
        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
            .await
            .expect("lyrics SSE event should arrive")
            .expect("SSE stream should stay open")
            .expect("SSE chunk should be readable");
        pending.push_str(&String::from_utf8_lossy(&chunk).replace("\r\n", "\n"));
        while let Some((event, value)) = take_sse_frame(&mut pending) {
            if event == "lyrics" {
                lyrics_event = Some(value);
                break;
            }
        }
    }
    let lyrics_event = lyrics_event.unwrap();
    assert_eq!(lyrics_event["sessionId"], session_id);
    assert_eq!(lyrics_event["itemId"], item_id);
    assert_eq!(lyrics_event["lyricsRevision"], 1);

    let (status, final_state) = get_json(&app, "/state").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(final_state["lyricsRevision"], 1);
    let (status, new_lookup) = get_json(&app, "/lyrics/current?localOnly=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(new_lookup["lyricsRevision"], 1);
    assert_eq!(new_lookup["source"]["kind"], "local-import");
    server.abort();

    let bundle = json!({
        "initialState": initial_state,
        "httpInitialState": http_initial_state,
        "finalState": final_state,
        "lyricsEvent": lyrics_event,
        "oldLookup": old_lookup,
        "newLookup": new_lookup,
    });
    let staging = tempfile::tempdir().unwrap();
    let bundle_path = staging.path().join("real-view-contract.json");
    std::fs::write(&bundle_path, serde_json::to_vec(&bundle).unwrap()).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/lyrics-overlay/real-view-contract.mjs");
    let output = std::process::Command::new("node")
        .arg(&script)
        .arg(&bundle_path)
        .output()
        .expect("node is required for the real View-to-JS overlay contract test");
    assert!(
        output.status.success(),
        "real View-to-JS contract failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
