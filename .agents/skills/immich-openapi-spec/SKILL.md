---
name: immich-openapi-spec
description: Contains the openapi spec for the immich server. Reference the spec whenever you need to interact with the backend immich server.
---

Specs live in `resources/`, named by Immich API version:

- `resources/immich-openapi-specs-4.0.1.json`: the version this project **currently supports** (matches the "tested working with" version in `README.md`), and also the **latest** Immich release as of the last update.

You MUST use `jq` to explore the specs! Do NOT attempt to read the files directly, or use inefficient tools like `grep`.

## Updating

Download the spec from the release tag (not `main`), and save it under its versioned name:

```sh
V=<version>
curl -fsSL -o resources/immich-openapi-specs-$V.json https://raw.githubusercontent.com/immich-app/immich/v$V/open-api/immich-openapi-specs.json
jq -r .info.version resources/immich-openapi-specs-$V.json  # should print $V
```

Then update the list above, and delete any spec that is neither the supported nor the latest version.
