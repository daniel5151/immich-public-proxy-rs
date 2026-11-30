use reqwest::Url;
use std::net::SocketAddr;
use std::time::Duration;

fn read_non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn read_bool_env(name: &str, default: bool) -> bool {
    match std::env::var(name) {
        Ok(v) => {
            let trimmed = v.trim();
            if trimmed == "1" || trimmed.eq_ignore_ascii_case("true") {
                true
            } else if trimmed == "0" || trimmed.eq_ignore_ascii_case("false") {
                false
            } else {
                default
            }
        }
        Err(_) => default,
    }
}

/// Process-wide configuration parsed and validated once at startup.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub immich_api_url: String,
    pub admin_api_key: Option<String>,
    pub upload_api_key: Option<String>,
    pub bind_addr: SocketAddr,
    pub site_root: String,
    pub public_base_url: Option<String>,
    pub trust_proxy: bool,
    pub share_cache_ttl: Duration,
    pub status_link_cache_ttl: Duration,
    pub upload_concurrency: usize,
    pub max_upload_bytes: usize,
    pub tag_guard_enabled: bool,
    pub tag_guard_schedule: Vec<u64>,
}

impl AppConfig {
    /// Load and validate configuration from environment variables.
    /// Panics eagerly on invalid required settings so misconfigured deployments
    /// fail fast at boot rather than on the first request.
    pub fn from_env() -> Self {
        let raw_immich_url =
            read_non_empty_env("IMMICH_URL").expect("IMMICH_URL environment variable must be set");
        let trimmed = raw_immich_url.trim_end_matches('/');
        let immich_api_url = format!("{}/api", trimmed);
        let parsed = Url::parse(&immich_api_url).expect("IMMICH_URL must be a valid URL");
        assert!(
            matches!(parsed.scheme(), "http" | "https"),
            "IMMICH_URL must use http or https scheme"
        );

        let admin_api_key = read_non_empty_env("IMMICH_API_KEY");
        let upload_api_key = read_non_empty_env("IMMICH_API_KEY_UPLOAD_USER");

        let addr_str = read_non_empty_env("IPP_BIND_ADDR")
            .or_else(|| read_non_empty_env("LEPTOS_SITE_ADDR"))
            .unwrap_or_else(|| "127.0.0.1:3000".to_string());
        let bind_addr: SocketAddr = addr_str.parse().expect("Invalid bind address");

        let site_root = read_non_empty_env("IPP_SITE_ROOT")
            .or_else(|| read_non_empty_env("LEPTOS_SITE_ROOT"))
            .unwrap_or_else(|| "target/site".to_string());

        let public_base_url = read_non_empty_env("IPP_PUBLIC_BASE_URL")
            .map(|v| v.trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty());

        let trust_proxy = read_bool_env("IPP_TRUST_PROXY", false);

        let share_cache_secs = read_non_empty_env("IPP_TTL_SHARE_CACHE_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(45);

        let status_link_cache_secs = read_non_empty_env("IPP_TTL_STATUS_LINK_CACHE_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60);

        let upload_concurrency = read_non_empty_env("IPP_UPLOAD_CONCURRENCY")
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n >= 1)
            .unwrap_or(4);

        const DEFAULT_MAX_UPLOAD: usize = 256 * 1024 * 1024; // 256 MiB
        const MIN_MAX_UPLOAD: usize = 1024 * 1024; // 1 MiB
        let max_upload_bytes = read_non_empty_env("IPP_MAX_UPLOAD_BYTES")
            .and_then(|v| v.parse::<usize>().ok())
            .map(|n| n.max(MIN_MAX_UPLOAD))
            .unwrap_or(DEFAULT_MAX_UPLOAD);

        let tag_guard_enabled = read_bool_env("IPP_TAG_GUARD", true);
        let tag_guard_schedule = read_non_empty_env("IPP_TAG_GUARD_SCHEDULE")
            .map(|s| {
                s.split(',')
                    .filter_map(|p| p.trim().parse::<u64>().ok())
                    .filter(|n| *n > 0)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![2, 4, 8, 16, 30]);

        Self {
            immich_api_url,
            admin_api_key,
            upload_api_key,
            bind_addr,
            site_root,
            public_base_url,
            trust_proxy,
            share_cache_ttl: Duration::from_secs(share_cache_secs),
            status_link_cache_ttl: Duration::from_secs(status_link_cache_secs),
            upload_concurrency,
            max_upload_bytes,
            tag_guard_enabled,
            tag_guard_schedule,
        }
    }

    pub fn has_upload_api_key(&self) -> bool {
        self.upload_api_key.is_some()
    }
}
