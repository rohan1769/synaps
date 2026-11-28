#!/usr/bin/env bash
# Spike M1.0(d): Qdrant as a loopback-only, supervised sidecar.
# Measures: startup→/readyz time, idle RSS, RSS + query latency after N points, loopback-only binding.
# Usage: bash spikes/qdrant-sidecar/run.sh [N_POINTS=50000] [DIMS=384] [PROFILE=default|lowmem|tuned]
set -euo pipefail

QDRANT_VERSION="v1.20.2"
N="${1:-50000}"
DIMS="${2:-384}"
PROFILE="${3:-default}"
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="${XDG_CACHE_HOME:-$HOME/.cache}/synapse-spikes/qdrant"
mkdir -p "$WORK"

# Mirror all output into a results file so it can be reviewed afterwards.
RESULTS="$HERE/results-${N}x${DIMS}-${PROFILE}-$(date +%Y%m%d-%H%M%S).txt"
exec > >(tee "$RESULTS") 2>&1
echo "Synapse Qdrant spike [$PROFILE] — $(date -Is) — host $(uname -sr), $(nproc) cores, $(free -h | awk '/Mem:/{print $2}') RAM"
BIN="$WORK/qdrant-$QDRANT_VERSION"

if [[ ! -x "$BIN" ]]; then
  echo "Downloading Qdrant $QDRANT_VERSION ..."
  curl -fsSL -o "$WORK/q.tgz" \
    "https://github.com/qdrant/qdrant/releases/download/$QDRANT_VERSION/qdrant-x86_64-unknown-linux-gnu.tar.gz"
  tar -xzf "$WORK/q.tgz" -C "$WORK" qdrant && mv "$WORK/qdrant" "$BIN" && rm "$WORK/q.tgz"
fi

# Pick two free loopback ports
read -r HTTP_PORT GRPC_PORT < <(python3 -c '
import socket
s=[socket.socket() for _ in range(2)]
[x.bind(("127.0.0.1",0)) for x in s]
print(*[x.getsockname()[1] for x in s])')

rm -rf "$WORK/storage" "$WORK/tmp" "$WORK/snapshots"
cat > "$WORK/config.yaml" <<EOF
log_level: WARN
telemetry_disabled: true
storage:
  storage_path: $WORK/storage
  snapshots_path: $WORK/snapshots
  temp_path: $WORK/tmp
  optimizers:
    max_optimization_threads: 1
$( [[ "$PROFILE" == tuned ]] && printf '  performance:\n    max_search_threads: 2\n' )
service:
$( [[ "$PROFILE" == tuned ]] && printf '  max_workers: 2\n' )
  host: 127.0.0.1
  http_port: $HTTP_PORT
  grpc_port: $GRPC_PORT
  enable_cors: false
EOF

API_KEY="$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')"
export QDRANT__SERVICE__API_KEY="$API_KEY"   # env var, never argv

# start_qdrant: launches Qdrant on the configured storage and waits for /readyz.
start_qdrant() {
  local start; start=$(date +%s.%N)
  "$BIN" --config-path "$WORK/config.yaml" >> "$WORK/qdrant.log" 2>&1 &
  QPID=$!
  trap 'kill -TERM $QPID 2>/dev/null; wait $QPID 2>/dev/null || true' EXIT
  until curl -fs -H "api-key: $API_KEY" "http://127.0.0.1:$HTTP_PORT/readyz" >/dev/null 2>&1; do
    kill -0 $QPID 2>/dev/null || { echo "Qdrant exited:"; cat "$WORK/qdrant.log"; exit 1; }
    sleep 0.02
  done
  echo "startup_to_readyz_ms=$(python3 -c "print(round(($(date +%s.%N)-$start)*1000))") pid=$QPID"
}

stop_qdrant() {
  local t0; t0=$(date +%s.%N)
  kill -TERM $QPID; wait $QPID 2>/dev/null || true
  trap - EXIT
  echo "shutdown_ms=$(python3 -c "print(round(($(date +%s.%N)-$t0)*1000))")"
}

echo "=== phase 1: empty start, security checks, bulk load ==="
start_qdrant
echo "Qdrant $("$BIN" --version 2>/dev/null | head -1) http=$HTTP_PORT grpc=$GRPC_PORT"
echo "idle_mem: $(awk '/^(VmRSS|RssAnon|RssFile):/{printf "%s=%dMB ", $1, $2/1024}' /proc/$QPID/status)"
echo "--- binding check (expect only 127.0.0.1) ---"
ss -ltnp 2>/dev/null | grep "pid=$QPID" || ss -ltn | grep -E ":($HTTP_PORT|$GRPC_PORT) "
echo "unauthenticated request status (expect 401/403): $(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$HTTP_PORT/collections")"
python3 -I "$HERE/bench.py" "$HTTP_PORT" "$API_KEY" "$N" "$DIMS" "$QPID" "$PROFILE" load
stop_qdrant

echo "=== phase 2: restart on existing index (daily-use steady state) ==="
start_qdrant
python3 -I "$HERE/bench.py" "$HTTP_PORT" "$API_KEY" "$N" "$DIMS" "$QPID" "$PROFILE" steady
stop_qdrant
du -sh "$WORK/storage" | awk '{print "storage_on_disk=" $1}'
echo
echo "Results saved to $RESULTS"
