use serde::{Deserialize, Deserializer, Serialize};

/// Parses Immich's `duration` field into milliseconds.
/// Handles integer/float milliseconds (Immich v3 timeline & asset endpoints) as well
/// as legacy `"H:MM:SS.fff"` strings defensively.
pub fn parse_duration_value(v: &serde_json::Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        return (n > 0).then_some(n);
    }
    if let Some(f) = v.as_f64() {
        return (f.is_finite() && f > 0.0).then_some(f.round() as u64);
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed == "0:00:00.00000" || trimmed == "0:00:00.000" {
            return None;
        }
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() == 3 {
            let h = parts[0].parse::<f64>().ok()?;
            let m = parts[1].parse::<f64>().ok()?;
            let sec = parts[2].parse::<f64>().ok()?;
            let total_secs = h.mul_add(3600.0, m.mul_add(60.0, sec));
            let ms = (total_secs * 1000.0).round();
            if ms.is_finite() && ms > 0.0 {
                return Some(ms as u64);
            }
        }
    }
    None
}

fn deserialize_duration_opt<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(val.as_ref().and_then(parse_duration_value))
}

fn deserialize_duration_vec<'de, D>(deserializer: D) -> Result<Vec<Option<u64>>, D::Error>
where
    D: Deserializer<'de>,
{
    let vals = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(vals.iter().map(parse_duration_value).collect())
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub value: String,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSearchRequest {
    pub album_ids: Option<Vec<String>>,
    pub tag_ids: Option<Vec<String>>,
    pub page: Option<u32>,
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
    pub next_page: Option<String>,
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
    #[serde(default, rename = "duration", deserialize_with = "deserialize_duration_opt")]
    pub duration_ms: Option<u64>,
    pub owner_id: Option<String>,
    pub owner: Option<User>,
    pub tags: Option<Vec<Tag>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumUser {
    pub user: User,
    pub role: String, // "owner" | "editor" | "viewer"
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub id: String,
    pub album_name: Option<String>,
    pub description: Option<String>,
    pub order: Option<String>, // 'asc' | 'desc'
    pub album_thumbnail_asset_id: Option<String>,
    /// Album participants with roles. The owner has `role: "owner"`.
    #[serde(default)]
    pub album_users: Vec<AlbumUser>,
}

impl Album {
    /// Returns the album owner from `album_users`.
    pub fn get_owner(&self) -> Option<&User> {
        self.album_users
            .iter()
            .find(|au| au.role == "owner")
            .map(|au| &au.user)
    }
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
    #[serde(default, deserialize_with = "deserialize_duration_vec")]
    pub duration: Vec<Option<u64>>,
}
