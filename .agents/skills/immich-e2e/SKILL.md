---
name: immich-e2e
description: Run immich-public-proxy-rs end to end against a throwaway local Immich in Docker, with seeded accounts, albums and share links. Use to verify changes to the proxy's Immich API usage (shares, passwords, uploads, tags, downloads), to test an Immich version other than the one you run, or when porting to a new Immich release.
---

# Throwaway Immich for end-to-end testing

Everything listens on 127.0.0.1 and is deleted on teardown. It never touches a real Immich server, so it's safe to upload, trash and delete here.

Needs Docker, ffmpeg, jq, curl, Python 3 and the usual cargo/npm toolchain. First run pulls about 2.6 GB of images.

## Workflow

Paths are relative to this skill's directory.

```sh
scripts/up.sh                 # Immich on :22830, seeded; proxy built and running on :3900
python3 scripts/test.py       # full check against :3900, exits 1 on failure
scripts/proxy.sh start        # rebuild + restart the proxy after a Rust change, then rerun test.py
scripts/down.sh               # ALWAYS run when done: stops proxies, deletes containers, volumes and target/e2e
```

- `up.sh` can be rerun: it keeps existing data and rebuilds the frontend and proxy. For a clean slate, run `down.sh` first.
- `test.py` can be rerun on the same instance: it makes a new album and unique files each time.
- A second proxy with other settings: `scripts/proxy.sh start 3901 IPP_TAG_GUARD=0`, then `python3 scripts/test.py 3901`.
- Runtime files are in `target/e2e/` (gitignored): `state.json` (test keys, links, IDs), `media/`, `proxy-<port>.log`.

## Seeded share links

Open them at `http://127.0.0.1:3900/s/<slug or key>`. Keys are in `state.json` under `links`.

| Link | Slug | What it's for |
| :-- | :-- | :-- |
| `open` | `openslug` | Album with 5 photos, uploads allowed |
| `pw` | `pwslug` | Same album, password `asd` |
| `expired` | `expiredslug` | Must look like an unknown link |
| `nometa` | | Metadata hidden |
| `single` | | Individual share of one photo |
| `svcowned` | | Uploads allowed, album owned by the upload account |
| `pwother` | | Password `asd`, not visible to the admin API key |

Immich logins (`http://127.0.0.1:22830`): `admin@e2e.test` / `pw-admin`, `up@e2e.test` / `pw-up`.

The API keys get exactly the permissions documented in `README.md`. If the proxy needs a new one, update both `README.md` and the lists at the top of `scripts/seed.py`.

## UI check

`test.py` doesn't run the frontend. If `frontend/` or the upload flow changed, also send this to a `browser-check` agent while the stack is up:

> Base URL http://127.0.0.1:3900 (throwaway test server, uploading is fine), 1280x800.
> 1. /s/openslug: at least 5 grid tiles, visible images have naturalWidth > 0, no console errors.
> 2. Click a photo: the lightbox opens and its image loads. Close it.
> 3. /s/pwslug: password form. "wrong" shows an inline "Incorrect password" error, "asd" shows the gallery.
> 4. /s/expiredslug and /s/does-not-exist: an invalid-link message, not a password form. Report the text.
> 5. /s/openslug: build a JPEG File from a canvas, set it on the file input via DataTransfer and dispatch a bubbling change event. Enter "UI Tester" if asked for a name. The upload POST returns 200 and the new tile appears without a reload within 30 s. A success toast also appears, but only for 4 s, so install a MutationObserver that records its text before uploading.
> 6. Reload: the new photo is still there, attributed to "UI Tester".

## Porting to a new Immich version

1. Get the new spec (see the `immich-openapi-spec` skill) and the release's migration notes.
2. The spec doesn't show everything. Diff the server source between tags as well, especially `server/src/services/{auth,shared-link,asset-media,tag,metadata,album,search}.service.ts`.
3. `scripts/down.sh`, then `IMMICH_VERSION=x.y.z scripts/up.sh` and `test.py` to see what breaks.
4. Once ported, change the default version in `compose.yml` and sync its redis/postgres images with that release's `docker-compose.yml`.
5. Check whether Immich has fixed what the proxy works around. For the tag guard, run a proxy with `IPP_TAG_GUARD=0` and `python3 scripts/tag_stress.py 3901` (4.0.1: no losses in about 190 uploads, but the source still has the race).

## Gotchas

- Many upstream failures don't fail a request, only log a warning. `test.py` fails on unexpected WARN/ERROR lines, so read `proxy-<port>.log` when it does.
- Immich dedupes uploads by checksum. Uploading an identical file again skips all processing, which hides tagging bugs. The helpers in `lib.py` make each file unique.
- Its `notifications` queue always holds delayed jobs. Wait on specific queues, not on all of them.
