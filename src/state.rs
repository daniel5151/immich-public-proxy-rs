use crate::cache::{ShareDetailsCache, StatusLinkCache, TtlCache};
use crate::config::AppConfig;
use crate::immich_client::client::ImmichClient;
use crate::immich_client::model::Tag;
use crate::security::RateLimiter;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};

const MAX_PROCESSED_ASSETS: usize = 4096;
const PROCESSED_ASSET_TTL: Duration = Duration::from_secs(600);

const MAX_SESSIONS: usize = 512;
const MAX_PENDING_PER_SESSION: usize = 1024;
const SESSION_TTL: Duration = Duration::from_secs(600);

/// Result recorded when background tag/album association finishes for an upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessedOutcome {
    Ready { uploader_name: String },
    Failed,
}

#[derive(Clone)]
struct ProcessedAssetEntry {
    outcome: ProcessedOutcome,
    canonical_key: String,
    timestamp: Instant,
}

/// Bounded map of recently-processed upload outcomes scoped to `canonical_key`.
pub struct ProcessedAssetStore {
    entries: RwLock<HashMap<String, ProcessedAssetEntry>>,
}

impl ProcessedAssetStore {
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn record(&self, asset_id: String, canonical_key: String, outcome: ProcessedOutcome) {
        let mut guard = self.entries.write();
        let now = Instant::now();
        guard.retain(|_, e| now.duration_since(e.timestamp) < PROCESSED_ASSET_TTL);

        if !guard.contains_key(&asset_id) {
            while guard.len() >= MAX_PROCESSED_ASSETS {
                if let Some(oldest_id) = guard
                    .iter()
                    .min_by_key(|(_, e)| e.timestamp)
                    .map(|(id, _)| id.clone())
                {
                    guard.remove(&oldest_id);
                } else {
                    break;
                }
            }
        }

        guard.insert(
            asset_id,
            ProcessedAssetEntry {
                outcome,
                canonical_key,
                timestamp: now,
            },
        );
    }

    pub fn lookup(&self, asset_id: &str, canonical_key: &str) -> Option<ProcessedOutcome> {
        self.entries
            .read()
            .get(asset_id)
            .filter(|e| e.canonical_key == canonical_key)
            .map(|e| e.outcome.clone())
    }

    pub fn remove(&self, asset_id: &str, canonical_key: &str) {
        let mut guard = self.entries.write();
        if guard
            .get(asset_id)
            .is_some_and(|e| e.canonical_key == canonical_key)
        {
            guard.remove(asset_id);
        }
    }
}

struct UploadSession {
    canonical_key: String,
    pending: HashSet<String>,
    uploads_finished: bool,
    created: Instant,
    notify: Arc<Notify>,
}

/// Session-scoped registry for SSE upload-status streams.
///
/// Each session is bound to the resolved `canonical_key` of its share (enforcing
/// cross-share isolation) and carries a `tokio::sync::Notify` so upload/background
/// workers wake the SSE stream immediately instead of relying purely on polling.
pub struct UploadSessionRegistry {
    sessions: RwLock<HashMap<String, UploadSession>>,
}

impl UploadSessionRegistry {
    pub fn new() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
        }
    }

    /// Ensure a session exists (returning its `Notify` handle) and optionally add a pending asset.
    pub fn add_pending(&self, canonical_key: &str, session: &str, asset_id: &str) {
        let mut guard = self.sessions.write();
        let now = Instant::now();
        guard.retain(|_, s| now.duration_since(s.created) < SESSION_TTL);

        if let Some(existing) = guard.get_mut(session) {
            if existing.canonical_key != canonical_key {
                return;
            }
            if existing.pending.len() < MAX_PENDING_PER_SESSION {
                existing.pending.insert(asset_id.to_string());
            }
            existing.notify.notify_one();
            return;
        }

        while guard.len() >= MAX_SESSIONS {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, s)| s.created)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            } else {
                break;
            }
        }

        let mut pending = HashSet::new();
        pending.insert(asset_id.to_string());
        guard.insert(
            session.to_string(),
            UploadSession {
                canonical_key: canonical_key.to_string(),
                pending,
                uploads_finished: false,
                created: now,
                notify: Arc::new(Notify::new()),
            },
        );
    }

    /// Returns (creating if needed) the `Notify` handle for a session owned by `canonical_key`,
    /// or `None` if a different share already owns that session token.
    pub fn get_or_create_notifier(
        &self,
        canonical_key: &str,
        session: &str,
    ) -> Option<Arc<Notify>> {
        {
            let guard = self.sessions.read();
            if let Some(s) = guard.get(session) {
                return (s.canonical_key == canonical_key).then(|| s.notify.clone());
            }
        }

        let mut guard = self.sessions.write();
        let now = Instant::now();
        guard.retain(|_, s| now.duration_since(s.created) < SESSION_TTL);

        if let Some(s) = guard.get(session) {
            return (s.canonical_key == canonical_key).then(|| s.notify.clone());
        }

        while guard.len() >= MAX_SESSIONS {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, s)| s.created)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            } else {
                break;
            }
        }

        let notify = Arc::new(Notify::new());
        guard.insert(
            session.to_string(),
            UploadSession {
                canonical_key: canonical_key.to_string(),
                pending: HashSet::new(),
                uploads_finished: false,
                created: now,
                notify: notify.clone(),
            },
        );
        Some(notify)
    }

    /// Wake any listener watching `session` (called when a background upload finishes or fails).
    pub fn notify_session(&self, canonical_key: &str, session: &str) {
        if let Some(s) = self.sessions.read().get(session) {
            if s.canonical_key == canonical_key {
                s.notify.notify_one();
            }
        }
    }

    pub fn mark_finished(&self, canonical_key: &str, session: &str) {
        if let Some(s) = self.sessions.write().get_mut(session) {
            if s.canonical_key == canonical_key {
                s.uploads_finished = true;
                s.notify.notify_one();
            }
        }
    }

    pub fn snapshot_pending(&self, canonical_key: &str, session: &str) -> Option<Vec<String>> {
        self.sessions
            .read()
            .get(session)
            .filter(|s| s.canonical_key == canonical_key)
            .map(|s| s.pending.iter().cloned().collect())
    }

    pub fn is_finished(&self, canonical_key: &str, session: &str) -> bool {
        self.sessions
            .read()
            .get(session)
            .filter(|s| s.canonical_key == canonical_key)
            .map(|s| s.uploads_finished)
            .unwrap_or(false)
    }

    pub fn remove_pending(&self, canonical_key: &str, session: &str, asset_id: &str) {
        if let Some(s) = self.sessions.write().get_mut(session) {
            if s.canonical_key == canonical_key {
                s.pending.remove(asset_id);
            }
        }
    }

    pub fn remove_session(&self, canonical_key: &str, session: &str) {
        let mut guard = self.sessions.write();
        if guard
            .get(session)
            .is_some_and(|s| s.canonical_key == canonical_key)
        {
            guard.remove(session);
        }
    }
}

/// Shared application state injected into every Axum route via `State<Arc<AppState>>`.
pub struct AppState {
    pub config: AppConfig,
    pub immich: ImmichClient,
    pub share_cache: ShareDetailsCache,
    pub status_link_cache: StatusLinkCache,
    pub slug_key_cache: TtlCache<String, String>,
    pub download_tickets: TtlCache<String, (String, Vec<String>)>,
    pub users_cache: TtlCache<(), HashMap<String, String>>,
    pub tags_cache: TtlCache<String, Vec<Tag>>,
    pub added_albums: RwLock<HashSet<String>>,
    pub tag_id_cache: RwLock<HashMap<String, String>>,
    pub tag_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub processed_assets: ProcessedAssetStore,
    pub upload_sessions: UploadSessionRegistry,
    pub upload_semaphore: Semaphore,
    pub tag_guard_semaphore: Semaphore,
    pub sse_semaphore: Arc<Semaphore>,
    pub unlock_limiter: RateLimiter,
    pub probe_limiter: RateLimiter,
    /// Cached `index.html` contents in release builds to avoid per-request disk reads.
    index_html_cache: tokio::sync::RwLock<Option<String>>,
}

impl AppState {
    pub fn new(config: AppConfig) -> Arc<Self> {
        let immich = ImmichClient::from_config(&config);
        let share_cache = ShareDetailsCache::new(config.share_cache_ttl, 256);
        let status_link_cache = StatusLinkCache::new(config.status_link_cache_ttl, 512);
        let upload_concurrency = config.upload_concurrency;

        Arc::new(Self {
            config,
            immich,
            share_cache,
            status_link_cache,
            slug_key_cache: TtlCache::new(Duration::from_secs(60), 512),
            download_tickets: TtlCache::new(Duration::from_secs(60), 256),
            users_cache: TtlCache::new(Duration::from_secs(60), 4),
            tags_cache: TtlCache::new(Duration::from_secs(30), 8),
            added_albums: RwLock::new(HashSet::new()),
            tag_id_cache: RwLock::new(HashMap::new()),
            tag_locks: Mutex::new(HashMap::new()),
            processed_assets: ProcessedAssetStore::new(),
            upload_sessions: UploadSessionRegistry::new(),
            upload_semaphore: Semaphore::new(upload_concurrency),
            tag_guard_semaphore: Semaphore::new(8),
            sse_semaphore: Arc::new(Semaphore::new(64)),
            // Burst 5, refill 1 token per 12s (~5 attempts/min).
            unlock_limiter: RateLimiter::new(5.0, 1.0 / 12.0, 8192),
            // Burst 20 misses, refill 1 token per 2s (~30 misses/min).
            probe_limiter: RateLimiter::new(20.0, 0.5, 8192),
            index_html_cache: tokio::sync::RwLock::new(None),
        })
    }

    /// Reads `index.html` from `config.site_root`. Cached in memory in release builds;
    /// always read from disk in debug builds so `vite build --watch` picks up changes live.
    pub async fn read_index_html(&self) -> std::io::Result<String> {
        if !cfg!(debug_assertions) {
            if let Some(cached) = self.index_html_cache.read().await.as_ref() {
                return Ok(cached.clone());
            }
        }
        let index_path = std::path::Path::new(&self.config.site_root).join("index.html");
        let content = tokio::fs::read_to_string(&index_path).await?;
        if !cfg!(debug_assertions) {
            *self.index_html_cache.write().await = Some(content.clone());
        }
        Ok(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_upload_sessions_cross_share_isolation() {
        let reg = UploadSessionRegistry::new();
        let sess = "test-sess-iso-1";
        reg.add_pending("share_a", sess, "asset_1");
        // Share B cannot inject into, read, finish, or delete Share A's session
        reg.add_pending("share_b", sess, "asset_evil");
        assert!(reg.snapshot_pending("share_b", sess).is_none());
        assert!(reg.get_or_create_notifier("share_b", sess).is_none());
        reg.mark_finished("share_b", sess);
        assert!(!reg.is_finished("share_a", sess));
        reg.remove_pending("share_b", sess, "asset_1");
        reg.remove_session("share_b", sess);

        // Share A retains sole ownership
        let snap = reg.snapshot_pending("share_a", sess).unwrap();
        assert_eq!(snap, vec!["asset_1".to_string()]);
        reg.mark_finished("share_a", sess);
        assert!(reg.is_finished("share_a", sess));
        reg.remove_session("share_a", sess);
        assert!(reg.snapshot_pending("share_a", sess).is_none());
    }

    #[test]
    fn test_processed_assets_cross_share_isolation() {
        let store = ProcessedAssetStore::new();
        store.record(
            "asset-iso-1".to_string(),
            "share_a".to_string(),
            ProcessedOutcome::Ready {
                uploader_name: "Alice".to_string(),
            },
        );
        assert_eq!(store.lookup("asset-iso-1", "share_b"), None);
        store.remove("asset-iso-1", "share_b");
        assert_eq!(
            store.lookup("asset-iso-1", "share_a"),
            Some(ProcessedOutcome::Ready {
                uploader_name: "Alice".to_string(),
            })
        );
        store.remove("asset-iso-1", "share_a");
        assert_eq!(store.lookup("asset-iso-1", "share_a"), None);
    }
}
