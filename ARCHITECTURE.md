# Project Architecture Guide

This document explains the architecture, directory structure, data lifecycles, and type-safety mechanisms of **immich-public-proxy-rs**.

---

## 1. High-Level Architecture

The project consists of a stateless Rust backend (built with **Axum**) and a decoupled Single Page Application (SPA) frontend (built with **React, Vite, and TypeScript**).

The backend acts as a secure reverse proxy to your internal Immich instance. It serves static frontend assets, handles JSON API requests, proxies media streams (with Range seeks and conditional-GET `304` passthrough), streams ZIP downloads (including large `POST` selections), streams real-time SSE upload progress, and injects SEO OpenGraph meta tags + initial share bootstrap JSON into `index.html`.

```mermaid
graph TD
    subgraph Client [Browser / Frontend]
        React[React SPA]
        LB[Yet Another React Lightbox]
        TS[TypeScript Fetch + SSE Client]
    end

    subgraph Backend [Rust / Axum Server]
        Axum[Axum Router + AppState]
        Routes[Modular Route Handlers]
        Services[Tag Guard & Upload Pipeline]
        Cache[TtlCache + Single-Flight ShareCache]
    end

    subgraph External [Upstream]
        Immich[Immich API Server]
    end

    React -->|API, Media & SSE| Axum
    Axum -->|Serves Static + Bootstrapped HTML| React
    Routes -->|Stream Media / ZIP / Uploads| Immich
    Services -->|Tag + Deferred Guard| Immich
    Cache -.-> Routes
```

---

## 2. Directory Structure

```
.
├── .github/workflows/          # GitHub Actions (automated release builds)
├── deploy.sh                   # Deployment script for copying binaries/assets
├── frontend/                   # Decoupled React frontend
│   ├── public/                 # Static assets (Inter fonts, favicon, SVG icons, robots.txt)
│   ├── src/
│   │   ├── types/
│   │   │   └── generated/      # Generated TS types from ts-rs (DO NOT edit manually)
│   │   ├── components/         # GalleryGrid, GalleryLightbox, DropOverlay,
│   │   │                       #   UploadToast, NameModal, SettingsModal
│   │   ├── pages/              # GalleryPage, HomePage, PasswordPage
│   │   ├── hooks/              # useGalleryViewport, useDateScrubber, useUpload,
│   │   │                       #   useUploaderFilter, useSelection
│   │   ├── lib/                # groupAssetsByDate, uploadStatus, format, validation, layout
│   │   ├── App.tsx             # SSR bootstrap hydration + route-level switcher
│   │   ├── index.css           # Stylesheet
│   │   └── main.tsx            # React entry mount point
│   ├── package.json
│   ├── tsconfig.json
│   └── vite.config.ts          # Configured to build into ../target/site
├── src/                        # Rust backend source
│   ├── api/
│   │   ├── get_share_details.rs # Share details + concurrent SharedBy tag resolution
│   │   └── mod.rs
│   ├── immich_client/          # Upstream Immich v4 API client & models
│   │   ├── client.rs
│   │   ├── model.rs
│   │   └── mod.rs
│   ├── routes/                 # Modular Axum handlers
│   │   ├── auth.rs             # POST /api/share/{key}/unlock (JSON)
│   │   ├── common.rs           # Shared proxy/canonical-key/permission helpers
│   │   ├── download.rs         # GET + POST /share/{key}/download (streamed ZIP)
│   │   ├── media.rs            # /share/photo/... & /share/video/... (Range + 304)
│   │   ├── mod.rs              # Router assembly + /healthz
│   │   ├── status.rs           # Event-driven session SSE + /upload/finish beacon
│   │   └── upload.rs           # O(1) streaming multipart filter + background pipeline
│   ├── services/
│   │   ├── tag_guard.rs        # SharedBy tag upsert + link, deferred_tag_guard
│   │   └── mod.rs
│   ├── cache.rs                # Bounded TtlCache, ShareDetailsCache (single-flight), StatusLinkCache
│   ├── config.rs               # Typed AppConfig loaded & validated once at boot
│   ├── dto.rs                  # Wire DTOs (all derived with ts-rs)
│   ├── main.rs                 # Axum server, SSR meta + __IPP_DATA__ injection, tracing, shutdown
│   ├── security.rs             # Param/token/name validation, CSRF, IP extraction, RateLimiter
│   └── state.rs                # Shared Arc<AppState> (zero global mutable singletons)
└── target/site/                # Compiled static assets served by Axum
```

---

## 3. Core Lifecycles

### A. Page Load, SEO Meta Injection & Zero-RTT Bootstrap
When a browser or bot requests `GET /share/{key}` or `GET /s/{key}`, Axum fetches `ShareDetails` (via the single-flight `ShareDetailsCache`), injects HTML-escaped OpenGraph/Twitter tags into `<head>`, and embeds the serialized `ShareDetails` JSON inside an inert `<script id="__IPP_DATA__" type="application/json">` tag (strictly escaping `<`, `>`, `&`, U+2028/2029 and fully compatible with `script-src 'self'` CSP). React hydrates synchronously from `#__IPP_DATA__` with zero extra API round-trip or loading spinner flash.

### B. Password Unlock
Slug vs. key and password protection are detected from Immich's 401 message alone (`Invalid share key` retries as a slug, `Password required` shows the prompt, anything else is an invalid link); no admin API call is involved. Password-protected shares render `PasswordPage`, which submits `POST /api/share/{key}/unlock` (`UnlockRequest` JSON). The backend enforces CSRF and per-IP rate limiting, authenticates against Immich's `POST /shared-links/login`, sets `HttpOnly` `SameSite=Lax` share-token cookies for both the slug and canonical key, and returns structured JSON (`UnlockResponse`) with inline error messages or `retryAfter` countdowns on `429`.

### C. Uploading Media & Event-Driven SSE
1. The frontend validates the uploader name client-side (matching `security::validate_uploader_name`), mints a session UUID, and uploads up to 3 files concurrently to `POST /share/{key}/upload?session=TOKEN` (continue-on-error with retry-failed, cancellation via `AbortController`, and `beforeunload` tab-close protection).
2. `routes/upload.rs` stream-filters the multipart body in O(1) RAM (64 KiB pre-buffer, strict field allowlist, `IPP_MAX_UPLOAD_BYTES` cap) straight into Immich `POST /assets` (after making sure the upload account is an album editor), registers the returned asset ID in `state.upload_sessions`, invalidates `share_cache`, and spawns background tagging (`services/tag_guard.rs`).
3. `tag_and_associate_asset` checks/restores trashed duplicates, upserts `SharedBy/{name}` (`PUT /tags`) and links it (`PUT /tags/assets`), adds the asset to the album, records `ProcessedOutcome::Ready` (or `Failed`), and immediately triggers `upload_sessions.notify_session()` to wake the SSE stream.
4. On success, `deferred_tag_guard` runs detached on `IPP_TAG_GUARD_SCHEDULE` (`2,4,8,16,30`s), because a late Immich metadata-extraction job can overwrite the tag with the file's own keywords. Each tick re-issues the idempotent link: a non-zero count means it was wiped and is now restored, and two consecutive zero counts end the guard.
5. `GET /share/{key}/status/stream?session=TOKEN` listens on the session's `tokio::sync::Notify`, resolves thumbnails/assets concurrently (`buffer_unordered(4)`), pushes `ready` (`SafeAsset` JSON) or `errored` events immediately, and closes with `done` (`SseDonePayload`) once the client's `POST /share/{key}/upload/finish` beacon arrives and all pending IDs drain.

### D. Bulk ZIP Downloads
Full-album downloads use `GET /share/{key}/download`. Selected or filtered subsets (up to 5,000 assets) submit a hidden same-origin `POST /share/{key}/download` form so large selections never hit URL-length (`414`) limits while streaming the ZIP natively to disk.

### E. End-to-End Type Safety (`ts-rs`)
Every wire DTO in `src/dto.rs` (`ShareDetails`, `SafeSharedLink`, `SafeAlbum`, `SafeAsset`, `ApiError`, `UnlockRequest`, `UnlockResponse`, `UploadSuccessResponse`, `SseDonePayload`) derives `ts_rs::TS`. Running `cargo test` regenerates `frontend/src/types/generated/*.ts`.

---

## 4. Performance, Security & Operations

- **Single-flight `ShareDetailsCache` + Concurrent Attribution**: Concurrent cold hits on a share coalesce into one upstream build; `SharedBy/*` tag metadata searches run concurrently (`buffer_unordered(8)`) with short-lived `/tags` and `/users` caches.
- **HTTP Caching & Compression**: Vite-hashed `/assets/*` files are served with `Cache-Control: public, max-age=31536000, immutable`; `proxy_photo` / `proxy_video` forward `If-None-Match` and `If-Modified-Since` for `304 Not Modified` passthrough; `CompressionLayer` applies Gzip/Brotli compression.
- **Observability & Graceful Shutdown**: Structured logging via `tracing` + `RUST_LOG`, `TraceLayer` request tracing, `GET /healthz` liveness endpoint, and `SIGINT`/`SIGTERM` graceful shutdown.
