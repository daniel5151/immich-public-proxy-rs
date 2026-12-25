#!/bin/bash
# Usage: up.sh            Starts Immich, seeds it, builds the proxy, runs it on :3900.
#        IMMICH_VERSION=x.y.z up.sh   Same, with another Immich version (run down.sh first).
source "$(dirname "$0")/env.sh"

"${COMPOSE[@]}" up -d --quiet-pull 2>&1 | tail -4
for _ in $(seq 1 90); do curl -sf -m 2 "$IMMICH/api/server/version" >/dev/null && break; sleep 1; done
curl -sf -m 5 "$IMMICH/api/server/version" || { "${COMPOSE[@]}" logs --tail 30 server; exit 1; }
echo

if [ ! -f "$E2E_DIR/state.json" ]; then
  "$SKILL/scripts/media.sh"
  python3 "$SKILL/scripts/seed.py"
fi

(
  cd "$REPO/frontend"
  [ -d node_modules ] || npm ci
  npm run build >"$E2E_DIR/frontend.log" 2>&1 || { tail -20 "$E2E_DIR/frontend.log"; exit 1; }
)
"$SKILL/scripts/proxy.sh" start 3900
