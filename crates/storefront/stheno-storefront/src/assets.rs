//! Content-hashed, theme-local asset URLs and serving.
use crate::themes::{LoadedTheme, ThemeRegistry};
use axum::{
    body::Body,
    extract::{Path, State},
    http::{
        header::{CACHE_CONTROL, CONTENT_TYPE},
        HeaderName, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};
use std::path::{Component, Path as FilePath, PathBuf};
use std::sync::Arc;
use tokio::fs;

/// Cache policy for content-addressed theme assets.
const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
const SVG_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox";

/// Builds the theme asset endpoint for the loaded theme registry.
pub fn asset_router(registry: Arc<ThemeRegistry>) -> Router {
    Router::new()
        .route("/theme-assets/{theme_id}/{hash}/{*path}", get(serve_asset))
        .with_state(registry)
}

/// Returns the content-hashed URL for a regular, supported theme asset.
pub fn asset_url(theme: &LoadedTheme, path: &str) -> Option<String> {
    content_type(path)?;
    let relative = safe_relative_path(path)?;
    let file_path = resolve_asset_path(theme, &relative)?;
    let bytes = std::fs::read(file_path).ok()?;
    let hash = content_hash(&bytes);
    let encoded_path = encode_path(path);
    Some(format!(
        "/theme-assets/{}/{hash}/{encoded_path}",
        theme.id()
    ))
}

pub(crate) fn preview_asset_url(theme: &LoadedTheme, path: &str) -> Option<String> {
    if path.to_ascii_lowercase().ends_with(".js") {
        return Some("about:blank".to_owned());
    }
    let mime = content_type(path)?.value.split(';').next()?;
    let relative = safe_relative_path(path)?;
    let file = resolve_asset_path(theme, &relative)?;
    if std::fs::metadata(&file).ok()?.len() > 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

async fn serve_asset(
    State(registry): State<Arc<ThemeRegistry>>,
    Path((theme_id, requested_hash, path)): Path<(String, String, String)>,
) -> Response {
    if !valid_hash(&requested_hash) {
        return not_found();
    }
    let Some(content_type) = content_type(&path) else {
        return not_found();
    };
    let Some(relative) = safe_relative_path(&path) else {
        return not_found();
    };
    let Some(theme) = registry.get(&theme_id) else {
        return not_found();
    };
    let Some(file_path) = resolve_asset_path(theme, &relative) else {
        return not_found();
    };
    let bytes = match fs::read(file_path).await {
        Ok(bytes) => bytes,
        Err(_) => return not_found(),
    };
    if content_hash(&bytes) != requested_hash {
        return not_found();
    }

    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(IMMUTABLE_CACHE));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type.value));
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    if content_type.svg {
        headers.insert(
            HeaderName::from_static("content-security-policy"),
            HeaderValue::from_static(SVG_CSP),
        );
    }
    response
}

fn resolve_asset_path(theme: &LoadedTheme, relative: &FilePath) -> Option<PathBuf> {
    let assets_dir = theme.assets_dir()?;
    let resolved = assets_dir.join(relative).canonicalize().ok()?;
    if !resolved.starts_with(assets_dir) || !resolved.is_file() {
        return None;
    }
    Some(resolved)
}

fn safe_relative_path(path: &str) -> Option<PathBuf> {
    if path.is_empty()
        || path.contains("..")
        || path.contains('\\')
        || path.starts_with('/')
        || path
            .split('/')
            .any(|segment| segment.is_empty() || segment == ".")
    {
        return None;
    }
    let mut relative = PathBuf::new();
    for component in FilePath::new(path).components() {
        match component {
            Component::Normal(value) => relative.push(value),
            _ => return None,
        }
    }
    if relative.as_os_str().is_empty() {
        None
    } else {
        Some(relative)
    }
}

fn content_type(path: &str) -> Option<AssetContentType> {
    let extension = FilePath::new(path)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    let (value, svg) = match extension.as_str() {
        "css" => ("text/css; charset=utf-8", false),
        "js" => ("text/javascript; charset=utf-8", false),
        "svg" => ("image/svg+xml", true),
        "png" => ("image/png", false),
        "jpg" | "jpeg" => ("image/jpeg", false),
        "gif" => ("image/gif", false),
        "webp" => ("image/webp", false),
        "avif" => ("image/avif", false),
        "ico" => ("image/x-icon", false),
        _ => return None,
    };
    Some(AssetContentType { value, svg })
}

struct AssetContentType {
    value: &'static str,
    svg: bool,
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 12
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn content_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_segment(segment: &str) -> String {
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}
