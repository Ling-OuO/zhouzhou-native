use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Mutex;
use tower::ServiceExt;
use zhouzhou_application::CoreRuntime;
use zhouzhou_domain::{Song, SongLibrary};
use zhouzhou_lyrics_provider::{
    DurationResolution, LyricLine, LyricWord, LyricsDocument, LyricsLookup, LyricsProvider,
    LyricsStatus, ProviderAttempt, SongMetadata, SongQuery,
};
use zhouzhou_overlay_server::{build_router, ServerContext};

struct TestApp {
    router: axum::Router,
    provider: Arc<MockLyricsProvider>,
    _data: TempDir,
}

#[derive(Default)]
struct MockLyricsProvider {
    queries: Mutex<Vec<SongQuery>>,
}

#[async_trait]
impl LyricsProvider for MockLyricsProvider {
    async fn lookup(&self, query: &SongQuery) -> LyricsLookup {
        self.queries.lock().await.push(query.clone());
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
    let runtime = CoreRuntime::fresh(json!({}), library, 1_000);
    let provider = Arc::new(MockLyricsProvider::default());
    let context = ServerContext::new(
        Arc::new(Mutex::new(runtime)),
        assets,
        data.path().to_path_buf(),
    )
    .with_lyrics_provider(provider.clone());
    TestApp {
        router: build_router(context),
        provider,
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

#[tokio::test]
async fn lyrics_endpoint_enriches_real_duration_without_claiming_playback() {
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

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
        .await
        .unwrap();
    let (status, body) = response_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["metadataSaved"], true);
    assert_eq!(body["lookup"]["duration"]["durationMs"], 269_000);
    assert_eq!(body["lookup"]["duration"]["source"], "netease");
    assert_eq!(body["lookup"]["lyrics"]["provider"], "amll-ttml-db");
    assert_eq!(body["lookup"]["lyrics"]["wordSynced"], true);
    assert_eq!(body["lookup"]["lyrics"]["lines"][0]["text"], "故事");
    assert_eq!(
        body["lookup"]["lyrics"]["lines"][0]["translation"],
        "The story"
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
    assert_eq!(library["songs"][0]["durationMs"], 269_000);
    assert_eq!(library["songs"][0]["durationSec"], 269);
    assert_eq!(library["songs"][0]["durationSource"], "netease");
    assert_eq!(library["songs"][0]["artist"], "周杰伦");

    let response = app
        .router
        .clone()
        .oneshot(request(Method::GET, "/lyrics/current", Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let queries = app.provider.queries.lock().await.clone();
    assert_eq!(queries.len(), 2);
    assert_eq!(queries[1].duration_ms, Some(269_000));
    assert_eq!(queries[1].duration_source.as_deref(), Some("netease"));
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
