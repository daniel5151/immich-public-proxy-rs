pub mod auth;
pub mod common;
pub mod download;
pub mod media;
pub mod status;
pub mod upload;

use crate::state::AppState;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    handler::Handler as _,
    http::StatusCode,
    routing::{get, post},
};
use std::sync::Arc;

async fn healthz() -> StatusCode {
    StatusCode::OK
}

pub fn api_and_proxy_routes(state: &AppState) -> Router<Arc<AppState>> {
    // Allow 1 MiB headroom on Axum's upload route limit for multipart framing overhead;
    // the streaming multipart filter enforces `max_upload_bytes` strictly on payload bytes.
    let upload_route_limit = state.config.max_upload_bytes.saturating_add(1024 * 1024);

    // Allow up to 512 KiB for POST /share/{key}/download selection payloads (5,000 UUIDs ≈ 185 KiB).
    let download_post_limit = 512 * 1024;

    Router::new()
        .route("/healthz", get(healthz))
        .route(
            "/api/share/{key}",
            get(crate::api::get_share_details::get_share_details_handler),
        )
        .route("/api/share/{key}/unlock", post(auth::unlock_share_handler))
        .route("/share/photo/{key}/{id}/{size}", get(media::proxy_photo))
        .route("/share/video/{key}/{id}", get(media::proxy_video))
        .route(
            "/share/{key}/download",
            get(download::download_all_get).post(
                download::download_selection_post
                    .layer(DefaultBodyLimit::max(download_post_limit)),
            ),
        )
        .route(
            "/share/{key}/upload",
            post(upload::upload_asset_handler).layer(DefaultBodyLimit::max(upload_route_limit)),
        )
        .route(
            "/share/{key}/upload/finish",
            post(status::mark_upload_session_done_handler),
        )
        .route(
            "/share/{key}/status/stream",
            get(status::upload_status_stream_handler),
        )
}
