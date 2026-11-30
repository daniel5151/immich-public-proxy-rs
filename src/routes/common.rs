use crate::cache::UploadLinkMeta;
use crate::immich_client::client::ImmichClient;
use crate::immich_client::model::SharedLink;
use crate::security::is_valid_share_token;
use crate::state::AppState;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use tracing::{error, warn};

/// Builds a GET request to Immich carrying the validated share token cookie,
/// optional `Range`, and optional conditional-GET headers (`If-None-Match` / `If-Modified-Since`).
pub fn shared_get_request(
    client: &ImmichClient,
    url: &str,
    share_token: Option<&str>,
    incoming_headers: &HeaderMap,
) -> reqwest::RequestBuilder {
    let mut req = client.http_client.get(url);
    if let Some(token) = share_token.filter(|t| is_valid_share_token(t)) {
        req = req.header("cookie", format!("immich_shared_link_token={}", token));
    }
    for hdr in [
        header::RANGE,
        header::IF_NONE_MATCH,
        header::IF_MODIFIED_SINCE,
    ] {
        if let Some(val) = incoming_headers.get(&hdr) {
            req = req.header(hdr, val.clone());
        }
    }
    req
}

pub async fn fetch_shared_link_for_proxy(
    client: &ImmichClient,
    key: &str,
    share_token: Option<&str>,
    context: &str,
) -> Result<SharedLink, StatusCode> {
    match client.fetch_share_me(key, share_token).await {
        Ok((status, text)) if status.is_success() => {
            serde_json::from_str::<SharedLink>(&text).map_err(|e| {
                error!("{context}: failed to parse share link response for key {key:?}: {e}");
                StatusCode::INTERNAL_SERVER_ERROR
            })
        }
        Ok((status, text)) => {
            warn!("{context}: share link request failed for key {key:?}: {status} — {text}");
            Err(StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        }
        Err(e) => {
            error!("{context}: upstream request failed for key {key:?}: {e}");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

pub async fn resolve_canonical_share_key(
    state: &AppState,
    key: &str,
    share_token: Option<&str>,
    context: &str,
) -> Option<String> {
    if let Some(cached) = state.slug_key_cache.get(key) {
        return Some(cached);
    }
    let canonical = fetch_shared_link_for_proxy(&state.immich, key, share_token, context)
        .await
        .ok()
        .map(|link| link.key)?;
    if canonical != key {
        state.slug_key_cache.insert(key.to_string(), canonical.clone());
    }
    Some(canonical)
}

/// On a 401 from an asset endpoint accessed via slug, resolve the canonical share
/// key (using `slug_key_cache`) and retry once with it.
pub async fn retry_with_canonical_key(
    state: &AppState,
    original_res: reqwest::Response,
    key: &str,
    share_token: Option<&str>,
    subpath: &str,
    extra_params: &[(&str, &str)],
    incoming_headers: &HeaderMap,
    context: &str,
) -> Result<reqwest::Response, StatusCode> {
    if original_res.status() != StatusCode::UNAUTHORIZED {
        return Ok(original_res);
    }
    if let Some(canonical_key) =
        resolve_canonical_share_key(state, key, share_token, context).await
    {
        if canonical_key != key {
            let mut retry_params: Vec<(&str, &str)> = vec![("key", canonical_key.as_str())];
            retry_params.extend_from_slice(extra_params);
            let retry_url = state.immich.build_url(subpath, &retry_params);
            match shared_get_request(&state.immich, &retry_url, share_token, incoming_headers)
                .send()
                .await
            {
                Ok(res) => return Ok(res),
                Err(e) => {
                    error!("{context}: canonical-key retry failed: {e}");
                    return Err(StatusCode::INTERNAL_SERVER_ERROR);
                }
            }
        }
    }
    Ok(original_res)
}

/// Validates that `key` is an upload-enabled album share, reusing the short-TTL
/// permission cache so status/finish calls avoid hitting Immich repeatedly.
pub async fn validate_upload_link(
    state: &AppState,
    key: &str,
    share_token: Option<&str>,
) -> Result<UploadLinkMeta, StatusCode> {
    if let Some(meta) = state.status_link_cache.get(key, share_token) {
        return Ok(meta);
    }

    let share_link =
        fetch_shared_link_for_proxy(&state.immich, key, share_token, "status").await?;
    let is_password_protected = share_link.password.is_some();

    let meta = UploadLinkMeta {
        canonical_key: share_link.key,
        is_album: share_link.r#type.as_deref() == Some("ALBUM"),
        allow_upload: share_link.allow_upload.unwrap_or(false),
        allow_download: share_link.allow_download.unwrap_or(false),
    };

    if meta.is_album && meta.allow_upload {
        let cache_token = if is_password_protected {
            share_token
        } else {
            None
        };
        state.status_link_cache.put(key, cache_token, meta.clone());
    }
    Ok(meta)
}

/// Ensures `Cache-Control` for authenticated share responses cannot be stored in shared caches.
pub fn private_cache_control(existing: Option<&HeaderValue>) -> HeaderValue {
    if let Some(val) = existing.and_then(|v| v.to_str().ok()) {
        let directives: Vec<&str> = val
            .split(',')
            .map(str::trim)
            .filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case("public"))
            .collect();
        let has_private = directives
            .iter()
            .any(|d| d.eq_ignore_ascii_case("private") || d.eq_ignore_ascii_case("no-store"));
        let mut out = String::new();
        if !has_private {
            out.push_str("private");
            if !directives.is_empty() {
                out.push_str(", ");
            }
        }
        out.push_str(&directives.join(", "));
        if let Ok(hv) = HeaderValue::from_str(&out) {
            return hv;
        }
    }
    HeaderValue::from_static("private, no-store")
}
