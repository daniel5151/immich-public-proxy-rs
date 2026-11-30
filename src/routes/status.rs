use crate::dto::{SafeAsset, SseDonePayload};
use crate::immich_client::client::{METADATA_TIMEOUT, get_cookie_share_token};
use crate::immich_client::model::Asset;
use crate::routes::common::validate_upload_link;
use crate::security::{check_csrf, is_safe_param};
use crate::state::{AppState, ProcessedOutcome};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{
        IntoResponse,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures_util::StreamExt;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OwnedSemaphorePermit};
use tracing::{error, warn};

enum UploadedAssetStatus {
    Pending,
    Ready(Box<SafeAsset>),
    Error,
}

/// Checks one uploaded asset:
/// - `None` in `processed_assets` -> still tagging/associating (`Pending`, 0 upstream calls).
/// - `ProcessedOutcome::Failed` -> remove and report `Error` immediately.
/// - `ProcessedOutcome::Ready` -> verify thumbnail exists (`HEAD`), then fetch full `Asset`.
async fn resolve_uploaded_asset(
    state: &AppState,
    canonical_key: &str,
    asset_id: &str,
    allow_download: bool,
) -> UploadedAssetStatus {
    let Some(outcome) = state.processed_assets.lookup(asset_id, canonical_key) else {
        return UploadedAssetStatus::Pending;
    };

    let uploader_name = match outcome {
        ProcessedOutcome::Ready { uploader_name } => uploader_name,
        ProcessedOutcome::Failed => {
            state.processed_assets.remove(asset_id, canonical_key);
            return UploadedAssetStatus::Error;
        }
    };

    let Some(ref upload_key) = state.immich.upload_api_key else {
        return UploadedAssetStatus::Error;
    };

    let get_thumb_url = state.immich.build_url(
        &format!("/assets/{}/thumbnail", asset_id),
        &[("size", "thumbnail")],
    );
    let thumb_res = state
        .immich
        .http_client
        .head(&get_thumb_url)
        .timeout(METADATA_TIMEOUT)
        .header("x-api-key", upload_key)
        .send()
        .await;
    match thumb_res {
        Ok(r) if r.status().is_success() => {}
        _ => return UploadedAssetStatus::Pending,
    }

    let get_asset_url = state.immich.build_url(&format!("/assets/{}", asset_id), &[]);
    let asset_res = state
        .immich
        .http_client
        .get(&get_asset_url)
        .timeout(METADATA_TIMEOUT)
        .header("x-api-key", upload_key)
        .send()
        .await;
    let asset = match asset_res {
        Ok(r) if r.status().is_success() => match r.json::<Asset>().await {
            Ok(a) => a,
            Err(e) => {
                error!("status: failed to parse asset response for {asset_id}: {e}");
                return UploadedAssetStatus::Error;
            }
        },
        Ok(r) => {
            warn!(
                "status: fetch asset {asset_id} returned status {}",
                r.status()
            );
            return UploadedAssetStatus::Error;
        }
        Err(e) => {
            error!("status: fetch asset {asset_id} request failed: {e}");
            return UploadedAssetStatus::Error;
        }
    };

    let mut safe_asset = SafeAsset::from_base(asset);
    safe_asset.uploader_name = Some(uploader_name);
    safe_asset.uploader_is_fallback = false;
    if allow_download {
        safe_asset.download_url = Some(format!(
            "/share/photo/{}/{}/original",
            canonical_key, safe_asset.id
        ));
    }

    state.processed_assets.remove(asset_id, canonical_key);
    UploadedAssetStatus::Ready(Box::new(safe_asset))
}

/// Event-driven, session-scoped SSE upload-status stream:
/// `GET /share/{key}/status/stream?session=TOKEN`
///
/// Protocol:
///   - `ready`   — `SafeAsset` JSON
///   - `errored` — bare asset id string
///   - `done`    — `SseDonePayload` JSON (`{ resolved, pending }`)
pub async fn upload_status_stream_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    if !is_safe_param(&key) {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let Some(session) = params
        .get("session")
        .map(|s| s.trim().to_string())
        .filter(|s| is_safe_param(s))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    if state.immich.upload_api_key.is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }

    let share_token = get_cookie_share_token(&headers, &key);
    let meta = match validate_upload_link(&state, &key, share_token.as_deref()).await {
        Ok(m) => m,
        Err(status) => return status.into_response(),
    };
    if !meta.is_album || !meta.allow_upload {
        return StatusCode::FORBIDDEN.into_response();
    }

    let Ok(sse_permit) = state.sse_semaphore.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };

    let Some(notify) = state
        .upload_sessions
        .get_or_create_notifier(&meta.canonical_key, &session)
    else {
        // Session token is owned by a different share.
        return StatusCode::FORBIDDEN.into_response();
    };

    struct StreamState {
        state: Arc<AppState>,
        canonical_key: String,
        allow_download: bool,
        session: String,
        notify: Arc<Notify>,
        resolved: usize,
        out: VecDeque<Event>,
        start: Instant,
        delay_ms: u64,
        finished: bool,
        first_check: bool,
        _permit: OwnedSemaphorePermit,
    }

    const MIN_DELAY_MS: u64 = 400;
    const MAX_DELAY_MS: u64 = 2000;
    const MAX_WALL_MS: u128 = 120_000;

    let init = StreamState {
        state,
        canonical_key: meta.canonical_key,
        allow_download: meta.allow_download,
        session,
        notify,
        resolved: 0,
        out: VecDeque::new(),
        start: Instant::now(),
        delay_ms: MIN_DELAY_MS,
        finished: false,
        first_check: true,
        _permit: sse_permit,
    };

    let stream = futures_util::stream::unfold(init, move |mut st| async move {
        loop {
            if let Some(ev) = st.out.pop_front() {
                return Some((Ok::<Event, std::convert::Infallible>(ev), st));
            }

            if st.finished {
                st.state
                    .upload_sessions
                    .remove_session(&st.canonical_key, &st.session);
                return None;
            }

            let pending = st
                .state
                .upload_sessions
                .snapshot_pending(&st.canonical_key, &st.session)
                .unwrap_or_default();
            let uploads_finished = st
                .state
                .upload_sessions
                .is_finished(&st.canonical_key, &st.session);
            let timed_out = st.start.elapsed().as_millis() >= MAX_WALL_MS;

            if (pending.is_empty() && uploads_finished) || timed_out {
                if timed_out && !pending.is_empty() {
                    warn!("status stream: timed out for {} asset(s)", pending.len());
                }
                let payload = SseDonePayload {
                    resolved: st.resolved,
                    pending,
                };
                let done = match Event::default().event("done").json_data(&payload) {
                    Ok(ev) => ev,
                    Err(_) => Event::default().event("done").data(""),
                };
                st.finished = true;
                return Some((Ok(done), st));
            }

            // Wait for an event-driven wakeup (upload accepted, tagging finished/failed,
            // or finish beacon) or the short backoff timer (for Immich's async thumbnail generation).
            if !st.first_check || pending.is_empty() {
                let wait_ms = if pending.is_empty() {
                    // Idle waiting for next file or finish beacon; Notify wakes us instantly.
                    5_000
                } else {
                    let cur = st.delay_ms;
                    st.delay_ms = (st.delay_ms * 2).min(MAX_DELAY_MS);
                    cur
                };
                tokio::select! {
                    _ = st.notify.notified() => {
                        st.delay_ms = MIN_DELAY_MS;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
                }
                st.first_check = true;
                continue;
            }
            st.first_check = false;

            // Resolve pending assets concurrently (up to 4 in parallel).
            let state_ref = st.state.clone();
            let canonical_key = st.canonical_key.clone();
            let allow_download = st.allow_download;

            let mut results = futures_util::stream::iter(pending.into_iter().map(|id| {
                let state_ref = state_ref.clone();
                let canonical_key = canonical_key.clone();
                async move {
                    let outcome =
                        resolve_uploaded_asset(&state_ref, &canonical_key, &id, allow_download)
                            .await;
                    (id, outcome)
                }
            }))
            .buffer_unordered(4);

            let mut made_progress = false;
            while let Some((id, outcome)) = results.next().await {
                match outcome {
                    UploadedAssetStatus::Ready(asset) => {
                        match Event::default().event("ready").json_data(&*asset) {
                            Ok(ev) => st.out.push_back(ev),
                            Err(e) => error!("status stream: failed to serialize asset: {e}"),
                        }
                        st.state
                            .upload_sessions
                            .remove_pending(&st.canonical_key, &st.session, &id);
                        st.resolved += 1;
                        made_progress = true;
                    }
                    UploadedAssetStatus::Error => {
                        st.out
                            .push_back(Event::default().event("errored").data(id.clone()));
                        st.state
                            .upload_sessions
                            .remove_pending(&st.canonical_key, &st.session, &id);
                        made_progress = true;
                    }
                    UploadedAssetStatus::Pending => {}
                }
            }

            if made_progress {
                st.delay_ms = MIN_DELAY_MS;
                st.first_check = true;
            }
        }
    });

    let mut resp = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response();
    resp.headers_mut().insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Cookie"));
    resp
}

/// Finish beacon: `POST /share/{key}/upload/finish?session=TOKEN`.
pub async fn mark_upload_session_done_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    if !is_safe_param(&key) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if !check_csrf(&headers, state.config.public_base_url.as_deref()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(tok) = params.get("session").filter(|t| is_safe_param(t)) else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    if state.immich.upload_api_key.is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let share_token = get_cookie_share_token(&headers, &key);
    let meta = match validate_upload_link(&state, &key, share_token.as_deref()).await {
        Ok(m) => m,
        Err(status) => return status.into_response(),
    };
    if !meta.is_album || !meta.allow_upload {
        return StatusCode::FORBIDDEN.into_response();
    }

    state
        .upload_sessions
        .mark_finished(&meta.canonical_key, tok);
    StatusCode::NO_CONTENT.into_response()
}
