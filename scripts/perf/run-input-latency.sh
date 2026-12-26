#!/usr/bin/env bash
# Input / echo latency benchmark (docs/02 §5.6, docs/10 §8).
#
# Covers the full Core -> PTY -> JSON IPC -> GUI paint path and the optional
# shared-memory data plane:
#   1. Core + real local PTY + real JSON IPC: typing "ll" per keystroke
#      (first-key->first-visible, first-key->all-visible, second-key->all-visible,
#      session.input RPC round-trip; p50/p95/p99/max over 30 iterations).
#   2. Optional SHM data plane vs JSON bulk output (1200-line `type`, Windows):
#      elapsed time, delta count, IPC wire bytes vs shared-memory payload bytes.
#   3. Real GUI (Windows desktop): real window + real keystrokes via SendInput +
#      real GPUI paint; opt-in probe records input/delta/paint timestamps. Also
#      verifies CLI background mode does not change Core focus, GUI active tab or
#      OS foreground window. Runs once with JSON Core and once with --data-plane shm.
#
# Usage (from repo root, Windows Git Bash):
#   bash scripts/perf/run-input-latency.sh
# Env:
#   RUN_GUI=0        skip the real desktop GUI measurement
#   RUN_GUI_SHM=0    only run GUI with default JSON Core data plane
#   GUI_ITERATIONS=20
# Build prerequisites: cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui
set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT" || exit 1
FAIL=0

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *) IS_WINDOWS=0 ;;
esac

step() {
  local title="$1"; shift
  echo "== $title"
  local log
  log="$(mktemp "${TMPDIR:-/tmp}/dotterm-latency.XXXXXX.log")"
  if "$@" >"$log" 2>&1; then
    grep -E "PERF |^test result" "$log" | sed 's/^/  /'
  else
    grep -E "PERF |^test result|panicked|FAILED|error" "$log" | sed 's/^/  /'
    echo "FAIL  $title"
    FAIL=$((FAIL + 1))
  fi
  rm -f "$log"
}

step "Core + PTY + JSON IPC: ll typing latency (p50/p95/p99/max)" \
  cargo test -p dotterm-core --bin dotterm-core perf_input_latency -- --ignored --nocapture --test-threads=1

if [ "$IS_WINDOWS" = "1" ]; then
  step "JSON IPC vs shared-memory data plane: bulk 1200-line output" \
    cargo test -p dotterm-core --bin dotterm-core perf_data_plane -- --ignored --nocapture --test-threads=1
fi

if [ "$IS_WINDOWS" = "1" ] && [ "${RUN_GUI:-1}" = "1" ]; then
  ITER="${GUI_ITERATIONS:-20}"
  echo "== GUI real-window input latency (JSON data plane, iterations=$ITER)"
  if ! powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-gui-input-latency.ps1 \
      -Iterations "$ITER" -CoreDataPlane json -ArtifactDir "$ROOT/target/gui-latency-json" 2>&1 | tee "$ROOT/target/gui-latency-json.out" | grep -E "PERF |  first_key|  second_key|  gui_input|  paint_|  script_send|  background CHECK|  core metrics|FAILED|skipped"; then
    echo "FAIL  GUI JSON latency"
    FAIL=$((FAIL + 1))
  fi
  if grep -q "FAILED" "$ROOT/target/gui-latency-json.out"; then
    FAIL=$((FAIL + 1))
  fi
  if [ "${RUN_GUI_SHM:-1}" = "1" ]; then
    echo "== GUI real-window input latency (shared-memory data plane, iterations=$ITER)"
    if ! powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-gui-input-latency.ps1 \
        -Iterations "$ITER" -CoreDataPlane shm -ArtifactDir "$ROOT/target/gui-latency-shm" 2>&1 | tee "$ROOT/target/gui-latency-shm.out" | grep -E "PERF |  first_key|  second_key|  gui_input|  paint_|  script_send|  background CHECK|  core metrics|FAILED|skipped"; then
      echo "FAIL  GUI shm latency"
      FAIL=$((FAIL + 1))
    fi
    if grep -q "FAILED" "$ROOT/target/gui-latency-shm.out"; then
      FAIL=$((FAIL + 1))
    fi
  fi
else
  echo "== GUI real-window latency: SKIP (Windows desktop only or RUN_GUI=0)"
fi

echo "== Input latency summary: FAIL=$FAIL"
[ "$FAIL" = "0" ] || exit 1
echo "INPUT LATENCY BENCHMARK PASSED"
