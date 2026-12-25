#!/bin/bash
# Stops the proxies started by proxy.sh, then deletes the containers, their volumes and
# target/e2e. Docker images are kept so the next up.sh is quick.
source "$(dirname "$0")/env.sh"
for f in "$E2E_DIR"/proxy-*.pid; do
  [ -e "$f" ] || continue
  port="${f##*/proxy-}"
  "$SKILL/scripts/proxy.sh" stop "${port%.pid}"
done
"${COMPOSE[@]}" down -v 2>&1 | grep -E 'Removed|rror' || true
rm -rf "$E2E_DIR"
