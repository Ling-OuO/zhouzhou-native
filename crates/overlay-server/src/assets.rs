use std::borrow::Cow;

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../assets/overlay/"]
struct OverlayAssets;

#[derive(RustEmbed)]
#[folder = "../../assets/lyrics-overlay/"]
struct LyricsOverlayAssets;

#[derive(RustEmbed)]
#[folder = "../../assets/dock/"]
struct DockAssets;

#[derive(RustEmbed)]
#[folder = "../../assets/shared/"]
struct SharedAssets;

#[derive(RustEmbed)]
#[folder = "../../assets/deco/"]
struct DecoAssets;

#[derive(RustEmbed)]
#[folder = "../../assets/bg/"]
struct BgAssets;

#[derive(Clone, Copy)]
pub enum AssetSet {
    Overlay,
    LyricsOverlay,
    Dock,
    Shared,
    Deco,
    Bg,
}

impl AssetSet {
    pub fn get(self, path: &str) -> Option<Cow<'static, [u8]>> {
        match self {
            Self::Overlay => OverlayAssets::get(path).map(|file| file.data),
            Self::LyricsOverlay => LyricsOverlayAssets::get(path).map(|file| file.data),
            Self::Dock => DockAssets::get(path).map(|file| file.data),
            Self::Shared => SharedAssets::get(path).map(|file| file.data),
            Self::Deco => DecoAssets::get(path).map(|file| file.data),
            Self::Bg => BgAssets::get(path).map(|file| file.data),
        }
    }
}

pub fn safe_relative_path(path: &str) -> Option<String> {
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        return Some("index.html".to_string());
    }
    if path.contains('\\') || path.contains('\0') {
        return None;
    }
    let components: Vec<&str> = path.split('/').collect();
    if components
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == ".." || part.contains(':'))
    {
        return None;
    }
    Some(components.join("/"))
}

pub fn content_type(path: &str) -> &'static str {
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match extension.as_str() {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" | "md" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn is_immutable(path: &str) -> bool {
    matches!(
        path.rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "ttf" | "otf" | "woff" | "woff2" | "png" | "webp" | "jpg" | "jpeg"
    )
}

fn fnv_etag(data: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in data {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("\"{:x}-{:x}\"", data.len(), hash)
}

pub fn embedded_response(set: AssetSet, path: &str, headers: &HeaderMap) -> Response {
    let Some(relative) = safe_relative_path(path) else {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    };
    let Some(data) = set.get(&relative) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    build_asset_response(&relative, data.as_ref(), headers, None)
}

pub fn filesystem_response(root: &std::path::Path, path: &str, headers: &HeaderMap) -> Response {
    let Some(relative) = safe_relative_path(path) else {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    };
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let Ok(full_path) = std::fs::canonicalize(canonical_root.join(&relative)) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !full_path.starts_with(&canonical_root) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let Ok(metadata) = std::fs::metadata(&full_path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    if !metadata.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let Ok(data) = std::fs::read(&full_path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    build_asset_response(&relative, &data, headers, Some((metadata.len(), modified)))
}

fn build_asset_response(
    relative: &str,
    data: &[u8],
    headers: &HeaderMap,
    file_meta: Option<(u64, u64)>,
) -> Response {
    let etag = match file_meta {
        Some((size, modified)) => format!("\"{:x}-{:x}\"", size, modified),
        None => fnv_etag(data),
    };
    let immutable = is_immutable(relative);
    let mut response_headers = HeaderMap::new();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type(relative)),
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if immutable {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        }),
    );
    if !immutable {
        response_headers.insert(
            header::ETAG,
            HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"0\"")),
        );
    }
    response_headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    if !immutable
        && headers
            .get(header::IF_NONE_MATCH)
            .and_then(|value| value.to_str().ok())
            == Some(etag.as_str())
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        *response.headers_mut() = response_headers;
        return response;
    }
    let mut response = Response::new(Body::from(data.to_vec()));
    *response.headers_mut() = response_headers;
    response
}
