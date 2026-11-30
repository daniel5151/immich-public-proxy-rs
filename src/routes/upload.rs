use crate::dto::UploadSuccessResponse;
use crate::immich_client::client::get_cookie_share_token;
use crate::routes::common::fetch_shared_link_for_proxy;
use crate::security::{check_csrf, is_safe_param, random_hex_128, validate_uploader_name};
use crate::services::tag_guard::{deferred_tag_guard, tag_and_associate_asset};
use crate::state::{AppState, ProcessedOutcome};
use axum::{
    Json,
    body::Bytes,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{error, info, warn};

const ALLOWED_UPLOAD_FIELDS: &[&str] = &[
    "assetData",
    "deviceAssetId",
    "deviceId",
    "fileCreatedAt",
    "fileModifiedAt",
    "filename",
    "duration",
];
const MAX_UPLOAD_FIELDS: usize = 16;
const MAX_METADATA_FIELD_BYTES: usize = 4096;
const PREBUFFER_BYTES: usize = 64 * 1024;

type MultipartStreamRx = tokio::sync::mpsc::Receiver<Result<Bytes, std::io::Error>>;
type MultipartReadyTx = tokio::sync::oneshot::Sender<Result<MultipartStreamRx, StatusCode>>;

struct MultipartSink {
    ready_tx: Option<MultipartReadyTx>,
    pre_buf: Vec<Bytes>,
    pre_bytes: usize,
    stream_tx: Option<tokio::sync::mpsc::Sender<Result<Bytes, std::io::Error>>>,
}

impl MultipartSink {
    fn new(ready_tx: MultipartReadyTx) -> Self {
        Self {
            ready_tx: Some(ready_tx),
            pre_buf: Vec::new(),
            pre_bytes: 0,
            stream_tx: None,
        }
    }

    async fn promote_to_stream(&mut self) -> bool {
        if self.stream_tx.is_some() {
            return true;
        }
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        if let Some(ready) = self.ready_tx.take() {
            if ready.send(Ok(rx)).is_err() {
                return false;
            }
        }
        for item in self.pre_buf.drain(..) {
            if tx.send(Ok(item)).await.is_err() {
                return false;
            }
        }
        self.stream_tx = Some(tx);
        true
    }

    async fn emit(&mut self, chunk: Bytes) -> bool {
        if let Some(ref tx) = self.stream_tx {
            return tx.send(Ok(chunk)).await.is_ok();
        }
        self.pre_bytes = self.pre_bytes.saturating_add(chunk.len());
        self.pre_buf.push(chunk);
        if self.pre_bytes >= PREBUFFER_BYTES {
            return self.promote_to_stream().await;
        }
        true
    }

    async fn fail(mut self, status: StatusCode, msg: &'static str) -> Result<(), StatusCode> {
        if let Some(ready) = self.ready_tx.take() {
            let _ = ready.send(Err(status));
        } else if let Some(tx) = self.stream_tx.take() {
            let _ = tx.send(Err(std::io::Error::other(msg))).await;
        }
        Err(status)
    }

    async fn finish(mut self) -> Result<(), StatusCode> {
        let _ = self.promote_to_stream().await;
        Ok(())
    }
}

fn sanitize_multipart_header_value(raw: &str) -> String {
    raw.chars()
        .filter(|&c| !c.is_control() && c != '"' && c != '\\')
        .take(255)
        .collect()
}

/// Streams an incoming `axum::extract::Multipart` into a bounded `mpsc` channel
/// re-encoded with `boundary`, enforcing a strict field-name allowlist, per-field
/// metadata size caps, and an overall `max_bytes` payload cap in O(1) memory.
async fn pump_filtered_multipart(
    mut multipart: Multipart,
    boundary: &str,
    max_bytes: usize,
    ready_tx: MultipartReadyTx,
) -> Result<(), StatusCode> {
    let mut sink = MultipartSink::new(ready_tx);
    let mut field_count: usize = 0;
    let mut asset_data_count: usize = 0;
    let mut total_bytes: usize = 0;

    loop {
        let next = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(e) => {
                return sink.fail(e.status(), "malformed multipart body").await;
            }
        };

        field_count += 1;
        if field_count > MAX_UPLOAD_FIELDS {
            return sink
                .fail(StatusCode::BAD_REQUEST, "too many multipart fields")
                .await;
        }

        let Some(field_name) = next.name().map(str::to_string) else {
            return sink
                .fail(StatusCode::BAD_REQUEST, "missing multipart field name")
                .await;
        };

        if !ALLOWED_UPLOAD_FIELDS.contains(&field_name.as_str()) {
            warn!("upload: rejected disallowed multipart field {field_name:?}");
            return sink
                .fail(StatusCode::BAD_REQUEST, "disallowed multipart field")
                .await;
        }

        let is_asset_data = field_name == "assetData";
        if is_asset_data {
            asset_data_count += 1;
            if asset_data_count > 1 {
                return sink
                    .fail(StatusCode::BAD_REQUEST, "duplicate assetData field")
                    .await;
            }
        }

        let mut header_buf = String::with_capacity(192);
        header_buf.push_str("--");
        header_buf.push_str(boundary);
        header_buf.push_str("\r\nContent-Disposition: form-data; name=\"");
        header_buf.push_str(&field_name);
        header_buf.push('"');
        if let Some(fname) = next.file_name() {
            let safe_fname = sanitize_multipart_header_value(fname);
            header_buf.push_str("; filename=\"");
            header_buf.push_str(&safe_fname);
            header_buf.push('"');
        }
        header_buf.push_str("\r\n");
        if let Some(ct) = next.content_type() {
            let safe_ct = sanitize_multipart_header_value(ct);
            if !safe_ct.is_empty() {
                header_buf.push_str("Content-Type: ");
                header_buf.push_str(&safe_ct);
                header_buf.push_str("\r\n");
            }
        }
        header_buf.push_str("\r\n");

        if !sink.emit(Bytes::from(header_buf)).await {
            return Ok(());
        }

        let mut field = next;
        let mut field_bytes: usize = 0;
        loop {
            match field.chunk().await {
                Ok(Some(chunk)) => {
                    field_bytes = field_bytes.saturating_add(chunk.len());
                    total_bytes = total_bytes.saturating_add(chunk.len());

                    if !is_asset_data && field_bytes > MAX_METADATA_FIELD_BYTES {
                        return sink
                            .fail(StatusCode::BAD_REQUEST, "metadata field too large")
                            .await;
                    }
                    if total_bytes > max_bytes {
                        return sink
                            .fail(StatusCode::PAYLOAD_TOO_LARGE, "upload exceeds max size")
                            .await;
                    }

                    if !sink.emit(chunk).await {
                        return Ok(());
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    return sink.fail(e.status(), "multipart chunk read error").await;
                }
            }
        }

        if !sink.emit(Bytes::from_static(b"\r\n")).await {
            return Ok(());
        }
    }

    if asset_data_count == 0 {
        return sink
            .fail(StatusCode::BAD_REQUEST, "missing assetData field")
            .await;
    }

    let closing = format!("--{}--\r\n", boundary);
    let _ = sink.emit(Bytes::from(closing)).await;
    sink.finish().await
}

pub async fn upload_asset_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Query(params): Query<HashMap<String, String>>,
    multipart: Multipart,
) -> impl IntoResponse {
    if !is_safe_param(&key) {
        return StatusCode::BAD_REQUEST.into_response();
    }

    if !check_csrf(&headers, state.config.public_base_url.as_deref()) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let Some(ref upload_api_key) = state.immich.upload_api_key else {
        return StatusCode::FORBIDDEN.into_response();
    };

    let uploader_name = match headers.get("x-uploader-name").and_then(|h| h.to_str().ok()) {
        Some(val) if !val.is_empty() => match urlencoding::decode(val) {
            Ok(decoded) => match validate_uploader_name(&decoded) {
                Some(valid) => valid,
                None => return StatusCode::BAD_REQUEST.into_response(),
            },
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        },
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };

    let share_token = get_cookie_share_token(&headers, &key);

    let share_link =
        match fetch_shared_link_for_proxy(&state.immich, &key, share_token.as_deref(), "upload")
            .await
        {
            Ok(link) => link,
            Err(status) => return status.into_response(),
        };
    let canonical_key = share_link.key.clone();

    if share_link.r#type.as_deref() != Some("ALBUM") || !share_link.allow_upload.unwrap_or(false) {
        return StatusCode::FORBIDDEN.into_response();
    }

    let album_id = match share_link.album.as_ref() {
        Some(album) => album.id.clone(),
        None => return StatusCode::BAD_REQUEST.into_response(),
    };

    let Some(service_account_user_id) = state.immich.get_upload_user_id().await else {
        error!("upload: failed to resolve upload user ID");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let upload_user_is_owner = share_link
        .album
        .as_ref()
        .and_then(|a| a.get_owner())
        .map(|o| o.id == service_account_user_id)
        .unwrap_or(false);

    let is_added = state.added_albums.read().contains(&album_id);
    if !is_added && !upload_user_is_owner {
        let add_users_body = serde_json::json!({
            "albumUsers": [{
                "userId": service_account_user_id,
                "role": "editor"
            }]
        });
        if let Some(res) = state
            .immich
            .admin_put(&format!("/albums/{}/users", album_id), &add_users_body)
            .await
        {
            let status = res.status();
            if status.is_success() || status == StatusCode::CONFLICT {
                // granted or already a member
            } else if status == StatusCode::BAD_REQUEST {
                let body = res.text().await.unwrap_or_default();
                if !body.contains("already") {
                    warn!(
                        "upload: could not grant service account editor on album {album_id} (status {status} — {body}); proceeding"
                    );
                }
            } else {
                warn!("upload: could not grant service account editor on album {album_id}: status {status}");
            }
        } else {
            warn!("upload: failed to send add user request (admin key missing)");
        }
        state.added_albums.write().insert(album_id.clone());
    }

    // Stream-filter the multipart body in O(1) RAM.
    let boundary = format!("ipp-boundary-{}", random_hex_128());
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let boundary_for_pump = boundary.clone();
    let max_bytes = state.config.max_upload_bytes;
    let pump_task = tokio::spawn(async move {
        pump_filtered_multipart(multipart, &boundary_for_pump, max_bytes, ready_tx).await
    });

    let rx = match ready_rx.await {
        Ok(Ok(rx)) => rx,
        Ok(Err(status)) => return status.into_response(),
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    let rx_stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    let reqwest_body = reqwest::Body::wrap_stream(rx_stream);

    let url = state.immich.build_url("/assets", &[]);
    let out_req = state
        .immich
        .http_client
        .post(&url)
        .header("x-api-key", upload_api_key)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={}", boundary),
        )
        .body(reqwest_body);

    let (pump_join, send_res) = tokio::join!(pump_task, out_req.send());

    if let Ok(Err(status)) = pump_join {
        return status.into_response();
    }

    let res = match send_res {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            warn!("upload: upstream rejected asset for key {key:?}: {status} — {body}");
            return status.into_response();
        }
        Err(e) => {
            error!("upload: upstream request failed for key {key:?}: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    #[derive(Deserialize)]
    struct AssetUploadResponse {
        id: String,
        #[serde(default)]
        status: Option<String>,
    }

    let upload_resp: AssetUploadResponse = match res.json().await {
        Ok(v) => v,
        Err(e) => {
            error!("upload: failed to parse upload response for key {key:?}: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let asset_id = upload_resp.id;

    info!(
        "upload: asset {asset_id} accepted (status={:?}, uploader={uploader_name:?}, key={key:?})",
        upload_resp.status
    );

    let session_opt = params
        .get("session")
        .filter(|s| is_safe_param(s))
        .cloned();
    if let Some(ref session) = session_opt {
        state
            .upload_sessions
            .add_pending(&canonical_key, session, &asset_id);
    }

    state.share_cache.invalidate_keys(&key, &canonical_key);

    // Spawn background task to tag and associate the asset, then wake the SSE session immediately.
    let state_clone = state.clone();
    let asset_id_clone = asset_id.clone();
    let uploader_name_clone = uploader_name.clone();
    let request_key_clone = key.clone();
    let canonical_key_clone = canonical_key.clone();

    tokio::spawn(async move {
        let success = tag_and_associate_asset(
            &state_clone,
            &asset_id_clone,
            &album_id,
            &uploader_name_clone,
        )
        .await;

        state_clone
            .share_cache
            .invalidate_keys(&request_key_clone, &canonical_key_clone);

        if success {
            state_clone.processed_assets.record(
                asset_id_clone.clone(),
                canonical_key_clone.clone(),
                ProcessedOutcome::Ready {
                    uploader_name: uploader_name_clone.clone(),
                },
            );
        } else {
            // Record explicit failure so the SSE stream emits `errored` immediately
            // instead of hanging until the 120s wall-clock timeout.
            state_clone.processed_assets.record(
                asset_id_clone.clone(),
                canonical_key_clone.clone(),
                ProcessedOutcome::Failed,
            );
        }

        if let Some(ref sess) = session_opt {
            state_clone
                .upload_sessions
                .notify_session(&canonical_key_clone, sess);
        }

        if success {
            let guard_state = state_clone.clone();
            tokio::spawn(async move {
                deferred_tag_guard(
                    &guard_state,
                    &asset_id_clone,
                    &uploader_name_clone,
                    &request_key_clone,
                    &canonical_key_clone,
                )
                .await;
            });
        }
    });

    (StatusCode::OK, Json(UploadSuccessResponse { id: asset_id })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::FromRequest;
    use axum::http::Request;

    async fn build_multipart(body: Vec<u8>, boundary: &str) -> Multipart {
        let req = Request::builder()
            .method("POST")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={}", boundary),
            )
            .body(Body::from(body))
            .unwrap();
        Multipart::from_request(req, &()).await.unwrap()
    }

    #[tokio::test]
    async fn test_streaming_multipart_filter_allows_valid_fields() {
        let b = "testbound";
        let raw = format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"fileCreatedAt\"\r\n\r\n2026-01-01T00:00:00.000Z\r\n\
             --{b}\r\nContent-Disposition: form-data; name=\"assetData\"; filename=\"photo.jpg\"\r\nContent-Type: image/jpeg\r\n\r\nJPEGDATA\r\n\
             --{b}--\r\n"
        );
        let mp = build_multipart(raw.into_bytes(), b).await;
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let pump = tokio::spawn(async move {
            pump_filtered_multipart(mp, "outbound", 1024, ready_tx).await
        });
        let mut rx = ready_rx.await.unwrap().unwrap();
        let mut out = Vec::new();
        while let Some(item) = rx.recv().await {
            out.extend_from_slice(&item.unwrap());
        }
        assert_eq!(pump.await.unwrap(), Ok(()));
        let forwarded = String::from_utf8(out).unwrap();
        assert!(forwarded.contains("name=\"fileCreatedAt\""));
        assert!(forwarded.contains("name=\"assetData\"; filename=\"photo.jpg\""));
        assert!(forwarded.contains("JPEGDATA"));
        assert!(forwarded.ends_with("--outbound--\r\n"));
    }

    #[tokio::test]
    async fn test_streaming_multipart_filter_rejects_disallowed_field_before_upstream_connect() {
        let b = "testbound";
        let raw = format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"isFavorite\"\r\n\r\ntrue\r\n\
             --{b}\r\nContent-Disposition: form-data; name=\"assetData\"; filename=\"photo.jpg\"\r\n\r\nDATA\r\n\
             --{b}--\r\n"
        );
        let mp = build_multipart(raw.into_bytes(), b).await;
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let pump = tokio::spawn(async move {
            pump_filtered_multipart(mp, "outbound", 1024, ready_tx).await
        });
        let ready_res = ready_rx.await.unwrap();
        assert_eq!(ready_res.unwrap_err(), StatusCode::BAD_REQUEST);
        assert_eq!(pump.await.unwrap(), Err(StatusCode::BAD_REQUEST));
    }

    #[tokio::test]
    async fn test_streaming_multipart_filter_rejects_oversized_upload() {
        let b = "testbound";
        let big = "X".repeat(2048);
        let raw = format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"assetData\"; filename=\"big.bin\"\r\n\r\n{big}\r\n\
             --{b}--\r\n"
        );
        let mp = build_multipart(raw.into_bytes(), b).await;
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let pump = tokio::spawn(async move {
            pump_filtered_multipart(mp, "outbound", 512, ready_tx).await
        });
        if let Ok(Ok(mut rx)) = ready_rx.await {
            while rx.recv().await.is_some() {}
        }
        assert_eq!(pump.await.unwrap(), Err(StatusCode::PAYLOAD_TOO_LARGE));
    }
}
