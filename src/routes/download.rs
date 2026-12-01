use crate::dto::DownloadTicketResponse;
use crate::immich_client::client::get_cookie_share_token;
use crate::routes::common::fetch_shared_link_for_proxy;
use crate::security::{
    check_csrf, insert_private_no_store, is_safe_param, is_valid_share_token, random_hex_128,
};
use crate::state::AppState;
use axum::{
    Json,
    body::Body,
    extract::{Form, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::Arc;
use tracing::{error, info};

const MAX_DOWNLOAD_ASSETS: usize = 5000;

#[derive(Deserialize)]
pub struct DownloadQuery {
    pub asset_ids: Option<String>,
    pub ticket: Option<String>,
}

#[derive(Deserialize)]
pub struct DownloadPostQuery {
    pub ticket: Option<String>,
}

#[derive(Deserialize)]
pub struct DownloadForm {
    pub asset_ids: Option<String>,
}

/// `GET /share/{key}/download` — streams the entire share, a `?asset_ids=...` subset,
/// or a `?ticket=<token>` large selection (minted via `POST /share/{key}/download?ticket=1`)
/// as an uncompressed `application/zip`.
pub async fn download_all_get(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(query): Query<DownloadQuery>,
) -> Response {
    if let Some(ticket) = query.ticket {
        if !is_safe_param(&ticket) {
            return StatusCode::BAD_REQUEST.into_response();
        }
        return download_impl(&state, &headers, key, RequestedAssets::Ticket(ticket)).await;
    }
    let req = match query.asset_ids {
        Some(ids) => RequestedAssets::Csv(ids),
        None => RequestedAssets::All,
    };
    download_impl(&state, &headers, key, req).await
}

/// `POST /share/{key}/download`:
/// - With `?ticket=1`: validates & stores up to 5,000 `asset_ids` in a 60s server-side
///   ticket and returns `{"ticket": "..."}` so browsers (especially iOS Safari) can
///   perform the actual ZIP download via a clean native `GET /share/{key}/download?ticket=...`.
/// - Without `?ticket=1`: streams the ZIP directly in the POST response.
pub async fn download_selection_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(query): Query<DownloadPostQuery>,
    Form(form): Form<DownloadForm>,
) -> Response {
    if !is_safe_param(&key) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if !check_csrf(&headers, state.config.public_base_url.as_deref()) {
        return StatusCode::FORBIDDEN.into_response();
    }

    if query.ticket.as_deref() == Some("1") {
        let Some(ids_str) = form.asset_ids else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let mut seen = HashSet::new();
        let parsed_ids: Vec<String> = ids_str
            .split(',')
            .map(str::trim)
            .filter(|s| is_safe_param(s) && seen.insert(*s))
            .take(MAX_DOWNLOAD_ASSETS)
            .map(str::to_string)
            .collect();
        if parsed_ids.is_empty() {
            return StatusCode::BAD_REQUEST.into_response();
        }

        // Validate auth & download permission before allocating a ticket slot.
        // Fast-path via the token-isolated share_cache avoids an upstream call
        // on warm shares while preventing unauthenticated ticket-cache churn.
        let share_token = get_cookie_share_token(&headers, &key);
        let canonical_key = match state.share_cache.get(&key, share_token.as_deref()) {
            Some(cached) if !cached.password_required => {
                if !cached.link.allow_download.unwrap_or(false) {
                    return StatusCode::FORBIDDEN.into_response();
                }
                cached.link.key
            }
            _ => match fetch_shared_link_for_proxy(
                &state.immich,
                &key,
                share_token.as_deref(),
                "download_ticket",
            )
            .await
            {
                Ok(share) => {
                    if !share.allow_download.unwrap_or(false) {
                        return StatusCode::FORBIDDEN.into_response();
                    }
                    if share.key != key {
                        state.slug_key_cache.insert(key.clone(), share.key.clone());
                    }
                    share.key
                }
                Err(status) => return status.into_response(),
            },
        };

        let token = random_hex_128();
        state
            .download_tickets
            .insert(token.clone(), (canonical_key, parsed_ids));

        let mut resp = (StatusCode::OK, Json(DownloadTicketResponse { ticket: token }))
            .into_response();
        insert_private_no_store(resp.headers_mut());
        return resp;
    }

    let req = match form.asset_ids {
        Some(ids) => RequestedAssets::Csv(ids),
        None => RequestedAssets::All,
    };
    download_impl(&state, &headers, key, req).await
}

enum RequestedAssets {
    All,
    Csv(String),
    Ticket(String),
}

async fn download_impl(
    state: &AppState,
    headers: &HeaderMap,
    key: String,
    requested: RequestedAssets,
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

    let allowed_ids: HashSet<&str> = share_assets.iter().map(|a| a.id.as_str()).collect();

    let asset_ids: Vec<String> = match requested {
        RequestedAssets::All => share_assets
            .iter()
            .take(MAX_DOWNLOAD_ASSETS)
            .map(|a| a.id.clone())
            .collect(),
        RequestedAssets::Csv(ids_str) => {
            let mut seen = HashSet::new();
            ids_str
                .split(',')
                .map(str::trim)
                .filter(|s| is_safe_param(s) && allowed_ids.contains(*s) && seen.insert(*s))
                .take(MAX_DOWNLOAD_ASSETS)
                .map(str::to_string)
                .collect()
        }
        RequestedAssets::Ticket(ticket) => {
            let Some((ticket_key, ticket_ids)) = state.download_tickets.get(&ticket) else {
                return StatusCode::NOT_FOUND.into_response();
            };
            if ticket_key != canonical_key {
                return StatusCode::FORBIDDEN.into_response();
            }
            let mut seen = HashSet::new();
            ticket_ids
                .into_iter()
                .filter(|id| allowed_ids.contains(id.as_str()) && seen.insert(id.clone()))
                .take(MAX_DOWNLOAD_ASSETS)
                .collect()
        }
    };

    if asset_ids.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }

    info!(
        "download: streaming archive for key {key:?} ({} asset(s), filename={filename:?})",
        asset_ids.len()
    );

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
    if let Some(cl) = res.headers().get(header::CONTENT_LENGTH) {
        resp_headers.insert(header::CONTENT_LENGTH, cl.clone());
    }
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
