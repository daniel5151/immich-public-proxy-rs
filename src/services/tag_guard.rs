use crate::immich_client::client::{ImmichClient, METADATA_TIMEOUT};
use crate::immich_client::model::{Asset, Tag};
use crate::state::AppState;
use axum::http::StatusCode;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

const MAX_TAG_CACHE_ENTRIES: usize = 4096;

/// Resolves or creates a tag under the upload service account with per-(parent,name)
/// single-flight locking and authoritative `/tags` recovery reads.
///
/// IMPORTANT: Immich upload tagging is race-prone under concurrent load (bursts from
/// a brand-new uploader trip Immich's `tag_userId_value_uq` unique constraint).
/// Single-flight locking + conflict recovery reads ensure every task resolves the
/// exact authoritative tag ID.
pub async fn get_or_create_tag(
    state: &AppState,
    name: &str,
    parent_id: Option<&str>,
) -> Option<String> {
    let cache_key = match parent_id {
        Some(p_id) => format!("{}:{}", p_id, name),
        None => format!("root:{}", name),
    };

    // Fast path: already cached.
    {
        let read_guard = state.tag_id_cache.read();
        if let Some(id) = read_guard.get(&cache_key) {
            return Some(id.clone());
        }
    }

    // Single-flight lock per (parent, name).
    let key_lock = {
        let mut guard = state.tag_locks.lock();
        if guard.len() >= MAX_TAG_CACHE_ENTRIES && !guard.contains_key(&cache_key) {
            guard.retain(|_, v| Arc::strong_count(v) > 1);
        }
        guard
            .entry(cache_key.clone())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    };
    let _create_guard = key_lock.lock().await;

    // Re-check cache after acquiring single-flight lock.
    {
        let read_guard = state.tag_id_cache.read();
        if let Some(id) = read_guard.get(&cache_key) {
            return Some(id.clone());
        }
    }

    let upload_key = state.immich.upload_api_key.as_ref()?;

    // Step 1: Authoritative listing read.
    if let Some(id) = list_and_cache_tags(state, upload_key, &cache_key).await {
        return Some(id);
    }

    // Step 2: Create the tag.
    let post_url = state.immich.build_url("/tags", &[]);
    let create_body = serde_json::json!({
        "name": name,
        "parentId": parent_id,
    });

    let create_res = state
        .immich
        .http_client
        .post(&post_url)
        .timeout(METADATA_TIMEOUT)
        .header("x-api-key", upload_key)
        .json(&create_body)
        .send()
        .await;

    match create_res {
        Ok(res) if res.status().is_success() || res.status() == StatusCode::CREATED => {
            if let Ok(created_tag) = res.json::<Tag>().await {
                let mut write_guard = state.tag_id_cache.write();
                if write_guard.len() >= MAX_TAG_CACHE_ENTRIES
                    && !write_guard.contains_key(&cache_key)
                {
                    if let Some(evict_key) = write_guard.keys().next().cloned() {
                        write_guard.remove(&evict_key);
                    }
                }
                write_guard.insert(cache_key.clone(), created_tag.id.clone());
                return Some(created_tag.id);
            }
            warn!("upload: tag create for {cache_key:?} returned success but body failed to parse; re-reading /tags");
        }
        Ok(res) => {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            let preview: String = body.chars().take(200).collect();
            warn!(
                "upload: tag create for {cache_key:?} returned status {status} (likely already exists) — recovering via /tags re-read; body: {preview}"
            );
        }
        Err(e) => {
            warn!(
                "upload: tag create request for {cache_key:?} failed at transport level: {e} — recovering via /tags re-read"
            );
        }
    }

    // Step 3: Recovery re-reads to ride out brief read-after-write propagation.
    for attempt in 1..=3 {
        if let Some(id) = list_and_cache_tags(state, upload_key, &cache_key).await {
            return Some(id);
        }
        if attempt < 3 {
            tokio::time::sleep(Duration::from_millis(150 * attempt)).await;
        }
    }

    warn!("upload: FAILED to get-or-create tag {cache_key:?} after create + 3 recovery reads");
    None
}

async fn list_and_cache_tags(
    state: &AppState,
    upload_key: &str,
    cache_key: &str,
) -> Option<String> {
    let get_url = state.immich.build_url("/tags", &[]);
    let res = state
        .immich
        .http_client
        .get(&get_url)
        .timeout(METADATA_TIMEOUT)
        .header("x-api-key", upload_key)
        .send()
        .await
        .ok()?;

    if !res.status().is_success() {
        return None;
    }

    let tags = res.json::<Vec<Tag>>().await.ok()?;

    let mut write_guard = state.tag_id_cache.write();
    if tags.len() >= MAX_TAG_CACHE_ENTRIES || write_guard.len() + tags.len() > MAX_TAG_CACHE_ENTRIES
    {
        write_guard.clear();
    }
    let mut found = None;
    for tag in &tags {
        let key = match &tag.parent_id {
            Some(p_id) => format!("{}:{}", p_id, tag.name),
            None => format!("root:{}", tag.name),
        };
        if key == cache_key {
            found = Some(tag.id.clone());
        }
        if write_guard.len() < MAX_TAG_CACHE_ENTRIES {
            write_guard.insert(key, tag.id.clone());
        }
    }
    found.or_else(|| write_guard.get(cache_key).cloned())
}

/// Tri-state result of reading an asset's tag list back from Immich.
///
/// The deferred guard MUST only re-issue a tag link when `Absent`. An inconclusive
/// read (`Unknown`) must never trigger a blind PUT because racing Immich causes a
/// `tag_asset_pkey` duplicate-key 500.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagState {
    Present,
    Absent,
    Unknown,
}

async fn asset_tag_state(client: &ImmichClient, asset_id: &str, tag_id: &str) -> TagState {
    let Some(upload_key) = client.upload_api_key.as_ref() else {
        return TagState::Unknown;
    };
    let url = client.build_url(&format!("/assets/{}", asset_id), &[]);
    let res = client
        .http_client
        .get(&url)
        .timeout(METADATA_TIMEOUT)
        .header("x-api-key", upload_key)
        .send()
        .await;

    match res {
        Ok(r) if r.status().is_success() => match r.json::<Asset>().await {
            Ok(asset_info) => {
                let has = asset_info
                    .tags
                    .as_ref()
                    .map(|tags| tags.iter().any(|t| t.id == tag_id))
                    .unwrap_or(false);
                if has {
                    TagState::Present
                } else {
                    TagState::Absent
                }
            }
            Err(_) => TagState::Unknown,
        },
        _ => TagState::Unknown,
    }
}

async fn asset_has_tag(client: &ImmichClient, asset_id: &str, tag_id: &str) -> bool {
    asset_tag_state(client, asset_id, tag_id).await == TagState::Present
}

/// Outcome of `PUT /tags/{id}/assets` decoded from the per-asset JSON response body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelinkOutcome {
    Applied,
    AlreadyPresent,
    Failed,
}

async fn relink_tag(client: &ImmichClient, asset_id: &str, tag_id: &str) -> RelinkOutcome {
    let Some(upload_key) = client.upload_api_key.as_ref() else {
        return RelinkOutcome::Failed;
    };
    let tag_url = client.build_url(&format!("/tags/{}/assets", tag_id), &[]);
    let res = client
        .http_client
        .put(&tag_url)
        .timeout(METADATA_TIMEOUT)
        .header("x-api-key", upload_key)
        .json(&serde_json::json!({ "ids": [asset_id] }))
        .send()
        .await;

    match res {
        Ok(r) if r.status().is_success() => match r.json::<serde_json::Value>().await {
            Ok(body) => {
                let entry = body.as_array().and_then(|a| {
                    a.iter()
                        .find(|e| e.get("id").and_then(|v| v.as_str()) == Some(asset_id))
                        .or_else(|| a.first())
                });
                let success = entry
                    .and_then(|e| e.get("success").and_then(|v| v.as_bool()))
                    .unwrap_or(false);
                let err = entry
                    .and_then(|e| e.get("error").and_then(|v| v.as_str()))
                    .unwrap_or("");
                if success {
                    RelinkOutcome::Applied
                } else if err.eq_ignore_ascii_case("duplicate") {
                    RelinkOutcome::AlreadyPresent
                } else {
                    warn!("relink: asset {asset_id} tag {tag_id} PUT 200 but success=false error={err:?}");
                    RelinkOutcome::Failed
                }
            }
            Err(_) => RelinkOutcome::AlreadyPresent,
        },
        Ok(r) => {
            warn!("relink: asset {asset_id} tag {tag_id} PUT returned status {}", r.status());
            RelinkOutcome::Failed
        }
        Err(e) => {
            warn!("relink: asset {asset_id} tag {tag_id} PUT request failed: {e}");
            RelinkOutcome::Failed
        }
    }
}

/// Restores an uploaded asset if trashed, applies and verifies `SharedBy/{uploader_name}`,
/// and adds it to `album_id`. Bounded by `state.upload_semaphore`.
pub async fn tag_and_associate_asset(
    state: &AppState,
    asset_id: &str,
    album_id: &str,
    uploader_name: &str,
) -> bool {
    let _permit = state.upload_semaphore.acquire().await.ok();
    let Some(upload_key) = state.immich.upload_api_key.as_ref() else {
        return false;
    };

    let mut trash_checked = false;
    let mut tagged = false;
    let mut added_to_album = false;

    for attempt in 1..=4 {
        // Step 1: Check trash status and restore if needed (re-uploading a trashed duplicate)
        if !trash_checked {
            let get_asset_url = state.immich.build_url(&format!("/assets/{}", asset_id), &[]);
            let asset_res = state
                .immich
                .http_client
                .get(&get_asset_url)
                .timeout(METADATA_TIMEOUT)
                .header("x-api-key", upload_key)
                .send()
                .await;

            match asset_res {
                Ok(r) if r.status().is_success() => {
                    if let Ok(asset_info) = r.json::<Asset>().await {
                        if asset_info.is_trashed.unwrap_or(false) {
                            info!("upload: asset '{asset_id}' is in trash, attempting restore (attempt {attempt})");
                            let restore_url = state.immich.build_url("/trash/restore/assets", &[]);
                            let restore_res = state
                                .immich
                                .http_client
                                .post(&restore_url)
                                .timeout(METADATA_TIMEOUT)
                                .header("x-api-key", upload_key)
                                .json(&serde_json::json!({ "ids": [asset_id] }))
                                .send()
                                .await;

                            match restore_res {
                                Ok(res) if res.status().is_success() => {
                                    info!("upload: restored asset '{asset_id}' from trash");
                                    trash_checked = true;
                                }
                                Ok(res) => {
                                    warn!(
                                        "upload: failed to restore asset '{asset_id}' from trash: status {} (attempt {attempt})",
                                        res.status()
                                    );
                                }
                                Err(e) => {
                                    warn!(
                                        "upload: failed to send restore request for asset '{asset_id}': {e} (attempt {attempt})"
                                    );
                                }
                            }
                        } else {
                            trash_checked = true;
                        }
                    } else {
                        warn!("upload: failed to parse asset response for '{asset_id}' (attempt {attempt})");
                    }
                }
                Ok(r) => {
                    warn!(
                        "upload: checking asset '{asset_id}' returned status {} (attempt {attempt})",
                        r.status()
                    );
                }
                Err(e) => {
                    warn!("upload: failed to check asset '{asset_id}': {e} (attempt {attempt})");
                }
            }
        }

        // Step 2: Apply and authoritatively verify `SharedBy/{uploader_name}` tag.
        if trash_checked && !tagged {
            let parent_tag_id = get_or_create_tag(state, "SharedBy", None).await;
            let child_tag_id = match &parent_tag_id {
                Some(p) => get_or_create_tag(state, uploader_name, Some(p)).await,
                None => None,
            };

            match (&parent_tag_id, &child_tag_id) {
                (Some(_), Some(child_tag_id)) => {
                    let mut confirmed = false;
                    for link_try in 1..=3 {
                        let tag_url = state
                            .immich
                            .build_url(&format!("/tags/{}/assets", child_tag_id), &[]);
                        let tag_res = state
                            .immich
                            .http_client
                            .put(&tag_url)
                            .timeout(METADATA_TIMEOUT)
                            .header("x-api-key", upload_key)
                            .json(&serde_json::json!({ "ids": [asset_id] }))
                            .send()
                            .await;

                        match tag_res {
                            Ok(res) if res.status().is_success() => {}
                            Ok(res) => {
                                warn!(
                                    "upload: tagging PUT failed for asset {asset_id} with status {} (outer {attempt} link_try {link_try})",
                                    res.status()
                                );
                            }
                            Err(e) => {
                                warn!(
                                    "upload: tagging PUT request failed for asset {asset_id}: {e} (outer {attempt} link_try {link_try})"
                                );
                            }
                        }

                        tokio::time::sleep(Duration::from_millis(300)).await;
                        if asset_has_tag(&state.immich, asset_id, child_tag_id).await {
                            confirmed = true;
                            break;
                        }
                        warn!(
                            "upload: TAG-VERIFY-MISS asset {asset_id} tag {child_tag_id} (uploader {uploader_name:?}) link absent after PUT (outer {attempt} link_try {link_try}) — retrying"
                        );
                        tokio::time::sleep(Duration::from_millis(250 * link_try)).await;
                    }

                    if confirmed {
                        tagged = true;
                    }
                }
                (Some(_), None) => {
                    warn!("upload: could not resolve child tag {uploader_name:?} for asset {asset_id} (attempt {attempt})");
                }
                (None, _) => {
                    warn!("upload: could not resolve parent tag 'SharedBy' for asset {asset_id} (attempt {attempt})");
                }
            }
        }

        // Step 3: Add asset to album.
        if trash_checked && !added_to_album {
            let album_url = state
                .immich
                .build_url(&format!("/albums/{}/assets", album_id), &[]);
            let album_res = state
                .immich
                .http_client
                .put(&album_url)
                .timeout(METADATA_TIMEOUT)
                .header("x-api-key", upload_key)
                .json(&serde_json::json!({ "ids": [asset_id] }))
                .send()
                .await;

            match album_res {
                Ok(res) if res.status().is_success() => {
                    added_to_album = true;
                }
                Ok(res) => {
                    warn!(
                        "upload: failed to add asset {asset_id} to album {album_id}: status {} (attempt {attempt})",
                        res.status()
                    );
                }
                Err(e) => {
                    warn!(
                        "upload: failed to send add-to-album request for asset {asset_id} to album {album_id}: {e} (attempt {attempt})"
                    );
                }
            }
        }

        if trash_checked && tagged && added_to_album {
            break;
        }

        let delay_ms = (250 * attempt as u64).min(2000);
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }

    if !trash_checked || !tagged || !added_to_album {
        warn!(
            "upload: FINISHED asset {asset_id} INCOMPLETE: trash_checked={trash_checked}, tagged={tagged}, added_to_album={added_to_album}"
        );
    } else {
        info!("upload: FINISHED asset {asset_id} ok: tagged + added_to_album");
    }

    trash_checked && tagged && added_to_album
}

/// Deferred tag guard: defends against Immich's async metadata-extraction job calling
/// `replaceAssetTags(id, [])` on keyword-less files (~1s+ after upload) and silently
/// wiping `SharedBy/{uploader_name}`.
pub async fn deferred_tag_guard(
    state: &AppState,
    asset_id: &str,
    uploader_name: &str,
    request_key: &str,
    canonical_key: &str,
) {
    if !state.config.tag_guard_enabled {
        return;
    }

    let schedule = &state.config.tag_guard_schedule;

    let child_tag_id = {
        let _permit = state.tag_guard_semaphore.acquire().await.ok();
        let parent_tag_id = get_or_create_tag(state, "SharedBy", None).await;
        match &parent_tag_id {
            Some(p) => get_or_create_tag(state, uploader_name, Some(p)).await,
            None => None,
        }
    };
    let Some(child_tag_id) = child_tag_id else {
        warn!("guard: asset {asset_id} could not resolve child tag for uploader {uploader_name:?}; skipping guard");
        return;
    };

    let mut consecutive_present = 0u8;
    let mut restored = false;

    for delay in schedule {
        tokio::time::sleep(Duration::from_secs(*delay)).await;

        let _permit = state.tag_guard_semaphore.acquire().await.ok();
        match asset_tag_state(&state.immich, asset_id, &child_tag_id).await {
            TagState::Present => {
                consecutive_present += 1;
                if consecutive_present >= 2 {
                    if restored {
                        state.share_cache.invalidate_keys(request_key, canonical_key);
                        info!("guard: asset {asset_id} tag {child_tag_id} restored and now stable");
                    }
                    return;
                }
                continue;
            }
            TagState::Unknown => {
                consecutive_present = 0;
                debug!("guard: asset {asset_id} tag {child_tag_id} read inconclusive — deferring to next tick");
                continue;
            }
            TagState::Absent => {
                consecutive_present = 0;
                match relink_tag(&state.immich, asset_id, &child_tag_id).await {
                    RelinkOutcome::Applied => {
                        restored = true;
                        warn!(
                            "guard: asset {asset_id} tag {child_tag_id} (uploader {uploader_name:?}) was MISSING — re-applied (metadata-extraction wipe)"
                        );
                    }
                    RelinkOutcome::AlreadyPresent => {
                        consecutive_present = 1;
                        debug!("guard: asset {asset_id} tag {child_tag_id} re-link reported duplicate — link already present");
                    }
                    RelinkOutcome::Failed => {
                        warn!("guard: asset {asset_id} tag {child_tag_id} re-apply failed — will retry next tick");
                    }
                }
            }
        }
    }

    let final_state = {
        let _permit = state.tag_guard_semaphore.acquire().await.ok();
        asset_tag_state(&state.immich, asset_id, &child_tag_id).await
    };
    match final_state {
        TagState::Present => {
            if restored {
                state.share_cache.invalidate_keys(request_key, canonical_key);
            }
            debug!("guard: asset {asset_id} tag {child_tag_id} present at end of guard schedule");
        }
        TagState::Unknown => {
            warn!("guard: asset {asset_id} tag {child_tag_id} final read inconclusive — state unverified");
        }
        TagState::Absent => {
            warn!("guard: asset {asset_id} tag {child_tag_id} STILL MISSING after guard schedule — orphan persists");
        }
    }
}
