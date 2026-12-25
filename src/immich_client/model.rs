use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
}

/// Body of `POST /search/metadata`. Uses the `filter`/`cursor` form only: Immich
/// rejects requests that mix it with the deprecated flat fields.
#[derive(Debug, Clone, Serialize)]
pub struct MetadataSearchRequest {
    pub filter: MetadataSearchFilter,
    pub size: u32,
    /// Must be absent (not null) on the first page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSearchFilter {
    pub album_ids: IdsFilter,
    pub tag_ids: IdsFilter,
}

#[derive(Debug, Clone, Serialize)]
pub struct IdsFilter {
    pub any: Vec<String>,
}

impl MetadataSearchRequest {
    /// Assets in `album_id` carrying `tag_id`.
    pub fn album_tag(album_id: &str, tag_id: &str, cursor: Option<String>) -> Self {
        Self {
            filter: MetadataSearchFilter {
                album_ids: IdsFilter {
                    any: vec![album_id.to_string()],
                },
                tag_ids: IdsFilter {
                    any: vec![tag_id.to_string()],
                },
            },
            size: 1000,
            cursor,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub assets: SearchResponseAssets,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponseAssets {
    pub items: Vec<Asset>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: String,
    pub original_file_name: Option<String>,
    pub original_mime_type: Option<String>,
    pub r#type: String, // "IMAGE" or "VIDEO"
    pub is_trashed: Option<bool>,
    pub file_created_at: Option<String>,
    pub exif_info: Option<serde_json::Value>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    #[serde(default)]
    pub ratio: Option<f32>,
    pub thumbhash: Option<String>,
    #[serde(default, rename = "duration")]
    pub duration_ms: Option<u64>,
    pub owner_id: Option<String>,
    pub owner: Option<User>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub name: Option<String>,
}

impl User {
    /// The user's name, if they have set a non-empty one.
    pub fn display_name(self) -> Option<String> {
        self.name.filter(|n| !n.is_empty())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub id: String,
    pub album_name: Option<String>,
    pub description: Option<String>,
    pub order: Option<String>, // 'asc' | 'desc'
    pub album_thumbnail_asset_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedLink {
    pub key: String,
    pub slug: Option<String>,
    pub description: Option<String>,
    pub expires_at: Option<String>,

    pub r#type: Option<String>, // "ALBUM" or "INDIVIDUAL"
    pub allow_download: Option<bool>,
    pub allow_upload: Option<bool>,
    pub show_metadata: Option<bool>,
    #[serde(default)]
    pub assets: Vec<Asset>,
    pub album: Option<Album>,
    /// Non-null means this shared link is password-protected.
    pub password: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeBucket {
    pub time_bucket: String,
    pub count: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeBucketData {
    pub id: Vec<String>,
    #[serde(default)]
    pub is_image: Vec<bool>,
    #[serde(default)]
    pub file_created_at: Vec<String>,
    #[serde(default)]
    pub owner_id: Vec<String>,
    #[serde(default)]
    pub ratio: Vec<f32>,
    #[serde(default)]
    pub thumbhash: Vec<Option<String>>,
    #[serde(default)]
    pub duration: Vec<Option<u64>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_metadata_search_request_shape() {
        let first = serde_json::to_value(MetadataSearchRequest::album_tag("a", "t", None)).unwrap();
        assert_eq!(
            first,
            serde_json::json!({
                "filter": { "albumIds": { "any": ["a"] }, "tagIds": { "any": ["t"] } },
                "size": 1000
            })
        );

        let next = serde_json::to_value(MetadataSearchRequest::album_tag(
            "a",
            "t",
            Some("c".to_string()),
        ))
        .unwrap();
        assert_eq!(next["cursor"], "c");
    }
}
