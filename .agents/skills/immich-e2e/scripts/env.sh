# Sourced by the other scripts.
set -euo pipefail
SKILL="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO="$(git -C "$SKILL" rev-parse --show-toplevel)"
export E2E_DIR="$REPO/target/e2e" # gitignored: state.json, media, proxy logs and pidfiles
COMPOSE=(docker compose -f "$SKILL/compose.yml")
IMMICH=http://127.0.0.1:22830
mkdir -p "$E2E_DIR"
