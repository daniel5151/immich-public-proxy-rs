use crate::immich_client::client::get_cookie_share_token;
use crate::routes::common::fetch_shared_link_for_proxy;
use crate::security::{check_csrf, insert_private_no_store, is_safe_param, is_valid_share_token};
use crate::state::AppState;
use axum::{
    body::Body,
    extract::{Form, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::Arc;
use tracing::error;

#[derive(Deserialize)]
pub struct DownloadQuery {
    pub asset_ids: Option<String>,
}

#[derive(Deserialize)]
pub struct DownloadForm {
    pub asset_ids: Option<String>,
}

/// `GET /share/{key}/download` — streams the entire share (or a small `?asset_ids=...` subset) as a ZIP.
pub async fn download_all_get(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(query): Query<DownloadQuery>,
) -> Response {
    download_impl(&state, &headers, key, query.asset_ids).await
}

/// `POST /share/{key}/download` — streams a selected subset of up to 5,000 assets as a ZIP
/// via form-encoded `asset_ids=id1,id2,...`, avoiding GET URL-length (`414`) limits while
/// letting the browser stream the download natively to disk.
pub async fn download_selection_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Form(form): Form<DownloadForm>,
) -> Response {
    if !check_csrf(&headers, state.config.public_base_url.as_deref()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    download_impl(&state, &headers, key, form.asset_ids).await
}

async fn download_impl(
    state: &AppState,
    headers: &HeaderMap,
    key: String,
    requested_ids: Option<String>,
) -> Response {
    if !is_safe_param(&key) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let share_token = get_cookie_share_token(headers, &key);

    let share =
        match fetch_shared_link_for_proxy(&state.immich, &key, share_token.as_deref(), "download")
            .await
        {
            Ok(share) => share,
            Err(status) => return status.into_response(),
        };
    let canonical_key = share.key.clone();

    if !share.allow_download.unwrap_or(false) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let mut share_assets = share.assets;
    if share_assets.is_empty() {
        if let Some(ref album) = share.album {
            share_assets = match state
                .immich
                .fetch_album_assets(&album.id, &canonical_key, share_token.as_deref())
                .await
            {
                Ok(assets) => assets,
                Err(e) => {
                    error!("download: failed to fetch album assets for {key:?}: {e}");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
        }
    }

    let title = share
        .description
        .clone()
        .or_else(|| share.album.as_ref().and_then(|a| a.album_name.clone()))
        .unwrap_or_else(|| {
            if share.r#type.as_deref() == Some("INDIVIDUAL") {
                share_assets
                    .first()
                    .and_then(|a| a.original_file_name.clone())
                    .unwrap_or_else(|| "shared_assets".to_string())
            } else {
                "shared_assets".to_string()
            }
        });
    let sanitized_title = title.replace(|c: char| !c.is_alphanumeric() && c != '-', "_");
    let filename = format!("{}.zip", sanitized_title);

    const MAX_DOWNLOAD_ASSETS: usize = 5000;
    let allowed_ids: HashSet<&str> = share_assets.iter().map(|a| a.id.as_str()).collect();

    let asset_ids: Vec<String> = if let Some(ids_str) = requested_ids {
        let mut seen = HashSet::new();
        ids_str
            .split(',')
            .map(str::trim)
            .filter(|s| is_safe_param(s) && allowed_ids.contains(*s) && seen.insert(*s))
            .take(MAX_DOWNLOAD_ASSETS)
            .map(str::to_string)
            .collect()
    } else {
        share_assets
            .iter()
            .take(MAX_DOWNLOAD_ASSETS)
            .map(|a| a.id.clone())
            .collect()
    };

    if asset_ids.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }

    let payload = serde_json::json!({ "assetIds": asset_ids });
    let download_url = state
        .immich
        .build_url("/download/archive", &[("key", canonical_key.as_str())]);
    let mut dl_req = state.immich.http_client.post(&download_url).json(&payload);
    if let Some(token) = share_token.as_deref().filter(|t| is_valid_share_token(t)) {
        dl_req = dl_req.header("cookie", format!("immich_shared_link_token={}", token));
    }

    let res = match dl_req.send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            error!(
                "download: archive download failed for key {key:?}: {}",
                r.status()
            );
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        Err(e) => {
            error!("download: upstream archive request failed for key {key:?}: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    let ascii_filename: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded_filename = urlencoding::encode(&filename);
    resp_headers.insert(
        header::CONTENT_DISPOSITION,
        format!(
            "attachment; filename=\"{}\"; filename*=UTF-8''{}",
            ascii_filename, encoded_filename
        )
        .parse()
        .unwrap(),
    );
    insert_private_no_store(&mut resp_headers);

    (resp_headers, Body::from_stream(res.bytes_stream())).into_response()
}
