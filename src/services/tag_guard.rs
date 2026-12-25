use crate::immich_client::client::{ImmichClient, METADATA_TIMEOUT};
use crate::immich_client::model::{Asset, Tag};
use crate::state::AppState;
use std::time::Duration;
use tracing::{debug, info, warn};

/// Returns the ID of the `SharedBy/{uploader_name}` tag, creating it and its parent
/// as needed. The upsert is atomic, so concurrent uploads are safe. The ID is not
/// cached because Immich periodically deletes empty tags.
async fn upsert_shared_by_tag(client: &ImmichClient, uploader_name: &str) -> Result<String, String> {
    let upload_key = client.upload_api_key.as_ref().ok_or("no upload API key")?;
    let res = client
        .put_with_key(
            "/tags",
            upload_key,
            &serde_json::json!({ "tags": [format!("SharedBy/{uploader_name}")] }),
        )
        .await
        .ok_or("request failed")?;
    if !res.status().is_success() {
        return Err(format!("status {}", res.status()));
    }
    let tags = res.json::<Vec<Tag>>().await.map_err(|e| e.to_string())?;
    tags.into_iter()
        .next()
        .map(|t| t.id)
        .ok_or_else(|| "empty response".to_string())
}

/// Links `tag_id` to the asset, returning how many assets were newly tagged
/// (0 means it already was). Safe to repeat.
async fn link_tag(client: &ImmichClient, asset_id: &str, tag_id: &str) -> Result<u64, String> {
    #[derive(serde::Deserialize)]
    struct BulkTagResponse {
        count: u64,
    }

    let upload_key = client.upload_api_key.as_ref().ok_or("no upload API key")?;
    let res = client
        .put_with_key(
            "/tags/assets",
            upload_key,
            &serde_json::json!({ "tagIds": [tag_id], "assetIds": [asset_id] }),
        )
        .await
        .ok_or("request failed")?;
    if !res.status().is_success() {
        return Err(format!("status {}", res.status()));
    }
    res.json::<BulkTagResponse>()
        .await
        .map(|r| r.count)
        .map_err(|e| e.to_string())
}

/// Restores an uploaded asset if trashed, applies `SharedBy/{uploader_name}`,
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

        // Step 2: Apply the `SharedBy/{uploader_name}` tag.
        if trash_checked && !tagged {
            let linked = match upsert_shared_by_tag(&state.immich, uploader_name).await {
                Ok(tag_id) => {
                    // The tag may be new, and a stale list would misattribute this upload.
                    state.tags_cache.remove("upload");
                    link_tag(&state.immich, asset_id, &tag_id).await
                }
                Err(e) => Err(format!("tag upsert: {e}")),
            };
            match linked {
                Ok(_) => tagged = true,
                Err(e) => {
                    warn!("upload: tagging failed for asset {asset_id} (uploader {uploader_name:?}): {e} (attempt {attempt})");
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

/// Deferred tag guard: re-applies `SharedBy/{uploader_name}` if Immich wipes it.
///
/// A metadata-extraction job that read the file before our tag landed can finish
/// after Immich's `SidecarWrite` job has unlocked the asset's `tags`, and then
/// overwrites them with the file's own (usually empty) keywords. Tags applied
/// outside that window are safe.
///
/// Each tick re-issues the link: a count of 0 means the tag survived (two in a row
/// ends the guard), while anything else means it was wiped and has been restored.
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

    let tag_id = {
        let _permit = state.tag_guard_semaphore.acquire().await.ok();
        upsert_shared_by_tag(&state.immich, uploader_name).await
    };
    let tag_id = match tag_id {
        Ok(id) => id,
        Err(e) => {
            warn!("guard: asset {asset_id} could not resolve tag for uploader {uploader_name:?}: {e}; skipping guard");
            return;
        }
    };

    let mut consecutive_present = 0u8;

    for delay in &state.config.tag_guard_schedule {
        tokio::time::sleep(Duration::from_secs(*delay)).await;

        let _permit = state.tag_guard_semaphore.acquire().await.ok();
        match link_tag(&state.immich, asset_id, &tag_id).await {
            Ok(0) => {
                consecutive_present += 1;
                if consecutive_present >= 2 {
                    return;
                }
            }
            Ok(_) => {
                consecutive_present = 0;
                state.share_cache.invalidate_keys(request_key, canonical_key);
                warn!(
                    "guard: asset {asset_id} tag {tag_id} (uploader {uploader_name:?}) was MISSING — re-applied (metadata-extraction wipe)"
                );
            }
            Err(e) => {
                consecutive_present = 0;
                warn!("guard: asset {asset_id} tag {tag_id} re-link failed: {e}");
            }
        }
    }

    if consecutive_present == 0 {
        warn!("guard: asset {asset_id} tag {tag_id} not confirmed stable by end of guard schedule");
    } else {
        debug!("guard: asset {asset_id} tag {tag_id} present at end of guard schedule");
    }
}
