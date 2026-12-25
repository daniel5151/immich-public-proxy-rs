use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct SafeAsset {
    pub id: String,
    pub original_file_name: Option<String>,
    pub r#type: String, // "IMAGE" or "VIDEO"
    pub original_mime_type: Option<String>,
    pub file_created_at: Option<String>,
    pub ratio: Option<f32>,
    pub thumbhash: Option<String>,
    /// Video duration in milliseconds (if available).
    #[ts(type = "number | null")]
    pub duration_ms: Option<u64>,
    pub uploader_name: Option<String>,
    #[serde(default)]
    pub uploader_is_fallback: bool,
    #[serde(skip_serializing)]
    #[ts(skip)]
    pub owner_id: Option<String>,
    pub download_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct SafeAlbum {
    pub id: String,
    pub album_name: Option<String>,
    pub description: Option<String>,
    pub order: Option<String>,
    pub album_thumbnail_asset_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct SafeSharedLink {
    pub key: String,
    pub description: Option<String>,
    pub r#type: Option<String>,
    pub allow_download: Option<bool>,
    pub allow_upload: Option<bool>,
    pub show_metadata: Option<bool>,
    #[serde(default)]
    pub assets: Vec<SafeAsset>,
    pub album: Option<SafeAlbum>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct ShareDetails {
    pub link: SafeSharedLink,
    pub password_required: bool,
    pub ipp_public_base_url: String,
    pub request_key: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct ApiError {
    pub error: String,
    #[ts(type = "number | null")]
    pub retry_after: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct UnlockRequest {
    pub password: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct UnlockResponse {
    pub ok: bool,
    pub error: Option<String>,
    #[ts(type = "number | null")]
    pub retry_after: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct UploadSuccessResponse {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct SseDonePayload {
    pub resolved: usize,
    pub pending: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../frontend/src/types/generated/")]
pub struct DownloadTicketResponse {
    pub ticket: String,
}

fn ratio_from_exif(exif: &serde_json::Value) -> Option<f32> {
    let w = exif.get("exifImageWidth")?.as_f64()? as f32;
    let h = exif.get("exifImageHeight")?.as_f64()? as f32;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // EXIF orientations 5, 6, 7, 8 rotate the image 90°/270° (swapping width & height).
    let rotated = exif
        .get("orientation")
        .and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<u32>().ok())
                .or_else(|| v.as_u64().map(|n| n as u32))
        })
        .is_some_and(|o| matches!(o, 5..=8));
    Some(if rotated { h / w } else { w / h })
}

impl SafeAsset {
    pub fn from_base(asset: crate::immich_client::model::Asset) -> Self {
        let ratio = asset
            .ratio
            .filter(|r| r.is_finite() && *r > 0.0)
            .or(match (asset.width, asset.height) {
                (Some(w), Some(h)) if w > 0 && h > 0 => Some(w as f32 / h as f32),
                _ => None,
            })
            .or_else(|| asset.exif_info.as_ref().and_then(ratio_from_exif));

        SafeAsset {
            id: asset.id,
            original_file_name: asset.original_file_name,
            r#type: asset.r#type,
            original_mime_type: asset.original_mime_type,
            file_created_at: asset.file_created_at,
            ratio,
            thumbhash: asset.thumbhash,
            // Immich reports 0 for some stills; don't badge those.
            duration_ms: asset.duration_ms.filter(|&d| d > 0),
            uploader_name: None,
            uploader_is_fallback: false,
            owner_id: asset.owner_id,
            download_url: None,
        }
    }
}

impl SafeAlbum {
    pub fn from_base(album: crate::immich_client::model::Album) -> Self {
        SafeAlbum {
            id: album.id,
            album_name: album.album_name,
            description: album.description,
            order: album.order,
            album_thumbnail_asset_id: album.album_thumbnail_asset_id,
        }
    }
}

impl SafeSharedLink {
    pub fn from_base(
        link: crate::immich_client::model::SharedLink,
        upload_key_set: bool,
    ) -> Self {
        SafeSharedLink {
            key: link.key,
            description: link.description,
            r#type: link.r#type,
            allow_download: link.allow_download,
            allow_upload: if upload_key_set {
                link.allow_upload
            } else {
                Some(false)
            },
            show_metadata: link.show_metadata,
            assets: link.assets.into_iter().map(SafeAsset::from_base).collect(),
            album: link.album.map(SafeAlbum::from_base),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ratio_from_exif_with_orientation() {
        let portrait = serde_json::json!({
            "exifImageWidth": 4000,
            "exifImageHeight": 3000,
            "orientation": "6"
        });
        assert_eq!(ratio_from_exif(&portrait), Some(0.75));

        let landscape = serde_json::json!({
            "exifImageWidth": 4000,
            "exifImageHeight": 3000,
            "orientation": "1"
        });
        assert!((ratio_from_exif(&landscape).unwrap() - (4.0 / 3.0)).abs() < 1e-5);
    }
}
