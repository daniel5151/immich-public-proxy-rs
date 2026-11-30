use crate::config::AppConfig;
use crate::immich_client::model::{Asset, SharedLink, TimeBucket, TimeBucketData, User};
use futures_util::StreamExt;
use parking_lot::RwLock;
use reqwest::{Client, Url};
use std::sync::{Arc, Once, OnceLock};
use std::time::{Duration, Instant};
use tracing::warn;

/// Timeout applied to non-streaming Immich JSON metadata requests so a stalled
/// upstream cannot hold semaphore permits or request tasks open indefinitely.
/// Streaming media, upload, and ZIP download paths intentionally stay untimed.
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub struct ImmichClient {
    pub api_url: String,
    pub http_client: Client,
    pub admin_api_key: Option<String>,
    pub upload_api_key: Option<String>,
    upload_user_id: Arc<OnceLock<String>>,
    admin_links_cache: Arc<RwLock<Option<(Vec<SharedLink>, Instant)>>>,
}

impl ImmichClient {
    pub fn from_config(config: &AppConfig) -> Self {
        let http_client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("Failed to build HTTP client");

        Self {
            api_url: config.immich_api_url.clone(),
            http_client,
            admin_api_key: config.admin_api_key.clone(),
            upload_api_key: config.upload_api_key.clone(),
            upload_user_id: Arc::new(OnceLock::new()),
            admin_links_cache: Arc::new(RwLock::new(None)),
        }
    }

    /// Fetches the user ID associated with the upload API key, caching the result.
    pub async fn get_upload_user_id(&self) -> Option<String> {
        if let Some(cached) = self.upload_user_id.get() {
            return Some(cached.clone());
        }

        let upload_key = self.upload_api_key.as_ref()?;
        let url = self.build_url("/users/me", &[]);
        let res = self
            .http_client
            .get(&url)
            .timeout(METADATA_TIMEOUT)
            .header("x-api-key", upload_key)
            .send()
            .await
            .ok()?;

        if res.status().is_success() {
            if let Ok(user) = res.json::<User>().await {
                let user_id = user.id;
                let _ = self.upload_user_id.set(user_id.clone());
                return Some(user_id);
            }
        }

        None
    }

    pub fn build_url(&self, path: &str, params: &[(&str, &str)]) -> String {
        let url = format!("{}{}", self.api_url, path);
        let mut u = Url::parse(&url).expect("validated IMMICH_URL + subpath must form a valid URL");
        if !params.is_empty() {
            u.query_pairs_mut()
                .extend_pairs(params.iter().filter(|(_, v)| !v.is_empty()));
        }
        u.to_string()
    }

    pub async fn get_with_key(&self, path: &str, key: &str) -> Option<reqwest::Response> {
        let url = self.build_url(path, &[]);
        self.http_client
            .get(&url)
            .timeout(METADATA_TIMEOUT)
            .header("x-api-key", key)
            .send()
            .await
            .ok()
    }

    pub async fn post_with_key(
        &self,
        path: &str,
        key: &str,
        body: &impl serde::Serialize,
    ) -> Option<reqwest::Response> {
        let url = self.build_url(path, &[]);
        self.http_client
            .post(&url)
            .timeout(METADATA_TIMEOUT)
            .header("x-api-key", key)
            .json(body)
            .send()
            .await
            .ok()
    }

    pub async fn put_with_key(
        &self,
        path: &str,
        key: &str,
        body: &impl serde::Serialize,
    ) -> Option<reqwest::Response> {
        let url = self.build_url(path, &[]);
        self.http_client
            .put(&url)
            .timeout(METADATA_TIMEOUT)
            .header("x-api-key", key)
            .json(body)
            .send()
            .await
            .ok()
    }

    pub async fn admin_get(&self, path: &str) -> Option<reqwest::Response> {
        let admin_key = self.admin_api_key.as_ref()?;
        self.get_with_key(path, admin_key).await
    }

    pub async fn admin_put(
        &self,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Option<reqwest::Response> {
        let admin_key = self.admin_api_key.as_ref()?;
        self.put_with_key(path, admin_key, body).await
    }

    /// Queries the admin `/shared-links` endpoint to find a link by its key or slug,
    /// caching the link list briefly (15s) to prevent duplicate/amplified admin calls.
    pub async fn get_admin_shared_link(
        &self,
        key_or_slug: &str,
    ) -> Result<Option<SharedLink>, reqwest::Error> {
        const ADMIN_LINKS_TTL: Duration = Duration::from_secs(15);

        if self.admin_api_key.is_none() {
            return Ok(None);
        }

        {
            let guard = self.admin_links_cache.read();
            if let Some((ref links, ts)) = *guard {
                if ts.elapsed() < ADMIN_LINKS_TTL {
                    return Ok(links
                        .iter()
                        .find(|link| {
                            link.key == key_or_slug || link.slug.as_deref() == Some(key_or_slug)
                        })
                        .cloned());
                }
            }
        }

        let Some(res) = self.admin_get("/shared-links").await else {
            return Ok(None);
        };

        let res = res.error_for_status().map_err(|e| {
            static WARN_ONCE: Once = Once::new();
            WARN_ONCE.call_once(|| {
                warn!("Admin API /shared-links failed: {e} — slug and password detection will use fallback heuristics");
            });
            e
        })?;

        let links: Vec<SharedLink> = match res.json().await {
            Ok(l) => l,
            Err(_) => return Ok(None),
        };

        let found = links
            .iter()
            .find(|link| link.key == key_or_slug || link.slug.as_deref() == Some(key_or_slug))
            .cloned();

        {
            let mut guard = self.admin_links_cache.write();
            *guard = Some((links, Instant::now()));
        }

        Ok(found)
    }

    /// Fetches `/shared-links/me`, trying as `key` first and falling back to `slug` on 401.
    pub async fn fetch_share_me(
        &self,
        key_or_slug: &str,
        share_token: Option<&str>,
    ) -> Result<(reqwest::StatusCode, String), reqwest::Error> {
        let valid_token = share_token.filter(|t| crate::security::is_valid_share_token(t));
        let url = self.build_url("/shared-links/me", &[("key", key_or_slug)]);
        let mut req = self.http_client.get(&url).timeout(METADATA_TIMEOUT);
        if let Some(token) = valid_token {
            req = req.header("cookie", format!("immich_shared_link_token={}", token));
        }
        let res = req.send().await?;
        let status = res.status();
        let text = res.text().await.unwrap_or_default();

        if status == 401 {
            let is_slug = match self.get_admin_shared_link(key_or_slug).await {
                Ok(Some(link)) => link.slug.as_deref() == Some(key_or_slug),
                _ => text.contains("Invalid share key"),
            };

            if is_slug {
                let slug_url = self.build_url("/shared-links/me", &[("slug", key_or_slug)]);
                let mut slug_req = self.http_client.get(&slug_url).timeout(METADATA_TIMEOUT);
                if let Some(token) = valid_token {
                    slug_req =
                        slug_req.header("cookie", format!("immich_shared_link_token={}", token));
                }
                if let Ok(r) = slug_req.send().await {
                    return Ok((r.status(), r.text().await.unwrap_or_default()));
                }
            }
        }

        Ok((status, text))
    }

    /// Fetches all assets for a shared album using the Immich v3 timeline bucket API.
    pub async fn fetch_album_assets(
        &self,
        album_id: &str,
        key: &str,
        share_token: Option<&str>,
    ) -> Result<Vec<Asset>, String> {
        let valid_token = share_token.filter(|t| crate::security::is_valid_share_token(t));

        let buckets_url =
            self.build_url("/timeline/buckets", &[("albumId", album_id), ("key", key)]);
        let mut req = self.http_client.get(&buckets_url).timeout(METADATA_TIMEOUT);
        if let Some(token) = valid_token {
            req = req.header("cookie", format!("immich_shared_link_token={}", token));
        }
        let res = req.send().await.map_err(|e| e.to_string())?;
        let status = res.status();
        if !status.is_success() {
            let text = res.text().await.unwrap_or_default();
            return Err(format!("timeline/buckets failed: {} {}", status, text));
        }
        let buckets: Vec<TimeBucket> = res.json().await.map_err(|e| e.to_string())?;

        let share_token_owned = valid_token.map(String::from);

        let bucket_tasks: Vec<(String, String, Client)> = buckets
            .iter()
            .map(|bucket| {
                let bucket_url = self.build_url(
                    "/timeline/bucket",
                    &[
                        ("albumId", album_id),
                        ("key", key),
                        ("timeBucket", &bucket.time_bucket),
                    ],
                );
                (
                    bucket.time_bucket.clone(),
                    bucket_url,
                    self.http_client.clone(),
                )
            })
            .collect();

        let mut fetches = futures_util::stream::iter(bucket_tasks.into_iter().map(
            |(time_bucket, bucket_url, client)| {
                let token = share_token_owned.clone();

                async move {
                    let mut req = client.get(&bucket_url).timeout(METADATA_TIMEOUT);
                    if let Some(ref t) = token {
                        req = req.header("cookie", format!("immich_shared_link_token={}", t));
                    }
                    match req.send().await {
                        Ok(res) if res.status().is_success() => res
                            .json::<TimeBucketData>()
                            .await
                            .ok()
                            .map(|d| (time_bucket, d)),
                        Ok(res) => {
                            warn!("timeline/bucket failed for {time_bucket}: {}", res.status());
                            None
                        }
                        Err(e) => {
                            warn!("timeline/bucket request error for {time_bucket}: {e}");
                            None
                        }
                    }
                }
            },
        ))
        .buffer_unordered(8);

        let mut bucket_results = Vec::new();
        while let Some(result) = fetches.next().await {
            if let Some(pair) = result {
                bucket_results.push(pair);
            }
        }

        // Sort buckets chronologically (latest first) to preserve timeline order
        bucket_results.sort_by(|a, b| b.0.cmp(&a.0));

        let mut all_assets = Vec::new();
        for (_time_bucket, data) in bucket_results {
            for i in 0..data.id.len() {
                let is_image = data.is_image.get(i).copied().unwrap_or(true);
                let asset = Asset {
                    id: data.id[i].clone(),
                    r#type: if is_image { "IMAGE" } else { "VIDEO" }.to_string(),
                    original_file_name: None,
                    original_mime_type: None,
                    file_created_at: data.file_created_at.get(i).cloned(),
                    owner_id: data.owner_id.get(i).cloned(),
                    is_trashed: Some(false),
                    width: None,
                    height: None,
                    ratio: data.ratio.get(i).copied(),
                    thumbhash: data.thumbhash.get(i).cloned().flatten(),
                    duration_ms: data.duration.get(i).copied().flatten(),
                    exif_info: None,
                    owner: None,
                    tags: None,
                };
                all_assets.push(asset);
            }
        }
        Ok(all_assets)
    }

    /// Authenticates a password-protected shared link via `POST /shared-links/login`.
    pub async fn login_share_link(
        &self,
        key_or_slug: &str,
        password: &str,
    ) -> Result<Option<(String, String)>, reqwest::Error> {
        let url = self.build_url("/shared-links/login", &[("key", key_or_slug)]);
        let body = serde_json::json!({ "password": password });
        let res = self
            .http_client
            .post(&url)
            .timeout(METADATA_TIMEOUT)
            .json(&body)
            .send()
            .await?;

        if !res.status().is_success() {
            let slug_url = self.build_url("/shared-links/login", &[("slug", key_or_slug)]);
            let slug_res = self
                .http_client
                .post(&slug_url)
                .timeout(METADATA_TIMEOUT)
                .json(&body)
                .send()
                .await?;
            if !slug_res.status().is_success() {
                return Ok(None);
            }
            let token = Self::extract_share_token(&slug_res);
            let text = slug_res.text().await.unwrap_or_default();
            return Ok(token.map(|t| (t, text)));
        }

        let token = Self::extract_share_token(&res);
        let text = res.text().await.unwrap_or_default();
        Ok(token.map(|t| (t, text)))
    }

    fn extract_share_token(res: &reqwest::Response) -> Option<String> {
        for val in res.headers().get_all("set-cookie") {
            if let Ok(s) = val.to_str() {
                if let Some(rest) = s.strip_prefix("immich_shared_link_token=") {
                    if let Some(token) = rest.split(';').next() {
                        if crate::security::is_valid_share_token(token) {
                            return Some(token.to_string());
                        }
                    }
                }
            }
        }
        None
    }
}

/// Reads and validates the proxy's own `immich_share_token_{b64_key}` cookie.
pub fn get_cookie_share_token(headers: &axum::http::HeaderMap, key: &str) -> Option<String> {
    use base64::Engine;
    let b64_key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key);
    let prefix = format!("immich_share_token_{}=", b64_key);

    for header_val in headers.get_all(axum::http::header::COOKIE) {
        let Ok(cookie_str) = header_val.to_str() else {
            continue;
        };
        for pair in cookie_str.split(';').map(str::trim) {
            if let Some(encoded) = pair.strip_prefix(&prefix) {
                let Ok(decoded) =
                    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded)
                else {
                    continue;
                };
                let Ok(token) = String::from_utf8(decoded) else {
                    continue;
                };
                if crate::security::is_valid_share_token(&token) {
                    return Some(token);
                }
            }
        }
    }
    None
}
