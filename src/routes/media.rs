use crate::immich_client::client::get_cookie_share_token;
use crate::routes::common::{private_cache_control, retry_with_canonical_key, shared_get_request};
use crate::security::is_safe_param;
use crate::state::AppState;
use axum::{
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use std::sync::Arc;
use tracing::error;

/// Safe inert raster image MIME types allowed to display inline for non-original views.
/// Active document formats (e.g. `image/svg+xml`, `text/html`) are never in this allowlist
/// and are forced to `Content-Disposition: attachment` alongside a sandboxed CSP.
pub(crate) fn is_safe_inline_image_mime(content_type: Option<&str>) -> bool {
    let Some(ct) = content_type else {
        return false;
    };
    let mime = ct.split(';').next().unwrap_or("").trim();
    matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/jpeg"
            | "image/jpg"
            | "image/png"
            | "image/webp"
            | "image/gif"
            | "image/avif"
            | "image/heic"
            | "image/heif"
            | "image/jxl"
    )
}

/// Rewrites a `Content-Disposition` value to force `attachment` while preserving any
/// safe filename parameters from upstream.
pub(crate) fn force_attachment_disposition(existing: Option<&HeaderValue>) -> HeaderValue {
    if let Some(val) = existing.and_then(|v| v.to_str().ok()) {
        let trimmed = val.trim();
        if trimmed.len() >= 10 && trimmed[..10].eq_ignore_ascii_case("attachment") {
            return HeaderValue::from_str(trimmed)
                .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
        }
        if let Some(semi_idx) = trimmed.find(';') {
            let rewritten = format!("attachment{}", &trimmed[semi_idx..]);
            if let Ok(hv) = HeaderValue::from_str(&rewritten) {
                return hv;
            }
        }
    }
    HeaderValue::from_static("attachment")
}

pub async fn proxy_photo(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((key, id, size_str)): Path<(String, String, String)>,
) -> impl IntoResponse {
    if !is_safe_param(&key)
        || !is_safe_param(&id)
        || !matches!(
            size_str.as_str(),
            "thumbnail" | "preview" | "fullsize" | "original"
        )
    {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let share_token = get_cookie_share_token(&headers, &key);
    let effective_key = state.slug_key_cache.get(&key).unwrap_or_else(|| key.clone());

    let mut params: Vec<(&str, &str)> = vec![("key", effective_key.as_str())];
    let mut extra_params: Vec<(&str, &str)> = Vec::new();

    let subpath = if size_str == "original" {
        format!("/assets/{}/original", id)
    } else {
        params.push(("size", size_str.as_str()));
        extra_params.push(("size", size_str.as_str()));
        format!("/assets/{}/thumbnail", id)
    };

    let url = state.immich.build_url(&subpath, &params);

    let mut res = match shared_get_request(&state.immich, &url, share_token.as_deref(), &headers)
        .send()
        .await
    {
        Ok(res) => res,
        Err(e) => {
            error!("proxy_photo: upstream request failed for asset {id:?}: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    res = match retry_with_canonical_key(
        &state,
        res,
        &effective_key,
        share_token.as_deref(),
        &subpath,
        &extra_params,
        &headers,
        "proxy_photo",
    )
    .await
    {
        Ok(res) => res,
        Err(status) => return status.into_response(),
    };

    let upstream_ct = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let is_not_modified = res.status() == StatusCode::NOT_MODIFIED;
    let force_attachment = !is_not_modified
        && (size_str == "original"
            || (res.status().is_success() && !is_safe_inline_image_mime(upstream_ct.as_deref())));

    let mut builder = axum::response::Response::builder().status(res.status());
    for (k, v) in res.headers() {
        if [
            "content-type",
            "content-length",
            "etag",
            "last-modified",
            "accept-ranges",
            "content-range",
        ]
        .contains(&k.as_str())
        {
            builder = builder.header(k.clone(), v.clone());
        }
    }

    if force_attachment {
        let disp = force_attachment_disposition(res.headers().get(header::CONTENT_DISPOSITION));
        builder = builder.header(header::CONTENT_DISPOSITION, disp);
    } else if let Some(disp) = res.headers().get(header::CONTENT_DISPOSITION) {
        builder = builder.header(header::CONTENT_DISPOSITION, disp.clone());
    }

    if share_token.is_some() {
        let cc = private_cache_control(res.headers().get(header::CACHE_CONTROL));
        builder = builder.header(header::CACHE_CONTROL, cc);
    } else if let Some(cc) = res.headers().get(header::CACHE_CONTROL) {
        builder = builder.header(header::CACHE_CONTROL, cc.clone());
    }

    builder = builder
        .header(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; sandbox"),
        )
        .header(header::VARY, HeaderValue::from_static("Cookie"));

    if is_not_modified {
        builder.body(Body::empty()).unwrap()
    } else {
        builder.body(Body::from_stream(res.bytes_stream())).unwrap()
    }
}

pub async fn proxy_video(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((key, id)): Path<(String, String)>,
) -> impl IntoResponse {
    if !is_safe_param(&key) || !is_safe_param(&id) {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let share_token = get_cookie_share_token(&headers, &key);
    let effective_key = state.slug_key_cache.get(&key).unwrap_or_else(|| key.clone());

    let subpath = format!("/assets/{}/video/playback", id);
    let url = state
        .immich
        .build_url(&subpath, &[("key", effective_key.as_str())]);

    let mut res = match shared_get_request(&state.immich, &url, share_token.as_deref(), &headers)
        .send()
        .await
    {
        Ok(res) => res,
        Err(e) => {
            error!("proxy_video: upstream request failed for asset {id:?}: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    res = match retry_with_canonical_key(
        &state,
        res,
        &effective_key,
        share_token.as_deref(),
        &subpath,
        &[],
        &headers,
        "proxy_video",
    )
    .await
    {
        Ok(res) => res,
        Err(status) => return status.into_response(),
    };

    let is_not_modified = res.status() == StatusCode::NOT_MODIFIED;
    let mut builder = axum::response::Response::builder().status(res.status());
    for (k, v) in res.headers() {
        if [
            "content-type",
            "content-length",
            "etag",
            "last-modified",
            "content-range",
            "accept-ranges",
        ]
        .contains(&k.as_str())
        {
            builder = builder.header(k.clone(), v.clone());
        }
    }

    if share_token.is_some() {
        let cc = private_cache_control(res.headers().get(header::CACHE_CONTROL));
        builder = builder.header(header::CACHE_CONTROL, cc);
    } else if let Some(cc) = res.headers().get(header::CACHE_CONTROL) {
        builder = builder.header(header::CACHE_CONTROL, cc.clone());
    }

    builder = builder
        .header(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; sandbox"),
        )
        .header(header::VARY, HeaderValue::from_static("Cookie"));

    if is_not_modified {
        builder.body(Body::empty()).unwrap()
    } else {
        builder.body(Body::from_stream(res.bytes_stream())).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_media_security_header_helpers() {
        assert!(is_safe_inline_image_mime(Some("image/jpeg")));
        assert!(is_safe_inline_image_mime(Some("image/jxl")));
        assert!(is_safe_inline_image_mime(Some("image/webp; charset=utf-8")));
        assert!(!is_safe_inline_image_mime(Some("image/svg+xml")));
        assert!(!is_safe_inline_image_mime(Some("text/html")));
        assert!(!is_safe_inline_image_mime(None));

        let inline = HeaderValue::from_static("inline; filename=\"pic.svg\"");
        assert_eq!(
            force_attachment_disposition(Some(&inline)),
            "attachment; filename=\"pic.svg\""
        );
        assert_eq!(force_attachment_disposition(None), "attachment");

        let pub_cc = HeaderValue::from_static("public, max-age=3600");
        assert_eq!(
            private_cache_control(Some(&pub_cc)),
            "private, max-age=3600"
        );
    }
}
