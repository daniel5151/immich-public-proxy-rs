# Immich Public Proxy (Rust Edition)

[![Release](https://img.shields.io/github/v/release/daniel5151/immich-public-proxy-rs?style=flat-square)](https://github.com/daniel5151/immich-public-proxy-rs/releases)
[![License](https://img.shields.io/github/license/daniel5151/immich-public-proxy-rs?style=flat-square)](LICENSE)

A Rust rewrite (and extension) of [alangrainger/immich-public-proxy](https://github.com/alangrainger/immich-public-proxy).

Share photos and albums from [Immich](https://github.com/immich-app/immich) without exposing your entire instance or requiring API keys for public access.

> [!NOTE]
>
> This project has been tested working with Immich 3.3.5. It will not work with
> past versions (< 3.0), and future versions _may_ include breaking API changes,
> requiring this codebase to be updated.

---

## Features

- **Stateless Proxy**: Does not keep local state; validates requests against Immich's share IDs/slugs.
- **Media Support**: Proxies both images and videos with Range requests for seeking and `If-None-Match` / `If-Modified-Since` conditional GET (`304 Not Modified`) passthrough.
- **Password Support**: Supports Immich's native password-protected shares using `HttpOnly` session cookies and an AJAX JSON unlock flow with inline error and rate-limit feedback.
- **Download Management**:
    - **Download All / Filtered**: Allows downloading the entire share (or the active filtered subset) as a streamed ZIP archive.
    - **Selection-based Downloads**: Users can select up to 5,000 specific assets and download them via `POST` as a streamed ZIP archive (selection UI is hidden on download-disabled shares).
- **Upload Support**: Users can upload media directly to shared albums via the proxy (3 concurrent uploads, continue-on-error with retry-failed, cancellation, `beforeunload` warning, and client-side uploader name validation).
    - Uploaded assets are processed in the background, added to the shared album, and tagged with `SharedBy/{uploader_name}` using the configured upload service account API key (`IMMICH_API_KEY_UPLOAD_USER`).
    - A **deferred tag guard** re-checks each upload's `SharedBy/{name}` tag on a schedule after upload and re-applies it if Immich's metadata-extraction job strips it (keyword-less files otherwise lose the attribution tag). On by default; tune via `IPP_TAG_GUARD` / `IPP_TAG_GUARD_SCHEDULE`.
    - **Real-Time Upload Status**: Event-driven, session-scoped SSE streams freshly uploaded photos straight into the album as soon as they finish processing.
- **Gallery UI**:
    - Chronological grouping of assets by date with ThumbHash blur previews and video duration badges.
    - Modern React lightbox (`yet-another-react-lightbox`) with mobile swipe, pinch-to-zoom, pull-down-to-close, Android Back button support, lazy desktop filmstrip, capture metadata info overlay, and copyable `#slide=<id>` deep links.
    - Lazy loading of grid tiles using `IntersectionObserver` for performance in large albums.
    - Render Uploader Attribution Badges (pulled from `SharedBy/{name}` tags) when an album has multiple contributors.
    - **Filters & Sort**: Filter by uploader (with counts, Select All / Clear All, and removable filter pills), filter by media type (All / Photos / Videos), and toggle sort order (Newest / Oldest).
    - **Precision Date Scrubber**: Customized date scrubber with top-visible asset tracking, custom resting states, and proportional drag-scrubbing.
- **SEO & Instant First Paint**: Server-side HTML injection provides OpenGraph meta tags (HTML-escaped to prevent XSS) and embeds initial share JSON so the SPA mounts with zero extra round-trip.

---

## Comparison with Upstream

This project implements the core functionality of the original Node.js proxy with a different architecture.

### Differences in this Implementation (Rust)

| Feature                   | Details                                                                                          |
| :------------------------ | :----------------------------------------------------------------------------------------------- |
| **Server-Side Rendering** | Rust Axum backend injects SEO/OpenGraph previews dynamically, then mounts a decoupled React SPA. |
| **Bulk Selection**        | Native UI for selecting and downloading a subset of assets as a ZIP.                             |
| **Lazy Loading**          | Explicit `IntersectionObserver` implementation for large grids.                                  |
| **Filter by Uploader**    | Settings panel to filter gallery view by uploader name in multi-contributor albums.              |
| **Real-Time Uploads**     | Session-scoped SSE streaming and batched polling for upload processing updates.                  |
| **Single Binary**         | Compiles to a single binary for easier deployment outside of Docker.                             |

### Upstream Features Not Currently Implemented

In a nutshell: quite a bit!

The current implementation is tailored to my personal preferences and needs, and I haven't added features / config machinery outside of what I personally use.

That said, I'm not opposed to adding more features + config machinery if there's interest from folks.

---

## Installation

### Manual Build
1. Install the Rust toolchain and Node.js (v20+).
2. Build the project:
   ```bash
   (cd frontend && npm install && npm run build)
   cargo build --release
   ```
3. Deploy the following files to your server:
   - Server binary: `target/release/immich-public-proxy-rs`
   - Site assets: `target/site/`


### Proxmox VE
If you are running Proxmox, I've got a forked version of the upstream community script that you can use to install this Rust version.

Run this _inside_ your Immich Public Proxy LXC container.

```bash
bash -c "$(wget -qLO - https://raw.githubusercontent.com/daniel5151/immich-public-proxy-rs/main/scripts/community-scripts-ProxmoxVE/immich-public-proxy-rs.sh)"
```

---

## Configuration

Configuration is handled via environment variables.

| Variable                         | Required | Description                                                                                                                                           |
| :------------------------------- | :------: | :---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `IMMICH_URL`                     |   Yes    | The internal URL of your Immich instance (e.g., `http://192.168.1.50:2283`).                                                                          |
| `IPP_SITE_ROOT`                  |    No    | Path to the static assets directory (also accepts `LEPTOS_SITE_ROOT`). Defaults to `target/site`.                                                     |
| `IPP_BIND_ADDR`                  |    No    | Address and port to bind to (also accepts `LEPTOS_SITE_ADDR`). Defaults to `127.0.0.1:3000`.                                                          |
| `IMMICH_API_KEY`                 |    No    | Admin/owner API key. Enables password detection, link-not-found resolution, and name fallback resolution.                                             |
| `IMMICH_API_KEY_UPLOAD_USER`     |    No    | Service account/user API key for uploads. Enabling upload support requires this key.                                                                  |
| `IPP_PUBLIC_BASE_URL`            |    No    | The public URL of the proxy (e.g., `https://photos.example.com`). Used for SEO/OpenGraph preview tags. Generated dynamically from headers if omitted. |
| `IPP_TAG_GUARD_SCHEDULE`         |    No    | Comma-separated re-check delays in seconds for the tag guard. Defaults to `2,4,8,16,30`.                                                              |
| `IPP_TAG_GUARD`                  |    No    | Set to `0`/`false` to disable the deferred uploader-tag guard (see Features → Upload Support). Enabled by default.                                    |
| `IPP_TTL_SHARE_CACHE_SECS`       |    No    | TTL (seconds) for the in-memory share-details cache. Defaults to `45`. Entries are also proactively invalidated when an upload mutates an album.      |
| `IPP_TTL_STATUS_LINK_CACHE_SECS` |    No    | TTL (seconds) for the short-lived upload-status permission cache. Defaults to `60`. Avoids upstream share key re-validation per stream.               |
| `IPP_UPLOAD_CONCURRENCY`         |    No    | Max number of simultaneous background tag/album jobs across uploads. Defaults to `4` (minimum `1`).                                                   |
| `IPP_MAX_UPLOAD_BYTES`           |    No    | Max size (bytes) for a single uploaded file via `/share/{key}/upload`. Defaults to `268435456` (256 MiB, minimum 1 MiB).                              |
| `IPP_TRUST_PROXY`                |    No    | Set to `1`/`true` when behind a trusted reverse proxy (e.g., Nginx) so per-IP rate limiting reads `X-Real-IP` / `CF-Connecting-IP` / `X-Forwarded-For`. Defaults to `0` (uses TCP peer IP). |
| `RUST_LOG`                       |    No    | Structured log filter via `tracing-subscriber` (e.g., `info`, `debug`, `immich_public_proxy_rs=debug`). Defaults to `info`.                           |

### API Key Permissions and Features

Depending on the features you enable, your API keys require specific permissions in Immich.

#### `IMMICH_API_KEY` (Owner/Admin API Key)

Used to fetch share details, check passwords, and display uploader attribution badges.

| Feature                         | Required Permissions     | Notes                                                                                                              |
| :------------------------------ | :----------------------- | ------------------------------------------------------------------------------------------------------------------ |
| **Password Protected Shares**   | `sharedLink.read`        | Used to query if a password is required for a share.                                                               |
| **Link Not Found Resolution**   | `sharedLink.read`        | Distinguishes invalid keys from password-protected keys, avoiding infinite password prompt loops.                  |
| **Uploader Attribution Badges** | `tag.read`, `asset.read` | Relies on photos having tags with format `SharedBy/{name}`.                                                        |
| **Efficient User Resolution**   | `user.read`              | Recommended; allows fetching all users at once to resolve owner fallback names, avoiding slow sequential requests. |
| **Upload User Album Access**    | `albumUser.create`       | Required to grant the upload service account editor access on albums.                                              |

#### `IMMICH_API_KEY_UPLOAD_USER` (Upload Service Account API Key)

Required to support uploading to shared albums.

> [!IMPORTANT]
> Use a **dedicated, isolated upload service account** for `IMMICH_API_KEY_UPLOAD_USER` rather than your personal/admin Immich account. Immich deduplicates uploads per user, and the proxy restores trashed duplicates when re-uploaded — using a dedicated service account ensures public uploaders cannot interact with your personal library.

| Feature                        | Required Permissions                  | Notes                                                                                                 |
| :----------------------------- | :------------------------------------ | :---------------------------------------------------------------------------------------------------- |
| **Asset Upload**               | `asset.upload`                        | Required to upload photos and videos to Immich.                                                       |
| **Uploader Tagging**           | `tag.create`, `tag.read`, `tag.asset` | Required to create and apply `SharedBy/{name}` tags.                                                  |
| **Album Association**          | `albumAsset.create`                   | Required to add the uploaded asset to the shared album.                                               |
| **Restore Trashed Duplicates** | `asset.delete`                        | Required if you want the proxy to automatically restore duplicate uploads that were manually trashed. |
| **Upload Status Polling**      | `asset.read`, `asset.view`            | Required to check asset existence and thumbnail readiness after upload.                               |
| **Service Account Identity**   | `user.read`                           | Required to resolve the upload service account's Immich user ID.                                      |

### Systemd Service Example

```ini
[Unit]
Description=Immich Public Proxy
After=network.target

[Service]
Type=simple
User=immich
WorkingDirectory=/opt/immich-public-proxy-rs
# Option 1: Use an environment file
EnvironmentFile=/opt/immich-public-proxy-rs/.env
# Option 2: Set variables directly
# Environment=IMMICH_URL=http://192.168.1.10:2283
# Environment=LEPTOS_SITE_ROOT=site
# Environment=LEPTOS_SITE_ADDR=0.0.0.0:3000
ExecStart=/opt/immich-public-proxy-rs/immich-public-proxy-rs
Restart=always

[Install]
WantedBy=multi-user.target
```

### Nginx Reverse Proxy Example

When deploying behind Nginx, set `IPP_TRUST_PROXY=1` and `IPP_PUBLIC_BASE_URL=https://photos.example.com` in the proxy's environment, overwrite forwarding headers at Nginx so clients cannot spoof them, disable buffering on SSE/streaming routes, and scope large `client_max_body_size` strictly to `/upload`:

```nginx
# In http { ... } of nginx.conf:
#   limit_req_zone $binary_remote_addr zone=ipp_flood:10m rate=10r/s;
#   limit_req_zone $binary_remote_addr zone=ipp_auth:10m rate=10r/m;
#   limit_req_status 429;
#
#   map $http_upgrade $connection_upgrade {
#       default upgrade;
#       ""      "";
#   }

server {
    listen 443 ssl;
    server_name photos.example.com;

    # Let the Rust backend handle Brotli/Gzip compression (avoids double-compression,
    # ETag weakening, and accidental buffering on SSE streams).
    gzip off;

    # Tight default body cap prevents oversized POSTs on / and /api/share/*/unlock;
    # /upload (260m) and /download (512k) override this below.
    client_max_body_size 64k;

    # Keep buffering ON by default for lightweight HTML/JSON & thumbnails/previews
    proxy_buffering on;
    proxy_buffers 8 32k;
    proxy_buffer_size 64k;

    # Common upstream headers (always overwrite client-supplied IP/proto headers)
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header Connection $connection_upgrade;

    # 1. Password unlock — tight edge brute-force limit (pairs with Rust limiter)
    location ~ ^/api/share/[^/]+/unlock$ {
        limit_req zone=ipp_auth burst=5 nodelay;
        proxy_pass http://127.0.0.1:3000;
    }

    # 2. Uploads — disable request/response buffering and allow up to 260 MiB
    location ~ ^/share/[^/]+/upload$ {
        client_max_body_size 260m;
        proxy_buffering off;
        proxy_request_buffering off;
        proxy_read_timeout 300s;
        proxy_send_timeout 300s;
        proxy_pass http://127.0.0.1:3000;
    }

    # 3. Real-time SSE upload status stream
    location ~ ^/share/[^/]+/status/stream$ {
        proxy_set_header Connection "";
        proxy_buffering off;
        proxy_cache off;
        proxy_read_timeout 150s; # > Rust SSE 120s ceiling
        proxy_pass http://127.0.0.1:3000;
    }

    # 4. Bulk ZIP downloads (GET full album / POST up to 5,000 selected asset IDs)
    location ~ ^/share/[^/]+/download$ {
        client_max_body_size 512k;
        proxy_buffering off;
        proxy_cache off;
        proxy_read_timeout 600s;
        proxy_send_timeout 600s;
        proxy_pass http://127.0.0.1:3000;
    }

    # 6. Video playback & 206 range requests — stream without buffering
    location ~ ^/share/video/ {
        proxy_buffering off;
        proxy_read_timeout 300s;
        proxy_pass http://127.0.0.1:3000;
    }

    # 7. Thumbnails & lightbox previews — buffered to free backend workers quickly
    location ~ ^/share/photo/[^/]+/[^/]+/(thumbnail|preview)$ {
        proxy_pass http://127.0.0.1:3000;
    }

    # 8. Full-res / original photos — stream without spooling to proxy_temp
    location ~ ^/share/photo/ {
        proxy_buffering off;
        proxy_read_timeout 180s;
        proxy_pass http://127.0.0.1:3000;
    }

    # 9. UI & API catch-all
    location / {
        limit_req zone=ipp_flood burst=1000 nodelay;
        proxy_pass http://127.0.0.1:3000;
    }
}
```

---

## Dev Flow

You'll need to run two processes simultaneously.

```bash
(cd frontend && npx vite build --watch)
```

```bash
IMMICH_URL=http://<immich-ip>:2283 \
IMMICH_API_KEY="..." \
IMMICH_API_KEY_UPLOAD_USER="..." \
cargo run
```

---

## License

This project is licensed under the GNU Affero General Public License v3.0. See [LICENSE](LICENSE) for details.
