//! Embedded production assets (`dashboard/dist`) served directly from the
//! `nexus-daemon` Rust binary via `rust-embed` (zero Node server in production).

use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../../dashboard/dist"]
struct DashboardAssets;

pub async fn serve_dashboard_asset(method: axum::http::Method, uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    // Never fall back to index.html for unknown `/api/*` routes.
    if raw_path == "api" || raw_path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "unknown api route").into_response();
    }
    if method != axum::http::Method::GET && method != axum::http::Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, "method not allowed").into_response();
    }

    let candidate = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if let Some(file) = DashboardAssets::get(candidate) {
        return asset_response(candidate, file.data.into_owned());
    }

    // Never serve index.html for missing static bundles/files (avoids MIME mismatch).
    let last_segment = candidate.rsplit('/').next().unwrap_or(candidate);
    if candidate.starts_with("assets/") || last_segment.contains('.') {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    }

    // SPA client-side route fallback.
    if let Some(index) = DashboardAssets::get("index.html") {
        return asset_response("index.html", index.data.into_owned());
    }

    (
        StatusCode::SERVICE_UNAVAILABLE,
        "X-Ray dashboard assets not built (run `just build-ui`)",
    )
        .into_response()
}

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cache)],
        bytes,
    )
        .into_response()
}
