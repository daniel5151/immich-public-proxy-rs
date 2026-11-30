use crate::dto::{UnlockRequest, UnlockResponse};
use crate::immich_client::model::SharedLink;
use crate::security::{
    check_csrf, extract_client_ip, insert_private_no_store, is_https_request, is_safe_param,
    is_valid_share_token, rate_limited_response,
};
use crate::state::AppState;
use axum::{
    Json,
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
};
use base64::Engine as _;
use std::net::SocketAddr;
use std::sync::Arc;
use tracing::error;

/// JSON password-unlock endpoint: `POST /api/share/{key}/unlock`.
///
/// Validates CSRF and per-IP rate limits, authenticates against Immich's
/// `POST /shared-links/login`, sets HttpOnly share-token cookies for both the
/// requested identifier (slug) and canonical key, and returns structured JSON
/// so the frontend can display inline errors and rate-limit countdowns.
pub async fn unlock_share_handler(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(payload): Json<UnlockRequest>,
) -> impl IntoResponse {
    if !is_safe_param(&key) {
        return (
            StatusCode::BAD_REQUEST,
            Json(UnlockResponse {
                ok: false,
                error: Some("Invalid share key".to_string()),
                retry_after: None,
            }),
        )
            .into_response();
    }

    if !check_csrf(&headers, state.config.public_base_url.as_deref()) {
        return (
            StatusCode::FORBIDDEN,
            Json(UnlockResponse {
                ok: false,
                error: Some("Forbidden".to_string()),
                retry_after: None,
            }),
        )
            .into_response();
    }

    let client_ip = extract_client_ip(&headers, peer.ip(), state.config.trust_proxy);
    if let Err(retry_after) = state.unlock_limiter.check(client_ip) {
        let mut resp = rate_limited_response(
            retry_after,
            Json(UnlockResponse {
                ok: false,
                error: Some(format!(
                    "Too many attempts. Please wait {}s and try again.",
                    retry_after
                )),
                retry_after: Some(retry_after),
            }),
        );
        insert_private_no_store(resp.headers_mut());
        return resp;
    }

    let login_result = state
        .immich
        .login_share_link(&key, &payload.password)
        .await;

    let mut resp = match login_result {
        Ok(Some((token, text))) if is_valid_share_token(&token) => {
            let b64_key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&key);
            let b64_token =
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token.as_bytes());

            let secure_flag =
                if is_https_request(&headers, state.config.public_base_url.as_deref()) {
                    " Secure;"
                } else {
                    ""
                };

            let mut resp = (
                StatusCode::OK,
                Json(UnlockResponse {
                    ok: true,
                    error: None,
                    retry_after: None,
                }),
            )
                .into_response();

            let cookie1 = format!(
                "immich_share_token_{}={};{} Path=/; HttpOnly; SameSite=Lax",
                b64_key, b64_token, secure_flag
            );
            if let Ok(val) = HeaderValue::from_str(&cookie1) {
                resp.headers_mut().append(header::SET_COOKIE, val);
            }

            if let Ok(link) = serde_json::from_str::<SharedLink>(&text) {
                if link.key != key && is_safe_param(&link.key) {
                    state.slug_key_cache.insert(key.clone(), link.key.clone());
                    let b64_real_key =
                        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&link.key);
                    let cookie2 = format!(
                        "immich_share_token_{}={};{} Path=/; HttpOnly; SameSite=Lax",
                        b64_real_key, b64_token, secure_flag
                    );
                    if let Ok(val) = HeaderValue::from_str(&cookie2) {
                        resp.headers_mut().append(header::SET_COOKIE, val);
                    }
                }
            }
            resp
        }
        Ok(_) => (
            StatusCode::UNAUTHORIZED,
            Json(UnlockResponse {
                ok: false,
                error: Some("Incorrect password. Please try again.".to_string()),
                retry_after: None,
            }),
        )
            .into_response(),
        Err(e) => {
            error!("unlock: login_share_link failed for key {key:?}: {e}");
            (
                StatusCode::BAD_GATEWAY,
                Json(UnlockResponse {
                    ok: false,
                    error: Some("Unable to reach photo server. Please try again.".to_string()),
                    retry_after: None,
                }),
            )
                .into_response()
        }
    };

    insert_private_no_store(resp.headers_mut());
    resp
}
