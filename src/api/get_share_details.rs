use crate::dto::{ApiError, SafeAsset, SafeSharedLink, ShareDetails};
use crate::immich_client::client::{ImmichClient, get_cookie_share_token};
use crate::immich_client::model::{Asset, MetadataSearchRequest, SearchResponse, SharedLink, Tag, User};
use crate::state::AppState;
use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Once};
use tracing::{debug, error, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareDetailsError {
    BadRequest,
    InvalidKey,
    NotAccessible,
    Internal,
}

/// Fetches (or serves from cache with single-flight coalescing) share details for `key`.
/// Used by both `GET /api/share/{key}` and the SSR HTML handler.
pub async fn get_share_details(
    state: &AppState,
    key: String,
    headers: &HeaderMap,
) -> Result<ShareDetails, ShareDetailsError> {
    if !crate::security::is_safe_param(&key) {
        return Err(ShareDetailsError::BadRequest);
    }

    let ipp_public_base_url =
        crate::security::resolve_public_base_url(headers, &state.config).map_err(|e| {
            warn!("get_share_details: invalid public base URL headers: {e}");
            ShareDetailsError::BadRequest
        })?;

    let share_token = get_cookie_share_token(headers, &key);

    // Fast path: cache hit without acquiring build lock.
    if let Some(mut cached) = state.share_cache.get(&key, share_token.as_deref()) {
        cached.ipp_public_base_url = ipp_public_base_url;
        cached.request_key = key;
        return Ok(cached);
    }

    // Single-flight coalescing: if 10 visitors hit a cold share simultaneously,
    // only one rebuilds from Immich and the rest read the populated cache.
    let build_lock = state.share_cache.build_lock(&key, share_token.as_deref());
    let _build_guard = build_lock.lock().await;

    // Re-check cache after acquiring single-flight lock.
    if let Some(mut cached) = state.share_cache.get(&key, share_token.as_deref()) {
        cached.ipp_public_base_url = ipp_public_base_url;
        cached.request_key = key;
        return Ok(cached);
    }

    // Snapshot cache generation before rebuilding so concurrent mutations reject stale writes.
    let cache_generation = state.share_cache.generation(&key);

    let (status, text) = state
        .immich
        .fetch_share_me(&key, share_token.as_deref())
        .await
        .map_err(|e| {
            error!("fetch_share_me transport error for key {key:?}: {e}");
            ShareDetailsError::Internal
        })?;

    if status == 401 {
        return handle_unauthorized(&state.immich, &key, &text, ipp_public_base_url).await;
    }

    if !status.is_success() {
        error!("fetch_share_me failed for key {key:?}: {status} — {text}");
        return Err(ShareDetailsError::Internal);
    }

    let link: SharedLink = serde_json::from_str(&text).map_err(|e| {
        error!("fetch_share_me JSON parse error for key {key:?}: {e}");
        ShareDetailsError::Internal
    })?;
    let canonical_key = link.key.clone();
    if canonical_key != key {
        state.slug_key_cache.insert(key.clone(), canonical_key.clone());
    }
    let is_password_protected = link.password.is_some();

    let allow_download = link.allow_download.unwrap_or(false);
    let show_metadata = link.show_metadata.unwrap_or(true);
    let mut safe_link = SafeSharedLink::from_base(link.clone(), state.config.has_upload_api_key());

    // Immich v3: SharedLinkResponseDto no longer includes album assets inline.
    if link.r#type.as_deref() == Some("ALBUM") {
        if let Some(ref album) = link.album {
            if safe_link.assets.is_empty() {
                let assets = state
                    .immich
                    .fetch_album_assets(&album.id, &canonical_key, share_token.as_deref())
                    .await
                    .map_err(|e| {
                        error!("Failed to fetch album assets for key {key:?}: {e}");
                        ShareDetailsError::Internal
                    })?;
                safe_link.assets = assets.into_iter().map(SafeAsset::from_base).collect();
            }
            if show_metadata {
                resolve_uploader_names(state, &album.id, &mut safe_link.assets).await;
            }
        }
    } else if show_metadata {
        resolve_owner_fallback(state, &mut safe_link.assets).await;
    }

    // Sort album assets according to album's configured order
    if let Some(ref album) = link.album {
        match album.order.as_deref() {
            Some("asc") => safe_link
                .assets
                .sort_by(|a, b| a.file_created_at.cmp(&b.file_created_at)),
            Some("desc") => safe_link
                .assets
                .sort_by(|a, b| b.file_created_at.cmp(&a.file_created_at)),
            _ => {}
        }
    }

    // Note: we deliberately keep `uploader_name` populated even when uniform;
    // the frontend hides uniform badges (`hasMultipleUploaders`) so that if a
    // second contributor uploads live via SSE, existing photos keep their true
    // attribution instead of turning into "Unknown".

    // Stamp download_url server-side when downloads are allowed
    if allow_download {
        for asset in &mut safe_link.assets {
            asset.download_url = Some(format!(
                "/share/photo/{}/{}/original",
                safe_link.key, asset.id
            ));
        }
    }

    let details = ShareDetails {
        link: safe_link,
        password_required: false,
        ipp_public_base_url,
        request_key: key.clone(),
    };

    let cache_token = if is_password_protected {
        share_token.as_deref()
    } else {
        None
    };
    state
        .share_cache
        .put(&key, cache_token, &details, cache_generation);

    Ok(details)
}

/// Axum JSON API handler: `GET /api/share/{key}`
pub async fn get_share_details_handler(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !crate::security::is_safe_param(&key) {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "Invalid share key".to_string(),
                retry_after: None,
            }),
        )
            .into_response();
    }

    let client_ip = crate::security::extract_client_ip(&headers, peer.ip(), state.config.trust_proxy);
    if let Err(retry_after) = state.probe_limiter.check_blocked(client_ip) {
        return crate::security::rate_limited_response(
            retry_after,
            Json(ApiError {
                error: "Too many requests".to_string(),
                retry_after: Some(retry_after),
            }),
        );
    }

    let mut resp = match get_share_details(&state, key, &headers).await {
        Ok(details) => Json(details).into_response(),
        Err(ShareDetailsError::BadRequest) => (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "Bad request".to_string(),
                retry_after: None,
            }),
        )
            .into_response(),
        Err(ShareDetailsError::InvalidKey) => {
            state.probe_limiter.penalize(client_ip);
            (
                StatusCode::NOT_FOUND,
                Json(ApiError {
                    error: "Invalid share key".to_string(),
                    retry_after: None,
                }),
            )
                .into_response()
        }
        Err(ShareDetailsError::NotAccessible) => {
            state.probe_limiter.penalize(client_ip);
            (
                StatusCode::FORBIDDEN,
                Json(ApiError {
                    error: "Share is not accessible".to_string(),
                    retry_after: None,
                }),
            )
                .into_response()
        }
        Err(ShareDetailsError::Internal) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError {
                error: "Internal server error".to_string(),
                retry_after: None,
            }),
        )
            .into_response(),
    };

    crate::security::insert_private_no_store(resp.headers_mut());
    resp
}

async fn handle_unauthorized(
    client: &ImmichClient,
    key: &str,
    body: &str,
    ipp_public_base_url: String,
) -> Result<ShareDetails, ShareDetailsError> {
    if body.contains("Password required") || body.contains("Invalid password") {
        debug!("Share {key:?} requires a password (per Immich 401 body)");
        return Ok(password_required_response(key, ipp_public_base_url));
    }

    match client.get_admin_shared_link(key).await {
        Ok(Some(link)) if link.password.is_some() => {
            debug!("Share {key:?} requires a password");
            Ok(password_required_response(key, ipp_public_base_url))
        }
        Ok(Some(_)) => {
            warn!("Share {key:?} returned 401 but has no password set — share is not accessible");
            Err(ShareDetailsError::NotAccessible)
        }
        Ok(None) if client.admin_api_key.is_some() => {
            debug!("Share {key:?} not found via admin API — invalid share key");
            Err(ShareDetailsError::InvalidKey)
        }
        _ => {
            debug!("Share {key:?} returned 401 and admin API is unavailable — assuming password required");
            Ok(password_required_response(key, ipp_public_base_url))
        }
    }
}

fn password_required_response(key: &str, ipp_public_base_url: String) -> ShareDetails {
    ShareDetails {
        link: SafeSharedLink {
            key: key.to_string(),
            description: None,
            r#type: None,
            allow_download: None,
            allow_upload: None,
            show_metadata: None,
            assets: vec![],
            album: None,
        },
        password_required: true,
        ipp_public_base_url,
        request_key: key.to_string(),
    }
}

async fn resolve_uploader_names(state: &AppState, album_id: &str, assets: &mut [SafeAsset]) {
    resolve_shared_by_tags(state, album_id, assets).await;
    resolve_owner_fallback(state, assets).await;
}

async fn resolve_shared_by_tags(state: &AppState, album_id: &str, assets: &mut [SafeAsset]) {
    if let Some(ref upload_key) = state.immich.upload_api_key {
        resolve_shared_by_tags_for_key(state, upload_key, "upload", album_id, assets).await;
    }
    if let Some(ref admin_key) = state.immich.admin_api_key {
        if Some(admin_key) != state.immich.upload_api_key.as_ref() {
            resolve_shared_by_tags_for_key(state, admin_key, "admin", album_id, assets).await;
        }
    }
}

async fn fetch_tags_cached(state: &AppState, api_key: &str, cache_label: &str) -> Option<Vec<Tag>> {
    if let Some(cached) = state.tags_cache.get(cache_label) {
        return Some(cached);
    }
    let tags_res = state.immich.get_with_key("/tags", api_key).await?;
    if !tags_res.status().is_success() {
        static WARN_ONCE: Once = Once::new();
        let status = tags_res.status();
        WARN_ONCE.call_once(|| {
            warn!("API /tags failed: {status} — uploader attribution via SharedBy/ tags will be unavailable");
        });
        return None;
    }
    let tags = tags_res.json::<Vec<Tag>>().await.ok()?;
    state.tags_cache.insert(cache_label.to_string(), tags.clone());
    Some(tags)
}

async fn resolve_shared_by_tags_for_key(
    state: &AppState,
    api_key: &str,
    cache_label: &str,
    album_id: &str,
    assets: &mut [SafeAsset],
) {
    let Some(tags) = fetch_tags_cached(state, api_key, cache_label).await else {
        return;
    };

    let Some(parent) = tags
        .iter()
        .find(|t| t.name == "SharedBy" && t.parent_id.is_none())
    else {
        return;
    };

    let child_tags: Vec<(String, String)> = tags
        .iter()
        .filter(|t| t.parent_id.as_ref() == Some(&parent.id))
        .map(|t| (t.id.clone(), t.name.clone()))
        .collect();

    if child_tags.is_empty() {
        return;
    }

    // Run metadata searches concurrently across all SharedBy/* child tags
    // instead of serially, collapsing cold-load N+1 latency.
    let client = state.immich.clone();
    let api_key_owned = api_key.to_string();
    let album_id_owned = album_id.to_string();

    let mut fetches = futures_util::stream::iter(child_tags.into_iter().map(
        |(tag_id, username)| {
            let client = client.clone();
            let api_key = api_key_owned.clone();
            let album_id = album_id_owned.clone();
            async move {
                let mut matched_ids = HashSet::new();
                let mut page = 1u32;

                loop {
                    let search_req = MetadataSearchRequest {
                        album_ids: Some(vec![album_id.clone()]),
                        tag_ids: Some(vec![tag_id.clone()]),
                        page: Some(page),
                    };

                    let Some(search_res) = client
                        .post_with_key("/search/metadata", &api_key, &search_req)
                        .await
                    else {
                        break;
                    };
                    let Ok(search_data) = search_res.json::<SearchResponse>().await else {
                        break;
                    };

                    let has_next = search_data.assets.next_page.is_some();
                    for item in search_data.assets.items {
                        matched_ids.insert(item.id);
                    }

                    if has_next {
                        page += 1;
                    } else {
                        break;
                    }
                }

                (username, matched_ids)
            }
        },
    ))
    .buffer_unordered(8);

    while let Some((username, tagged_ids)) = fetches.next().await {
        if tagged_ids.is_empty() {
            continue;
        }
        for asset in assets.iter_mut() {
            if tagged_ids.contains(&asset.id) {
                asset.uploader_name = Some(username.clone());
            }
        }
    }
}

async fn fetch_users_map_cached(state: &AppState) -> Option<HashMap<String, String>> {
    if let Some(cached) = state.users_cache.get(&()) {
        return Some(cached);
    }
    let res = state.immich.admin_get("/users").await?;
    if !res.status().is_success() {
        static WARN_ONCE: Once = Once::new();
        let status = res.status();
        WARN_ONCE.call_once(|| {
            warn!("Admin API /users failed: {status} — falling back to per-asset owner resolution");
        });
        return None;
    }
    let users = res.json::<Vec<User>>().await.ok()?;
    let map: HashMap<String, String> = users.into_iter().map(|u| (u.id, u.name)).collect();
    state.users_cache.insert((), map.clone());
    Some(map)
}

async fn resolve_owner_fallback(state: &AppState, assets: &mut [SafeAsset]) {
    if !assets.iter().any(|a| a.uploader_name.is_none()) {
        return;
    }

    let users_map = fetch_users_map_cached(state).await;

    let mut missing_indices = Vec::new();
    for (idx, asset) in assets.iter_mut().enumerate() {
        if asset.uploader_name.is_some() {
            continue;
        }
        if let Some(ref map) = users_map {
            if let Some(ref owner_id) = asset.owner_id {
                if let Some(name) = map.get(owner_id) {
                    asset.uploader_name = Some(name.clone());
                    asset.uploader_is_fallback = true;
                    continue;
                }
            }
        }
        missing_indices.push((idx, asset.id.clone()));
    }

    if missing_indices.is_empty() || state.immich.admin_api_key.is_none() {
        return;
    }

    // Fallback: fetch unresolved asset owners concurrently (bounded) instead of serially.
    let client = state.immich.clone();
    let mut fetches = futures_util::stream::iter(missing_indices.into_iter().map(|(idx, id)| {
        let client = client.clone();
        async move {
            let res = client.admin_get(&format!("/assets/{id}")).await?;
            if !res.status().is_success() {
                static WARN_ONCE: Once = Once::new();
                let status = res.status();
                WARN_ONCE.call_once(|| {
                    warn!("Admin API /assets/{{id}} failed: {status} — owner name fallback will be unavailable");
                });
                return None;
            }
            let full_asset = res.json::<Asset>().await.ok()?;
            Some((idx, full_asset.owner.map(|o| o.name)))
        }
    }))
    .buffer_unordered(8);

    while let Some(Some((idx, owner_name))) = fetches.next().await {
        if let Some(name) = owner_name {
            assets[idx].uploader_name = Some(name);
            assets[idx].uploader_is_fallback = true;
        }
    }
}
