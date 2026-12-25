use crate::dto::ShareDetails;
use crate::security::hash_token_keyed;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Bounded in-memory TTL cache with expired + oldest-first eviction.
pub struct TtlCache<K, V> {
    ttl: Duration,
    max_entries: usize,
    entries: RwLock<HashMap<K, (V, Instant)>>,
}

impl<K, V> TtlCache<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn get<Q>(&self, key: &Q) -> Option<V>
    where
        K: std::borrow::Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        if self.ttl.is_zero() {
            return None;
        }
        let guard = self.entries.read();
        let (val, ts) = guard.get(key)?;
        if ts.elapsed() < self.ttl {
            Some(val.clone())
        } else {
            None
        }
    }

    pub fn insert(&self, key: K, val: V) {
        if self.ttl.is_zero() {
            return;
        }
        let mut guard = self.entries.write();
        guard.retain(|_, (_, ts)| ts.elapsed() < self.ttl);
        if !guard.contains_key(&key) {
            while guard.len() >= self.max_entries {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, (_, ts))| *ts)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                } else {
                    break;
                }
            }
        }
        guard.insert(key, (val, Instant::now()));
    }

    pub fn remove<Q>(&self, key: &Q)
    where
        K: std::borrow::Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.write().remove(key);
    }
}

type TokenCacheKey = (String, Option<[u8; 32]>);

/// TTL cache for fully-resolved `ShareDetails` responses with:
/// - Token isolation via `(share_key, Option<keyed_sha256(share_token)>)`
/// - Public-share collapsing under `(key, None)` so arbitrary cookies can't bust cache
/// - Monotonic per-key generation numbers rejecting stale writes racing invalidations
/// - Single-flight per-key build locks so concurrent cold-cache hits coalesce
pub struct ShareDetailsCache {
    ttl: Duration,
    max_entries: usize,
    max_generations: usize,
    // Lock ordering invariant: ALWAYS acquire `entries` before `generations` when holding both.
    entries: RwLock<HashMap<TokenCacheKey, (ShareDetails, Instant)>>,
    generations: RwLock<HashMap<String, u64>>,
    build_locks: Mutex<HashMap<TokenCacheKey, Arc<tokio::sync::Mutex<()>>>>,
}

impl ShareDetailsCache {
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            max_generations: 1024,
            entries: RwLock::new(HashMap::new()),
            generations: RwLock::new(HashMap::new()),
            build_locks: Mutex::new(HashMap::new()),
        }
    }

    /// Acquires a per-key single-flight build mutex so concurrent misses on the
    /// same `(key, token)` coalesce into a single upstream rebuild.
    pub fn build_lock(&self, key: &str, share_token: Option<&str>) -> Arc<tokio::sync::Mutex<()>> {
        let lock_key = (key.to_string(), share_token.map(hash_token_keyed));
        let mut guard = self.build_locks.lock();
        if guard.len() >= self.max_entries && !guard.contains_key(&lock_key) {
            guard.retain(|_, v| Arc::strong_count(v) > 1);
        }
        guard
            .entry(lock_key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub fn generation(&self, key: &str) -> u64 {
        self.generations.read().get(key).copied().unwrap_or(0)
    }

    pub fn get(&self, key: &str, share_token: Option<&str>) -> Option<ShareDetails> {
        if self.ttl.is_zero() {
            return None;
        }
        let guard = self.entries.read();

        // Check public (token-less) entry first so arbitrary client cookies cannot
        // bust or bloat the cache for non-password-protected shares.
        if let Some((details, ts)) = guard.get(&(key.to_string(), None)) {
            if ts.elapsed() < self.ttl {
                return Some(details.clone());
            }
        }

        if let Some(digest) = share_token.map(hash_token_keyed) {
            if let Some((details, ts)) = guard.get(&(key.to_string(), Some(digest))) {
                if ts.elapsed() < self.ttl {
                    return Some(details.clone());
                }
            }
        }
        None
    }

    /// Store a freshly-built response if no invalidation occurred for `key` since `gen_at_start`.
    pub fn put(
        &self,
        key: &str,
        share_token: Option<&str>,
        details: &ShareDetails,
        gen_at_start: u64,
    ) -> bool {
        if self.ttl.is_zero() {
            return false;
        }
        let cache_key = (key.to_string(), share_token.map(hash_token_keyed));
        let mut guard = self.entries.write();

        // Check generation while holding entries write lock (matches invalidate lock order).
        if self.generation(key) != gen_at_start {
            return false;
        }

        guard.retain(|_, (_, ts)| ts.elapsed() < self.ttl);
        if !guard.contains_key(&cache_key) {
            while guard.len() >= self.max_entries {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, (_, ts))| *ts)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                } else {
                    break;
                }
            }
        }

        guard.insert(cache_key, (details.clone(), Instant::now()));
        true
    }

    /// Drop every cached variant of `key` and bump its generation atomically.
    pub fn invalidate(&self, key: &str) {
        let mut keys_to_bump = HashSet::new();
        keys_to_bump.insert(key.to_string());

        let mut guard = self.entries.write();
        guard.retain(|(k, _), (details, _)| {
            let matches = k == key || details.link.key == key || details.request_key == key;
            if matches {
                keys_to_bump.insert(k.clone());
                keys_to_bump.insert(details.link.key.clone());
                keys_to_bump.insert(details.request_key.clone());
                false
            } else {
                true
            }
        });

        let mut gens = self.generations.write();
        if gens.len() + keys_to_bump.len() > self.max_generations {
            let active_keys: HashSet<&str> = guard.keys().map(|(k, _)| k.as_str()).collect();
            gens.retain(|k, _| active_keys.contains(k.as_str()) || keys_to_bump.contains(k));
        }
        for k in keys_to_bump {
            let g = gens.entry(k).or_insert(0);
            *g = g.wrapping_add(1);
        }
    }

    pub fn invalidate_keys(&self, request_key: &str, canonical_key: &str) {
        self.invalidate(request_key);
        if canonical_key != request_key {
            self.invalidate(canonical_key);
        }
    }
}

/// Permission and identity metadata for an upload-enabled share link.
#[derive(Clone)]
pub struct UploadLinkMeta {
    pub canonical_key: String,
    pub is_album: bool,
    pub allow_upload: bool,
    pub allow_download: bool,
}

/// Bounded short-TTL cache of upload-link permission metadata, collapsing
/// public links under `(key, None)`.
pub struct StatusLinkCache {
    inner: TtlCache<TokenCacheKey, UploadLinkMeta>,
}

impl StatusLinkCache {
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            inner: TtlCache::new(ttl, max_entries),
        }
    }

    pub fn get(&self, key: &str, share_token: Option<&str>) -> Option<UploadLinkMeta> {
        if let Some(meta) = self.inner.get(&(key.to_string(), None)) {
            return Some(meta);
        }
        if let Some(digest) = share_token.map(hash_token_keyed) {
            return self.inner.get(&(key.to_string(), Some(digest)));
        }
        None
    }

    pub fn put(&self, key: &str, share_token: Option<&str>, meta: UploadLinkMeta) {
        let k = (key.to_string(), share_token.map(hash_token_keyed));
        self.inner.insert(k, meta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::SafeSharedLink;

    fn sample_details(key: &str) -> ShareDetails {
        ShareDetails {
            link: SafeSharedLink {
                key: key.to_string(),
                description: Some(format!("Album {}", key)),
                r#type: Some("ALBUM".to_string()),
                allow_download: Some(true),
                allow_upload: Some(false),
                show_metadata: Some(true),
                assets: vec![],
                album: None,
            },
            password_required: false,
            ipp_public_base_url: "https://example.com".to_string(),
            request_key: key.to_string(),
        }
    }

    #[test]
    fn test_share_cache_token_isolation_and_public_collapsing() {
        let cache = ShareDetailsCache::new(Duration::from_secs(45), 256);

        let priv_key = "test_priv_key_iso";
        let g = cache.generation(priv_key);
        let d = sample_details(priv_key);
        assert!(cache.put(priv_key, Some("tok_a"), &d, g));
        assert!(cache.get(priv_key, Some("tok_a")).is_some());
        assert!(cache.get(priv_key, Some("tok_b")).is_none());
        assert!(cache.get(priv_key, None).is_none());

        // Public share stored with None is served even if client sends arbitrary cookie
        let pub_key = "test_pub_key_collapse";
        let gp = cache.generation(pub_key);
        let dp = sample_details(pub_key);
        assert!(cache.put(pub_key, None, &dp, gp));
        assert!(cache.get(pub_key, None).is_some());
        assert!(cache.get(pub_key, Some("random_junk")).is_some());

        // Invalidation bumps generation and rejects stale writes
        cache.invalidate(pub_key);
        assert!(cache.get(pub_key, None).is_none());
        assert!(!cache.put(pub_key, None, &dp, gp));
    }
}
