#!/bin/bash
# Usage: proxy.sh start [port] [VAR=value ...]   Build and (re)start the proxy on a port (default 3900).
#        proxy.sh stop [port]
# Extra variables override the defaults, e.g.: proxy.sh start 3901 IPP_TAG_GUARD=0
source "$(dirname "$0")/env.sh"
cmd="${1:?start|stop}"; port="${2:-3900}"; shift $(($# < 2 ? $# : 2))
pidfile="$E2E_DIR/proxy-$port.pid"; log="$E2E_DIR/proxy-$port.log"
bin="$REPO/target/debug/immich-public-proxy-rs"

stop() {
  [ -f "$pidfile" ] || return 0
  local pid; pid="$(cat "$pidfile")"
  # The pid may have been reused, so only kill our own binary.
  if [[ "$(readlink "/proc/$pid/exe" 2>/dev/null)" == "$bin"* ]]; then
    kill "$pid"
    for _ in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
  fi
  rm -f "$pidfile"
}

case "$cmd" in
  stop) stop ;;
  start)
    (cd "$REPO" && cargo build 2>&1 | tail -1)
    stop
    # Not a test connection: under WSL2 those can hang for 2 minutes on a closed port.
    if [ -n "$(ss -Hltn "sport = :$port")" ]; then echo "port $port is already in use"; exit 1; fi
    cd "$REPO"
    setsid env IMMICH_URL="$IMMICH" IPP_BIND_ADDR="127.0.0.1:$port" RUST_LOG=info NO_COLOR=1 IPP_TRUST_PROXY=1 \
      IMMICH_API_KEY="$(jq -r .admin_key "$E2E_DIR/state.json")" \
      IMMICH_API_KEY_UPLOAD_USER="$(jq -r .upload_key "$E2E_DIR/state.json")" \
      "$@" "$bin" >"$log" 2>&1 </dev/null &
    echo $! >"$pidfile"
    for _ in $(seq 1 50); do curl -sf -m 2 "http://127.0.0.1:$port/healthz" >/dev/null && { echo "proxy: http://127.0.0.1:$port (log: $log)"; exit 0; }; sleep 0.2; done
    tail -20 "$log"; exit 1 ;;
  *) echo "unknown command: $cmd"; exit 1 ;;
esac
