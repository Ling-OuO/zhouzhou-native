pub mod assets;
mod diagnostics;
pub mod import;
pub mod ingress;
mod lyrics;

use std::{
    convert::Infallible,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use async_stream::stream;
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode, Uri},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{any, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::Stream;
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch, Mutex};
use tower_http::compression::CompressionLayer;
use zhouzhou_application::CoreRuntime;
use zhouzhou_domain::{
    js,
    walkman_svg::{cover_uri, render_with_cover_external_assets},
};
use zhouzhou_lyrics_provider::{LyricsProvider, ResolvedLyricsProvider, UnavailableLyricsProvider};

use crate::{
    assets::{embedded_response, filesystem_response, AssetSet},
    import::import_playlist,
    ingress::{CompatibleDanmakuParser, DanmakuParser, ParseOutcome},
};

pub trait HostActions: Send + Sync {
    fn window_topmost(&self, on: bool) -> Result<Value, String>;
    fn obs_sync_bounds(&self, bounds: &Value) -> Result<Value, String>;
    fn reconnect_dyhub(&self) -> Value;
    fn dyhub_status(&self) -> Value;
    fn obs_status(&self) -> Value;
    fn danmaku_status(&self) -> Value;
}

#[derive(Debug, Default)]
pub struct UnavailableHost;

impl HostActions for UnavailableHost {
    fn window_topmost(&self, _on: bool) -> Result<Value, String> {
        Err("native-window-control-unavailable".to_string())
    }

    fn obs_sync_bounds(&self, _bounds: &Value) -> Result<Value, String> {
        Err("obs-integration-unavailable".to_string())
    }

    fn reconnect_dyhub(&self) -> Value {
        json!({"reachable": false, "error": "collector-adapter-not-configured"})
    }

    fn dyhub_status(&self) -> Value {
        json!({"reachable": false, "error": "collector-adapter-not-configured"})
    }

    fn obs_status(&self) -> Value {
        json!({"reachable": false})
    }

    fn danmaku_status(&self) -> Value {
        json!({"state": "unavailable", "label": "SDK 未接入", "detail": "原生主机未提供弹幕监听器"})
    }
}

#[derive(Clone)]
pub struct ServerContext {
    pub runtime: Arc<Mutex<CoreRuntime>>,
    pub assets_dir: PathBuf,
    pub data_dir: PathBuf,
    pub clients: Arc<AtomicU64>,
    pub last_bounds: Arc<Mutex<Option<Value>>>,
    pub parser: Arc<dyn DanmakuParser>,
    pub host: Arc<dyn HostActions>,
    pub lyrics: Arc<dyn LyricsProvider>,
    pub shutdown: Option<watch::Sender<()>>,
    system_fonts: Arc<OnceLock<Vec<String>>>,
    cover: Arc<Mutex<Option<CachedCover>>>,
    resolve_cache: Arc<lyrics::ResolveCache>,
    local_lyrics: Arc<lyrics::LocalLyricsStore>,
}

struct CachedCover {
    name: String,
    modified: Option<SystemTime>,
    uri: Option<Arc<str>>,
    checked_at: Instant,
}

const COVER_CACHE_TTL: Duration = Duration::from_secs(1);
const COVER_MAX_BYTES: u64 = 8 * 1024 * 1024;

impl ServerContext {
    pub fn new(runtime: Arc<Mutex<CoreRuntime>>, assets_dir: PathBuf, data_dir: PathBuf) -> Self {
        let lyrics: Arc<dyn LyricsProvider> = match ResolvedLyricsProvider::from_default_config() {
            Ok(provider) => Arc::new(provider),
            Err(error) => Arc::new(UnavailableLyricsProvider::new(format!("{error:?}"))),
        };
        let local_lyrics = Arc::new(lyrics::LocalLyricsStore::new(&data_dir));
        Self {
            runtime,
            assets_dir,
            data_dir,
            clients: Arc::new(AtomicU64::new(0)),
            last_bounds: Arc::new(Mutex::new(None)),
            parser: Arc::new(CompatibleDanmakuParser),
            host: Arc::new(UnavailableHost),
            lyrics,
            shutdown: None,
            system_fonts: Arc::new(OnceLock::new()),
            cover: Arc::new(Mutex::new(None)),
            resolve_cache: Arc::new(lyrics::ResolveCache::new()),
            local_lyrics,
        }
    }

    pub fn with_parser(mut self, parser: Arc<dyn DanmakuParser>) -> Self {
        self.parser = parser;
        self
    }

    pub fn with_host(mut self, host: Arc<dyn HostActions>) -> Self {
        self.host = host;
        self
    }

    pub fn with_lyrics_provider(mut self, lyrics: Arc<dyn LyricsProvider>) -> Self {
        self.lyrics = lyrics;
        self
    }

    pub fn with_shutdown(mut self, shutdown: watch::Sender<()>) -> Self {
        self.shutdown = Some(shutdown);
        self
    }

    pub fn with_last_bounds(mut self, bounds: Option<Value>) -> Self {
        self.last_bounds = Arc::new(Mutex::new(bounds));
        self
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn json_response(status: StatusCode, value: Value) -> Response {
    (status, Json(value)).into_response()
}

fn internal_error(message: impl Into<String>) -> Response {
    json_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        json!({"error": "internal", "message": message.into()}),
    )
}

fn parse_json_body(bytes: &Bytes) -> Result<Value, String> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes).map_err(|_| "invalid json".to_string())
}

async fn cors_middleware(request: Request, next: Next) -> Response {
    if request.method() == axum::http::Method::OPTIONS {
        let mut response = StatusCode::NO_CONTENT.into_response();
        let headers = response.headers_mut();
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
        headers.insert(
            "access-control-allow-private-network",
            HeaderValue::from_static("true"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET,POST,OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("content-type,x-dyhub-signature,idempotency-key"),
        );
        return response;
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    response.headers_mut().insert(
        "access-control-allow-private-network",
        HeaderValue::from_static("true"),
    );
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type == "application/json" {
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
    } else if content_type.starts_with("text/event-stream") {
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-transform"),
        );
        headers.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
        headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    }
    response
}

pub fn build_router(context: ServerContext) -> Router {
    Router::new()
        .route("/", get(root_entry))
        .route("/dock", any(dock_entry))
        .route("/overlay", any(overlay_entry))
        .route("/lyrics-overlay", any(lyrics_overlay_entry))
        .route("/bg", any(bg_entry))
        .route("/dock/{*path}", any(dock_asset))
        .route("/overlay/{*path}", any(overlay_asset))
        .route("/lyrics-overlay/{*path}", any(lyrics_overlay_asset))
        .route("/shared/{*path}", any(shared_asset))
        .route("/deco/{*path}", any(deco_asset))
        .route("/bg/{*path}", any(bg_asset))
        .route("/fonts/{*path}", any(font_asset))
        .route("/frames/{*path}", any(frame_asset))
        .route("/fonts/manifest", get(font_manifest))
        .route("/fonts/system", get(system_fonts))
        .route("/deco/manifest", get(deco_manifest))
        .route("/bg/image", get(background_image))
        .route("/frames", get(frames_list).post(frame_upload))
        .route("/backup", get(backup_get).post(backup_post))
        .route("/health", get(health))
        .route("/diagnostics", get(diagnostics_get))
        .route("/lyrics", get(lyrics::lyrics_lookup))
        .route("/lyrics/current", get(lyrics::lyrics_current))
        .route(
            "/lyrics/current/resolve",
            post(lyrics::lyrics_current_resolve),
        )
        .route("/lyrics/config", get(lyrics::lyrics_config))
        .route("/lyrics/sources", get(lyrics::lyrics_sources))
        .route("/lyrics/import", post(lyrics::lyrics_import))
        .route("/lyrics/preview", get(lyrics::lyrics_preview))
        .route("/state", get(state_get))
        .route("/render/walkman.svg", get(walkman_svg))
        .route("/events", get(events_get))
        .route("/action", post(action_post))
        .route("/ingest/danmaku", post(ingest_danmaku))
        .route("/library/import", post(library_import))
        .route("/library", get(library_get).post(library_post))
        .route("/settings", get(settings_get).post(settings_post))
        .route("/settings/defaults", get(settings_defaults))
        .route("/window/size", post(window_size))
        .route("/window/top", post(window_top))
        .route("/layout/bounds", post(layout_bounds))
        .route("/fix/reconnect", post(fix_reconnect))
        .route("/obs/sync-bounds", post(obs_sync_bounds))
        .route("/shutdown", post(shutdown))
        .route("/recap", get(recap))
        .route("/statistics", get(statistics))
        .route("/sessions", get(sessions_get))
        .route("/sessions/new", post(sessions_new))
        .route("/sessions/{id}/restore", post(sessions_restore))
        .route("/sessions/{id}/delete", post(sessions_delete))
        .route("/sessions/{id}/export", get(sessions_export))
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(1_000_000))
        .layer(CompressionLayer::new().gzip(true))
        .layer(middleware::from_fn(cors_middleware))
        .with_state(context)
}

fn redirect_found(location: &str) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    if let Ok(location) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, location);
    }
    response
}

async fn root_entry() -> Response {
    redirect_found("/dock")
}

async fn walkman_svg(State(context): State<ServerContext>) -> Response {
    let now = now_ms();
    let mut view = context.runtime.lock().await.render_view(now);
    view["timers"]["nowMs"] = json!(now);
    let state = &view["state"];
    let layout = &state["settings"]["layout"];
    let cover = walkman_cover(&context, &layout["panel"]).await;
    let svg = render_with_cover_external_assets(
        layout,
        state,
        &view["timers"],
        cover.as_deref(),
        "/deco",
    );
    let mut response = Response::new(Body::from(svg));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("image/svg+xml; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn walkman_cover(context: &ServerContext, panel: &Value) -> Option<Arc<str>> {
    use tokio::io::AsyncReadExt;
    let name = panel["artImage"].as_str()?;
    if panel["showArt"] == false
        || panel["artMode"] == "wave"
        || name.is_empty()
        || name.starts_with('.')
        || name.contains(['/', '\\', ':'])
    {
        return None;
    }
    {
        let cover = context.cover.lock().await;
        if let Some(cached) = cover.as_ref() {
            if cached.name == name && cached.checked_at.elapsed() < COVER_CACHE_TTL {
                return cached.uri.clone();
            }
        }
    }
    let modified = cover_modified(context, name).await;
    let Some(modified) = modified else {
        *context.cover.lock().await = Some(CachedCover {
            name: name.to_owned(),
            modified: None,
            uri: None,
            checked_at: Instant::now(),
        });
        return None;
    };
    {
        let mut cover = context.cover.lock().await;
        if let Some(cached) = cover.as_mut() {
            if cached.name == name && cached.modified == Some(modified) {
                if let Some(uri) = cached.uri.clone() {
                    cached.checked_at = Instant::now();
                    return Some(uri);
                }
            }
        }
    }
    let mut bytes = Vec::new();
    let mut read_ok = false;
    let file = context.data_dir.join("frames").join(name);
    if let Ok(file) = tokio::fs::File::open(file).await {
        if file
            .take(COVER_MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .await
            .is_ok()
        {
            read_ok = true;
        }
    }
    let uri = if read_ok {
        tokio::task::spawn_blocking(move || cover_uri(&bytes))
            .await
            .ok()
            .flatten()
            .map(Arc::<str>::from)
    } else {
        None
    };
    let Some(uri) = uri else {
        *context.cover.lock().await = Some(CachedCover {
            name: name.to_owned(),
            modified: Some(modified),
            uri: None,
            checked_at: Instant::now(),
        });
        return None;
    };
    *context.cover.lock().await = Some(CachedCover {
        name: name.to_owned(),
        modified: Some(modified),
        uri: Some(uri.clone()),
        checked_at: Instant::now(),
    });
    Some(uri)
}

async fn cover_modified(context: &ServerContext, name: &str) -> Option<SystemTime> {
    let directory = context.data_dir.join("frames");
    if tokio::fs::symlink_metadata(&directory)
        .await
        .ok()?
        .is_symlink()
    {
        return None;
    }
    let metadata = tokio::fs::symlink_metadata(directory.join(name))
        .await
        .ok()?;
    if !metadata.is_file() || metadata.len() > COVER_MAX_BYTES {
        return None;
    }
    metadata.modified().ok()
}

fn entry_redirect(path: &str, uri: &Uri) -> Response {
    let query = uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    redirect_found(&format!("/{path}/index.html{query}"))
}

async fn dock_entry(uri: Uri) -> Response {
    entry_redirect("dock", &uri)
}

async fn overlay_entry(uri: Uri) -> Response {
    entry_redirect("overlay", &uri)
}

async fn lyrics_overlay_entry(uri: Uri) -> Response {
    entry_redirect("lyrics-overlay", &uri)
}

async fn bg_entry(uri: Uri) -> Response {
    entry_redirect("bg", &uri)
}

async fn dock_asset(
    State(_): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    embedded_response(AssetSet::Dock, &path, &headers)
}

async fn overlay_asset(
    State(_): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    embedded_response(AssetSet::Overlay, &path, &headers)
}

async fn lyrics_overlay_asset(
    State(_): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    embedded_response(AssetSet::LyricsOverlay, &path, &headers)
}

async fn shared_asset(
    State(_): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    embedded_response(AssetSet::Shared, &path, &headers)
}

async fn deco_asset(
    State(_): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    embedded_response(AssetSet::Deco, &path, &headers)
}

async fn bg_asset(
    State(_): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    embedded_response(AssetSet::Bg, &path, &headers)
}

async fn font_asset(
    State(context): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    filesystem_response(&context.assets_dir.join("fonts"), &path, &headers)
}

async fn frame_asset(
    State(context): State<ServerContext>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    filesystem_response(&context.data_dir.join("frames"), &path, &headers)
}

async fn font_manifest(State(context): State<ServerContext>) -> Response {
    let path = context.assets_dir.join("fonts").join("manifest.json");
    match tokio::fs::read_to_string(path).await {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(value) => Json(value).into_response(),
            Err(_) => Json(json!([])).into_response(),
        },
        Err(_) => Json(json!([])).into_response(),
    }
}

async fn deco_manifest() -> Response {
    match AssetSet::Deco.get("manifest.json") {
        Some(data) => match serde_json::from_slice::<Value>(&data) {
            Ok(value) => Json(value).into_response(),
            Err(_) => Json(json!([])).into_response(),
        },
        None => Json(json!([])).into_response(),
    }
}

async fn system_fonts(State(context): State<ServerContext>) -> Response {
    let fonts = context.system_fonts.get_or_init(list_system_fonts).clone();
    Json(fonts).into_response()
}

#[cfg(windows)]
fn list_system_fonts() -> Vec<String> {
    use std::collections::BTreeSet;

    use winreg::{enums::*, RegKey};

    let mut names = BTreeSet::new();
    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let Ok(root) = RegKey::predef(hive)
            .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts")
        else {
            continue;
        };
        for value in root.enum_values().flatten() {
            let mut name = value.0;
            for suffix in [
                " (TrueType)",
                " (OpenType)",
                " (All res)",
                " (Japanese)",
                " (Chinese Simplified)",
                " (Chinese Traditional)",
                " (Korean)",
                " (Cyrillic)",
                " (Greek)",
                " (Baltic)",
                " (Turkish)",
                " (Hebrew)",
                " (Arabic)",
                " (OEM)",
                " (Western)",
                " (Central Europe)",
                " (Eastern Europe)",
            ] {
                if name.ends_with(suffix) {
                    name.truncate(name.len() - suffix.len());
                    break;
                }
            }
            let tokens = [
                "Regular",
                "Bold",
                "Italic",
                "Bold Italic",
                "Light",
                "Medium",
                "Semibold",
                "Black",
                "Thin",
                "Heavy",
                "ExtraBold",
                "ExtraLight",
                "Ultra",
                "Narrow",
                "Condensed",
                "Mono",
                "UI",
            ];
            for token in tokens {
                if let Some(stripped) = name.strip_suffix(&format!(" {token}")) {
                    name = stripped.to_string();
                    break;
                }
            }
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                names.insert(trimmed.to_string());
            }
        }
    }
    names.into_iter().collect()
}

#[cfg(not(windows))]
fn list_system_fonts() -> Vec<String> {
    Vec::new()
}

async fn background_image(State(context): State<ServerContext>) -> Response {
    for (name, content_type) in [
        ("bg.jpg", "image/jpeg"),
        ("bg.jpeg", "image/jpeg"),
        ("bg.png", "image/png"),
        ("bg.webp", "image/webp"),
    ] {
        if let Ok(data) = tokio::fs::read(context.data_dir.join(name)).await {
            let mut response = Response::new(Body::from(data));
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return response;
        }
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn frames_list(State(context): State<ServerContext>) -> Response {
    let mut files = Vec::new();
    if let Ok(mut entries) = tokio::fs::read_dir(context.data_dir.join("frames")).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".png") || lower.ends_with(".webp") || lower.ends_with(".jpg") {
                files.push(name);
            }
        }
    }
    files.sort();
    Json(files).into_response()
}

fn sanitize_frame_name(input: &str) -> String {
    let mut result = String::new();
    for character in input.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-') {
            result.push(character);
        } else {
            result.push('_');
        }
    }
    js::slice_utf16(&result, 60)
}

fn image_kind(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("png")
    } else if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

async fn frame_upload(State(context): State<ServerContext>, body: Bytes) -> Response {
    let Ok(body) = parse_json_body(&body) else {
        return internal_error("invalid json");
    };
    let raw_name = match body.get("name") {
        Some(value) if js::truthy(Some(value)) => js::string(Some(value)),
        _ => "frame.png".to_string(),
    };
    let name = sanitize_frame_name(&raw_name);
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(extension.as_str(), "png" | "webp" | "jpg") || name == "." || name == ".." {
        return json_response(
            StatusCode::OK,
            json!({"ok": false, "error": "unsupported-file-type"}),
        );
    }
    let data = body
        .get("data")
        .map(|value| js::string(Some(value)))
        .unwrap_or_default();
    let payload = if data.starts_with("data:") {
        data.split_once(',')
            .map(|(_, payload)| payload)
            .unwrap_or("")
    } else {
        data.as_str()
    };
    let Ok(bytes) = STANDARD.decode(payload) else {
        return json_response(
            StatusCode::OK,
            json!({"ok": false, "error": "invalid-base64"}),
        );
    };
    if bytes.len() < 100 {
        return json_response(StatusCode::OK, json!({"ok": false, "error": "empty"}));
    }
    let Some(kind) = image_kind(&bytes) else {
        return json_response(
            StatusCode::OK,
            json!({"ok": false, "error": "unsupported-file-type"}),
        );
    };
    if !((kind == "jpg" && extension == "jpg") || (kind != "jpg" && kind == extension)) {
        return json_response(
            StatusCode::OK,
            json!({"ok": false, "error": "extension-mismatch"}),
        );
    }
    let directory = context.data_dir.join("frames");
    if let Err(error) = tokio::fs::create_dir_all(&directory).await {
        return json_response(
            StatusCode::OK,
            json!({"ok": false, "error": error.to_string()}),
        );
    }
    if let Err(error) = tokio::fs::write(directory.join(&name), bytes).await {
        return json_response(
            StatusCode::OK,
            json!({"ok": false, "error": error.to_string()}),
        );
    }
    *context.cover.lock().await = None;
    json_response(StatusCode::OK, json!({"ok": true, "name": name}))
}

async fn backup_get(State(context): State<ServerContext>) -> Response {
    let runtime = context.runtime.lock().await;
    let mut backup = runtime.backup(now_ms());
    normalize_backup_timestamp(&mut backup);
    Json(backup).into_response()
}

fn normalize_backup_timestamp(backup: &mut Value) {
    let Some(exported_at) = backup
        .get_mut("exportedAt")
        .and_then(|value| value.as_str().map(str::to_owned))
    else {
        return;
    };
    let Some(core) = exported_at.strip_suffix("+00:00") else {
        return;
    };
    let has_fraction = core
        .rsplit_once('T')
        .is_some_and(|(_, time)| time.contains('.'));
    let normalized = if has_fraction {
        format!("{core}Z")
    } else {
        format!("{core}.000Z")
    };
    if let Some(object) = backup.as_object_mut() {
        object.insert("exportedAt".to_string(), Value::String(normalized));
    }
}

async fn backup_post(State(context): State<ServerContext>, body: Bytes) -> Response {
    let Ok(body) = parse_json_body(&body) else {
        return internal_error("invalid json");
    };
    let mut backup = body;
    if let Some(object) = backup.as_object_mut() {
        let valid_library = object
            .get("library")
            .and_then(|library| library.get("songs"))
            .is_some_and(Value::is_array);
        if !valid_library {
            object.remove("library");
        }
    }
    let mut runtime = context.runtime.lock().await;
    match runtime.replace_backup(&backup, now_ms()) {
        Ok(songs) => json_response(StatusCode::OK, json!({"ok": true, "songs": songs})),
        Err(error) => json_response(StatusCode::OK, json!({"ok": false, "error": error})),
    }
}

async fn health(State(context): State<ServerContext>) -> Response {
    let runtime = context.runtime.lock().await;
    let last_event_at = runtime.events().last().map(|event| event.t);
    let last_action_at = runtime.last_action_at();
    let mut last_danmaku_at = json!({"userscript": null, "dyhub": null});
    if let Some(object) = last_danmaku_at.as_object_mut() {
        for (source, at) in runtime.last_danmaku_at() {
            object.insert(source.clone(), json!(at));
        }
    }
    let dedup_dropped = runtime.dedup_dropped();
    let danmaku = runtime.danmaku_stats();
    let session_id = runtime.session_id().to_string();
    let anchor = runtime
        .settings()
        .pointer("/anchor/roomId")
        .cloned()
        .unwrap_or(Value::Null);
    drop(runtime);
    let obs = context.host.obs_status();
    let dyhub = context.host.dyhub_status();
    let danmaku_status = context.host.danmaku_status();
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "version": env!("CARGO_PKG_VERSION"),
            "platform": platform_display(),
            "diagnosticsEndpoint": "/diagnostics",
            "ahk": false,
            "obs": obs,
            "lastEventAt": last_event_at,
            "lastActionAt": last_action_at,
            "lastDanmakuAt": last_danmaku_at,
            "dedupDropped": dedup_dropped,
            "danmaku": danmaku,
            "dyhub": dyhub,
            "danmakuSdk": danmaku_status,
            "clients": context.clients.load(Ordering::Relaxed),
            "sessionId": session_id,
            "anchor": anchor
        }),
    )
}

async fn diagnostics_get(State(context): State<ServerContext>) -> Response {
    let now = now_ms();
    let (
        room_configured,
        dyhub_secret_configured,
        proxy_configured,
        auto_start_on_live,
        overlay_fit,
        state_status,
        queue_count,
        pending_count,
        suspended_count,
        current_present,
        completed_song_count,
        danmaku_stats,
        last_danmaku_at,
        sensitive_values,
    ) = {
        let runtime = context.runtime.lock().await;
        let settings = runtime.settings();
        let view = runtime.view(now);
        let state = view.get("state").cloned().unwrap_or(Value::Null);
        let room_configured = configured_value_text(settings.pointer("/anchor/roomId")).is_some();
        let dyhub_secret_configured = settings
            .get("dyhubSecret")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty());
        let proxy_configured = proxy_is_configured(settings);
        let auto_start_on_live = settings
            .get("autoStartOnLive")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let overlay_fit = settings
            .get("overlayFit")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let state_status = state
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let queue_count = array_len(state.get("queue"));
        let pending_count = array_len(state.get("pending"));
        let suspended_count = array_len(state.get("suspended"));
        let current_present = state.get("current").is_some_and(|value| !value.is_null());
        let completed_song_count = array_len(state.get("sung"));
        let danmaku_stats = runtime.danmaku_stats();
        let last_danmaku_at = runtime
            .last_danmaku_at()
            .iter()
            .map(|(source, at)| (source.clone(), *at))
            .collect();
        let mut sensitive_values = Vec::new();
        if let Some(secret) = settings.get("dyhubSecret").and_then(Value::as_str) {
            if !secret.trim().is_empty() {
                sensitive_values.push(secret.to_string());
            }
        }
        if let Some(room) = configured_value_text(settings.pointer("/anchor/roomId")) {
            sensitive_values.push(room);
        }
        (
            room_configured,
            dyhub_secret_configured,
            proxy_configured,
            auto_start_on_live,
            overlay_fit,
            state_status,
            queue_count,
            pending_count,
            suspended_count,
            current_present,
            completed_song_count,
            danmaku_stats,
            last_danmaku_at,
            sensitive_values,
        )
    };
    let danmaku_status = context.host.danmaku_status();
    let dyhub_status = context.host.dyhub_status();
    let obs_status = context.host.obs_status();
    let diagnostics = diagnostics::build(diagnostics::DiagnosticsInput {
        now,
        room_configured,
        dyhub_secret_configured,
        proxy_configured,
        auto_start_on_live,
        overlay_fit,
        state_status,
        queue_count,
        pending_count,
        suspended_count,
        current_present,
        completed_song_count,
        danmaku_stats,
        last_danmaku_at,
        danmaku_status,
        dyhub_status,
        obs_status,
        sensitive_values,
    });
    json_response(StatusCode::OK, diagnostics)
}

fn platform_display() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn configured_value_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Value::Number(number) if number.as_i64() != Some(0) => Some(number.to_string()),
        _ => None,
    }
}

fn proxy_is_configured(settings: &Value) -> bool {
    configured_value_text(settings.get("proxyUrl")).is_some()
        || ["ZHOUZHOU_PROXY_URL", "HTTPS_PROXY", "HTTP_PROXY"]
            .iter()
            .any(|key| {
                std::env::var(key)
                    .ok()
                    .is_some_and(|value| !value.trim().is_empty())
            })
}

fn array_len(value: Option<&Value>) -> usize {
    value.and_then(Value::as_array).map_or(0, Vec::len)
}

async fn state_get(State(context): State<ServerContext>) -> Response {
    let view = {
        let runtime = context.runtime.lock().await;
        runtime.view(now_ms())
    };
    Json(view_with_lyrics_revision(&context.local_lyrics, view)).into_response()
}

fn view_with_lyrics_revision(local_lyrics: &lyrics::LocalLyricsStore, mut view: Value) -> Value {
    let session_id = view
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let item_id = view
        .pointer("/state/current/itemId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let lyrics_revision = local_lyrics.item_revision(session_id.as_deref(), item_id.as_deref());
    let global_revision = local_lyrics.global_revision();
    if let Some(object) = view.as_object_mut() {
        object.insert("lyricsRevision".to_string(), json!(lyrics_revision));
        object.insert("lyricsGlobalRevision".to_string(), json!(global_revision));
    }
    view
}

struct ClientGuard(Arc<AtomicU64>);

impl ClientGuard {
    fn new(clients: Arc<AtomicU64>) -> Self {
        clients.fetch_add(1, Ordering::Relaxed);
        Self(clients)
    }
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn events_get(
    State(context): State<ServerContext>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut shutdown = context.shutdown.as_ref().map(watch::Sender::subscribe);
    let (mut receiver, initial) = {
        let runtime = context.runtime.lock().await;
        (runtime.subscribe(), runtime.view(now_ms()))
    };
    let initial = view_with_lyrics_revision(&context.local_lyrics, initial);
    let local_lyrics = Arc::clone(&context.local_lyrics);
    let runtime = context.runtime.clone();
    let guard = ClientGuard::new(context.clients.clone());
    let stream = stream! {
        let _guard = guard;
        if let Ok(data) = serde_json::to_string(&initial) {
            yield Ok(Event::default().event("state").retry(Duration::from_secs(2)).data(data));
        }
        loop {
            let notification = if let Some(signal) = &mut shutdown {
                tokio::select! {
                    _ = signal.changed() => break,
                    result = receiver.recv() => result,
                }
            } else {
                receiver.recv().await
            };
            match notification {
                Ok(notification) => {
                    if notification.event == "state" {
                        let parsed = notification
                            .encoded
                            .as_ref()
                            .and_then(|encoded| serde_json::from_str::<Value>(encoded).ok())
                            .unwrap_or_else(|| notification.data.clone());
                        if parsed.is_object() {
                            let decorated = view_with_lyrics_revision(&local_lyrics, parsed);
                            if let Ok(data) = serde_json::to_string(&decorated) {
                                yield Ok(Event::default().event("state").data(data));
                                continue;
                            }
                        }
                        if let Some(encoded) = notification.encoded {
                            yield Ok(Event::default().event("state").data(encoded.as_ref()));
                        } else if let Ok(data) = serde_json::to_string(&notification.data) {
                            yield Ok(Event::default().event("state").data(data));
                        }
                    } else if notification.event == "lyrics" {
                        let mut data = notification.data;
                        if let Some(object) = data.as_object_mut() {
                            object
                                .entry("lyricsGlobalRevision".to_string())
                                .or_insert_with(|| json!(local_lyrics.global_revision()));
                        }
                        if let Ok(data) = serde_json::to_string(&data) {
                            yield Ok(Event::default().event("lyrics").data(data));
                        }
                    } else if let Some(encoded) = notification.encoded {
                        yield Ok(Event::default()
                            .event(notification.event)
                            .data(encoded.as_ref()));
                    } else if let Ok(data) = serde_json::to_string(&notification.data) {
                        yield Ok(Event::default().event(notification.event).data(data));
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let view = runtime.lock().await.view(now_ms());
                    let view = view_with_lyrics_revision(&local_lyrics, view);
                    if let Ok(data) = serde_json::to_string(&view) {
                        yield Ok(Event::default().event("state").data(data));
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}

async fn action_post(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    let name = js::string(body.get("name"));
    let args = body
        .get("args")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let header_key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let body_key = body
        .get("idempotencyKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let idempotency_key = header_key.or(body_key);
    let mut runtime = context.runtime.lock().await;
    match runtime.perform_action_with_idempotency_key(
        &name,
        args,
        now_ms(),
        idempotency_key.as_deref(),
    ) {
        Ok(response) => {
            let status = if response.ok {
                StatusCode::OK
            } else if response.body.get("error").and_then(Value::as_str)
                == Some("invalid-idempotency-key")
            {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::CONFLICT
            };
            json_response(status, response.body)
        }
        Err(error) => internal_error(error),
    }
}

async fn ingest_danmaku(
    State(context): State<ServerContext>,
    headers: HeaderMap,
    raw: Bytes,
) -> Response {
    let body = match parse_json_body(&raw) {
        Ok(body) => body,
        Err(_) => {
            return json_response(
                StatusCode::OK,
                json!({"ok": false, "error": "invalid-json"}),
            );
        }
    };
    let source = if body.get("source").and_then(Value::as_str) == Some("userscript") {
        "userscript"
    } else {
        "dyhub"
    };
    let now = now_ms();
    let (secret, anchor) = {
        let mut runtime = context.runtime.lock().await;
        runtime.mark_danmaku_seen(source, now);
        let settings = runtime.settings();
        (
            js::string(settings.get("dyhubSecret")),
            settings
                .pointer("/anchor/roomId")
                .map(|value| js::string(Some(value)))
                .unwrap_or_default(),
        )
    };
    let signature = headers
        .get("x-dyhub-signature")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    match context
        .parser
        .parse(source, &raw, signature, &secret, &body, now)
    {
        ParseOutcome::BadSignature => json_response(
            StatusCode::OK,
            json!({"ok": false, "error": "bad-signature"}),
        ),
        ParseOutcome::Ignored => {
            context.runtime.lock().await.record_ignored_danmaku();
            json_response(StatusCode::OK, json!({"ok": true, "ignored": true}))
        }
        ParseOutcome::Valid(mut input) => {
            if input
                .room_id
                .as_ref()
                .is_none_or(|value| !js::truthy(Some(value)))
            {
                input.room_id = Some(Value::String(anchor));
            }
            let mut runtime = context.runtime.lock().await;
            match runtime.ingest_danmaku(source, &input, now) {
                Ok(result) => json_response(StatusCode::OK, result),
                Err(error) => internal_error(error),
            }
        }
    }
}

fn normalize_title(value: &str) -> String {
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

async fn library_import(State(context): State<ServerContext>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    let url = js::string(body.get("url"));
    match import_playlist(&url).await {
        Ok(playlist) => {
            let mut existing: std::collections::HashSet<String> = {
                let runtime = context.runtime.lock().await;
                runtime
                    .library()
                    .songs
                    .iter()
                    .map(|song| normalize_title(&song.title))
                    .collect()
            };
            let total = playlist.songs.len();
            let mut added = 0usize;
            let mut skipped = 0usize;
            for (title, artist) in &playlist.songs {
                if zhouzhou_domain::song_title::validate(title).is_err() {
                    skipped += 1;
                    continue;
                }
                let normalized = normalize_title(title);
                if existing.contains(&normalized) {
                    skipped += 1;
                    continue;
                }
                let mut runtime = context.runtime.lock().await;
                let result = runtime.library_op(
                    &json!({
                        "op": "add",
                        "title": title,
                        "tags": [js::slice_utf16(&playlist.name, 12)],
                        "artist": artist
                    }),
                    now_ms(),
                );
                if result.is_ok_and(|response| response.ok) {
                    added += 1;
                    existing.insert(normalized);
                }
            }
            json_response(
                StatusCode::OK,
                json!({
                    "ok": true,
                    "provider": playlist.provider,
                    "name": playlist.name,
                    "total": total,
                    "added": added,
                    "skipped": skipped
                }),
            )
        }
        Err(error) => json_response(
            StatusCode::OK,
            json!({"ok": false, "error": js::slice_utf16(&error, 120)}),
        ),
    }
}

async fn library_get(State(context): State<ServerContext>) -> Response {
    let runtime = context.runtime.lock().await;
    Json(runtime.library().clone()).into_response()
}

async fn library_post(State(context): State<ServerContext>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    let mut runtime = context.runtime.lock().await;
    match runtime.library_op(&body, now_ms()) {
        Ok(response) => json_response(
            if response.ok {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            },
            response.body,
        ),
        Err(error) => internal_error(error),
    }
}

async fn settings_get(State(context): State<ServerContext>) -> Response {
    Json(context.runtime.lock().await.settings().clone()).into_response()
}

async fn settings_defaults(State(context): State<ServerContext>) -> Response {
    Json(context.runtime.lock().await.defaults().clone()).into_response()
}

async fn settings_post(State(context): State<ServerContext>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    let mut runtime = context.runtime.lock().await;
    match runtime.update_settings(body, now_ms()) {
        Ok(settings) => Json(settings).into_response(),
        Err(error) => internal_error(error),
    }
}

async fn window_size(State(context): State<ServerContext>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    let width = body
        .get("w")
        .map(|value| js::number(Some(value)))
        .unwrap_or(0.0);
    let height = body
        .get("h")
        .map(|value| js::number(Some(value)))
        .unwrap_or(0.0);
    if width > 200.0 && height > 200.0 {
        let x = body
            .get("x")
            .map(|value| js::round(js::number(Some(value))))
            .unwrap_or(0.0);
        let y = body
            .get("y")
            .map(|value| js::round(js::number(Some(value))))
            .unwrap_or(0.0);
        let bounds = json!({
            "x": if x.is_finite() && x != 0.0 { x as i64 } else { 0 },
            "y": if y.is_finite() && y != 0.0 { y as i64 } else { 0 },
            "w": js::round(width) as i64,
            "h": js::round(height) as i64
        });
        if let Err(error) = context
            .runtime
            .lock()
            .await
            .update_settings(json!({"windowBounds": bounds}), now_ms())
        {
            return internal_error(error);
        }
    }
    json_response(StatusCode::OK, json!({"ok": true}))
}

async fn window_top(State(context): State<ServerContext>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    let on = js::truthy(body.get("on"));
    match context.host.window_topmost(on) {
        Ok(value) => {
            let mut body = json!({"ok": true, "on": on});
            if let (Some(target), Some(source)) = (body.as_object_mut(), value.as_object()) {
                for (key, value) in source {
                    target.insert(key.clone(), value.clone());
                }
            }
            json_response(StatusCode::OK, body)
        }
        Err(error) => json_response(
            StatusCode::OK,
            json!({"ok": false, "error": js::slice_utf16(&error, 80)}),
        ),
    }
}

async fn layout_bounds(State(context): State<ServerContext>, body: Bytes) -> Response {
    let body = match parse_json_body(&body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    let width = body
        .get("w")
        .map(|value| js::number(Some(value)))
        .unwrap_or(0.0);
    let height = body
        .get("h")
        .map(|value| js::number(Some(value)))
        .unwrap_or(0.0);
    if width > 0.0 && height > 0.0 {
        *context.last_bounds.lock().await = Some(body.clone());
        let mut runtime = context.runtime.lock().await;
        let mut layout = runtime
            .settings()
            .get("layout")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(object) = layout.as_object_mut() {
            object.insert("bounds".to_string(), body);
        }
        if let Err(error) = runtime.update_settings(json!({"layout": layout}), now_ms()) {
            return internal_error(error);
        }
    }
    json_response(StatusCode::OK, json!({"ok": true}))
}

async fn fix_reconnect(State(context): State<ServerContext>) -> Response {
    let _ = context.host.reconnect_dyhub();
    json_response(StatusCode::OK, json!({"ok": true}))
}

async fn obs_sync_bounds(State(context): State<ServerContext>) -> Response {
    let bounds = context.last_bounds.lock().await.clone();
    let Some(bounds) = bounds else {
        return json_response(
            StatusCode::OK,
            json!({"ok": true, "bounds": null, "fit": null}),
        );
    };
    match context.host.obs_sync_bounds(&bounds) {
        Ok(fit) => json_response(
            StatusCode::OK,
            json!({"ok": true, "bounds": bounds, "fit": fit}),
        ),
        Err(error) => json_response(StatusCode::OK, json!({"ok": false, "error": error})),
    }
}

async fn shutdown(State(context): State<ServerContext>) -> Response {
    if let Some(shutdown) = context.shutdown.clone() {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = shutdown.send(());
        });
    }
    json_response(StatusCode::OK, json!({"ok": true, "bye": true}))
}

async fn recap(State(context): State<ServerContext>) -> Response {
    let markdown = context.runtime.lock().await.recap(now_ms());
    (
        [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
        markdown,
    )
        .into_response()
}

async fn statistics(State(context): State<ServerContext>) -> Response {
    let runtime = context.runtime.lock().await;
    match runtime.statistics(now_ms()) {
        Ok(stats) => Json(stats).into_response(),
        Err(error) => internal_error(error),
    }
}

fn session_action_error(message: String) -> Response {
    let status = if message.contains("不存在") {
        StatusCode::NOT_FOUND
    } else if message.contains("不能为空") {
        StatusCode::BAD_REQUEST
    } else if message.contains("不能") || message.contains("没有可恢复") {
        StatusCode::CONFLICT
    } else {
        return internal_error(message);
    };
    json_response(status, json!({"ok": false, "error": message}))
}

async fn sessions_get(State(context): State<ServerContext>) -> Response {
    let runtime = context.runtime.lock().await;
    match runtime.managed_sessions(now_ms()) {
        Ok(sessions) => json_response(
            StatusCode::OK,
            json!({
                "ok": true,
                "currentSessionId": runtime.session_id(),
                "count": sessions.len(),
                "sessions": sessions
            }),
        ),
        Err(error) => internal_error(error),
    }
}

async fn sessions_new(State(context): State<ServerContext>) -> Response {
    let mut runtime = context.runtime.lock().await;
    match runtime.new_session(now_ms()) {
        Ok(session_id) => {
            json_response(StatusCode::OK, json!({"ok": true, "sessionId": session_id}))
        }
        Err(error) => internal_error(error),
    }
}

async fn sessions_restore(
    State(context): State<ServerContext>,
    Path(id): Path<String>,
) -> Response {
    let mut runtime = context.runtime.lock().await;
    match runtime.restore_session_from(&id, now_ms()) {
        Ok(session_id) => json_response(
            StatusCode::OK,
            json!({"ok": true, "sessionId": session_id, "restoredFrom": id}),
        ),
        Err(error) => session_action_error(error),
    }
}

async fn sessions_delete(State(context): State<ServerContext>, Path(id): Path<String>) -> Response {
    let mut runtime = context.runtime.lock().await;
    match runtime.delete_session(&id, now_ms()) {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true, "deleted": id})),
        Err(error) => session_action_error(error),
    }
}

async fn sessions_export(State(context): State<ServerContext>, Path(id): Path<String>) -> Response {
    let runtime = context.runtime.lock().await;
    match runtime.export_session(&id, now_ms()) {
        Ok(export) => {
            let mut response = Json(export).into_response();
            response.headers_mut().insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment; filename=\"zhouzhou-session.json\""),
            );
            response
        }
        Err(error) => session_action_error(error),
    }
}

async fn fallback(uri: Uri) -> Response {
    json_response(
        StatusCode::NOT_FOUND,
        json!({"error": "not-found", "url": uri.path()}),
    )
}
