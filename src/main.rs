mod api;
mod cache;
mod config;
mod dto;
mod immich_client;
mod routes;
mod security;
mod services;
mod state;

use crate::api::get_share_details::ShareDetailsError;
use crate::config::AppConfig;
use crate::state::AppState;
use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
    routing::get,
};
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use tower_http::{
    compression::{CompressionLayer, Predicate},
    services::ServeDir,
    trace::TraceLayer,
};
use tracing::{error, info};

/// Explicit allowlist compression predicate.
///
/// Only compresses text/code/JSON payloads. Explicitly excludes already-compressed
/// or streamed binary formats (`application/zip`, `video/*`, `audio/*`, raster
/// `image/*`, `text/event-stream`), `206 Partial Content`, and any `attachment`
/// download — Brotli/Gzip on `application/zip` or `video/mp4` burns CPU, strips
/// `Content-Length`, and breaks iOS Safari downloads and video seeking.
#[derive(Clone, Copy)]
struct CompressiblePredicate;

impl Predicate for CompressiblePredicate {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool {
        if response.status() == StatusCode::PARTIAL_CONTENT
            || response.headers().contains_key(header::CONTENT_RANGE)
            || response.headers().contains_key(header::CONTENT_ENCODING)
        {
            return false;
        }
        if response
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim_start().to_ascii_lowercase().starts_with("attachment"))
        {
            return false;
        }
        let Some(ct) = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
        else {
            return false;
        };
        let mime = ct.split(';').next().unwrap_or("").trim();
        matches!(
            mime.to_ascii_lowercase().as_str(),
            "text/html"
                | "text/css"
                | "text/plain"
                | "text/javascript"
                | "application/javascript"
                | "application/json"
                | "image/svg+xml"
        )
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// Safely serializes JSON for embedding inside `<script type="application/json">`.
/// Escapes `<`, `>`, `&`, and Unicode line/paragraph separators so `</script>`
/// breakout and HTML-parser quirks are impossible.
fn safe_json_for_script(val: &impl serde::Serialize) -> Option<String> {
    let raw = serde_json::to_string(val).ok()?;
    Some(
        raw.replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('&', "\\u0026")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029"),
    )
}

async fn serve_share_html(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !security::is_safe_param(&key) {
        return (StatusCode::BAD_REQUEST, "Invalid share key").into_response();
    }

    let client_ip = security::extract_client_ip(&headers, peer.ip(), state.config.trust_proxy);
    if let Err(retry_after) = state.probe_limiter.check_blocked(client_ip) {
        return security::rate_limited_response(retry_after, "Too many requests");
    }

    let details_res = api::get_share_details::get_share_details(&state, key.clone(), &headers).await;
    if matches!(
        details_res,
        Err(ShareDetailsError::InvalidKey | ShareDetailsError::NotAccessible)
    ) {
        state.probe_limiter.penalize(client_ip);
    }

    let mut html_content = match state.read_index_html().await {
        Ok(content) => content,
        Err(e) => {
            error!("Failed to read index.html: {e}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to read index.html",
            )
                .into_response();
        }
    };

    if let Ok(details) = details_res {
        if !details.password_required {
            let title = details
                .link
                .description
                .clone()
                .or_else(|| {
                    details
                        .link
                        .album
                        .as_ref()
                        .and_then(|a| a.album_name.clone())
                })
                .unwrap_or_else(|| "Shared Files".to_string());

            let description = details
                .link
                .album
                .as_ref()
                .and_then(|a| a.description.clone())
                .unwrap_or_else(|| {
                    format!(
                        "Shared album containing {} item(s)",
                        details.link.assets.len()
                    )
                });

            let ipp_public_base_url = details
                .ipp_public_base_url
                .trim_end_matches('/')
                .to_string();
            let current_url = format!("{}/share/{}", ipp_public_base_url, details.request_key);

            let cover_asset_id = details
                .link
                .album
                .as_ref()
                .and_then(|a| a.album_thumbnail_asset_id.clone())
                .or_else(|| details.link.assets.first().map(|a| a.id.clone()));

            let cover_image_url = cover_asset_id
                .map(|id| {
                    format!(
                        "{}/share/photo/{}/{}/preview",
                        ipp_public_base_url, details.link.key, id
                    )
                })
                .unwrap_or_default();

            let title = html_escape(&title);
            let description = html_escape(&description);
            let cover_image_url = html_escape(&cover_image_url);
            let current_url = html_escape(&current_url);

            let meta_tags = format!(
                r#"<meta name="description" content="{}" />
<meta property="og:title" content="{}" />
<meta property="og:description" content="{}" />
<meta property="og:image" content="{}" />
<meta property="og:url" content="{}" />
<meta property="og:type" content="website" />
<meta name="twitter:card" content="summary_large_image" />
<meta name="twitter:title" content="{}" />
<meta name="twitter:description" content="{}" />
<meta name="twitter:image" content="{}" />"#,
                description,
                title,
                description,
                cover_image_url,
                current_url,
                title,
                description,
                cover_image_url
            );

            if let (Some(start), Some(end)) =
                (html_content.find("<title>"), html_content.find("</title>"))
            {
                if start < end {
                    html_content
                        .replace_range(start..end + 8, &format!("<title>{}</title>", title));
                }
            }

            if let Some(pos) = html_content.find("</head>") {
                html_content.insert_str(pos, &meta_tags);
            }
        }

        // Embed initial ShareDetails payload so the SPA mounts immediately with zero
        // extra round-trip (works for both unlocked shares and password-required shares).
        // Because `<script type="application/json">` is inert data, it complies with strict
        // `script-src 'self'` CSP without requiring `'unsafe-inline'`.
        if let Some(json_str) = safe_json_for_script(&details) {
            let bootstrap_tag = format!(
                "<script id=\"__IPP_DATA__\" type=\"application/json\">{}</script>",
                json_str
            );
            if let Some(pos) = html_content.find("</head>") {
                html_content.insert_str(pos, &bootstrap_tag);
            }
        }
    }

    let mut resp = Html(html_content).into_response();
    security::insert_private_no_store(resp.headers_mut());
    resp
}

async fn serve_index(State(state): State<Arc<AppState>>) -> Response {
    match state.read_index_html().await {
        Ok(content) => {
            let mut resp = Html(content).into_response();
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-cache"),
            );
            resp
        }
        Err(e) => {
            error!("Failed to read index.html: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to read index.html",
            )
                .into_response()
        }
    }
}

/// Applies security headers globally and immutable caching on Vite's content-hashed `/assets/*`.
async fn security_and_cache_headers(req: Request, next: Next) -> Response {
    let is_hashed_asset = req.uri().path().starts_with("/assets/");
    let mut response = next.run(req).await;

    static CSP_HEADER: OnceLock<HeaderValue> = OnceLock::new();
    let csp_value = CSP_HEADER.get_or_init(|| {
        let connect_src = if cfg!(debug_assertions) {
            "'self' ws://127.0.0.1:5173"
        } else {
            "'self'"
        };

        let csp = format!(
            "default-src 'none'; \
             script-src 'self'; \
             worker-src 'self' blob:; \
             style-src 'self' 'unsafe-inline'; \
             img-src 'self' data:; \
             media-src 'self'; \
             font-src 'self' data:; \
             connect-src {connect_src}; \
             frame-ancestors 'none'; \
             base-uri 'self'; \
             form-action 'self'"
        );
        HeaderValue::from_str(&csp).unwrap()
    });

    let is_success = response.status().is_success();
    let headers = response.headers_mut();
    if is_hashed_asset && is_success && !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }

    if !headers.contains_key(header::CONTENT_SECURITY_POLICY) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp_value.clone());
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    response
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    info!("Shutdown signal received, draining connections...");
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let config = AppConfig::from_env();
    let bind_addr = config.bind_addr;
    let site_root = config.site_root.clone();
    let state = AppState::new(config);

    let app = Router::new()
        .merge(routes::api_and_proxy_routes(&state))
        .route("/share/{key}", get(serve_share_html))
        .route("/s/{key}", get(serve_share_html))
        .fallback_service(
            ServeDir::new(&site_root).fallback(get(serve_index).with_state(state.clone())),
        )
        // Strict default body cap for all non-upload/non-download-POST routes.
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(CompressionLayer::new().compress_when(CompressiblePredicate))
        .layer(TraceLayer::new_for_http())
        .layer(axum::middleware::from_fn(security_and_cache_headers))
        .with_state(state);

    info!("Listening on http://{bind_addr}");
    let listener = tokio::net::TcpListener::bind(&bind_addr).await.unwrap();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Response as HttpResponse;

    fn resp(status: StatusCode, ct: &str, disp: Option<&str>) -> HttpResponse<axum::body::Body> {
        let mut b = HttpResponse::builder()
            .status(status)
            .header(header::CONTENT_TYPE, ct);
        if let Some(d) = disp {
            b = b.header(header::CONTENT_DISPOSITION, d);
        }
        b.body(axum::body::Body::empty()).unwrap()
    }

    #[test]
    fn test_compressible_predicate_allowlist() {
        let p = CompressiblePredicate;
        assert!(p.should_compress(&resp(StatusCode::OK, "application/json", None)));
        assert!(p.should_compress(&resp(StatusCode::OK, "text/html; charset=utf-8", None)));
        assert!(p.should_compress(&resp(StatusCode::OK, "text/javascript", None)));
        assert!(p.should_compress(&resp(StatusCode::OK, "text/css", None)));

        // Never compress ZIP archives, video streams, images, SSE, 206, or attachments.
        assert!(!p.should_compress(&resp(
            StatusCode::OK,
            "application/zip",
            Some("attachment; filename=\"a.zip\"")
        )));
        assert!(!p.should_compress(&resp(StatusCode::OK, "application/zip", None)));
        assert!(!p.should_compress(&resp(StatusCode::OK, "video/mp4", None)));
        assert!(!p.should_compress(&resp(StatusCode::PARTIAL_CONTENT, "video/mp4", None)));
        assert!(!p.should_compress(&resp(StatusCode::OK, "image/jpeg", None)));
        assert!(!p.should_compress(&resp(StatusCode::OK, "text/event-stream", None)));
        assert!(!p.should_compress(&resp(
            StatusCode::OK,
            "text/plain",
            Some("attachment; filename=\"note.txt\"")
        )));
    }
}
