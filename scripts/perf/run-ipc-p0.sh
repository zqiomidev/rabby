#!/usr/bin/env bash
# IPC P0 performance measurements (docs/02 §5.6, docs/10 §8).
#
# Measures real numbers from the in-process perf tests and prints them; the
# tests themselves assert the acceptance gates:
#   - delta frame bytes + JSON encode/decode time (per frame stats)
#   - snapshot bytes vs 8-row slice max bytes
#   - hidden-session delta filtering + bounded queue drop/resync
#   - 100k lines scrolling: coalescing merge ratio, frame p95 <= 16 ms, >= 60 fps
#   - 1M lines scrollback memory: growth / per-session RSS <= 16 MiB
#
# Run from repo root (Windows Git Bash or Unix):
#   bash scripts/perf/run-ipc-p0.sh
# Debug build numbers are conservative; `CARGO_PROFILE=release` is not wired
# in on purpose so the script matches `cargo test` CI commands.
set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT" || exit 1
FAIL=0

step() {
  local title="$1"; shift
  echo "== $title"
  local log
  log="$(mktemp "${TMPDIR:-/tmp}/dotterm-ipc-p0.XXXXXX.log")"
  if "$@" >"$log" 2>&1; then
    grep -E "PERF |^test result" "$log" | sed 's/^/  /'
  else
    grep -E "PERF |^test result|panicked|FAILED|error" "$log" | sed 's/^/  /'
    echo "FAIL  $title"
    FAIL=$((FAIL + 1))
  fi
  rm -f "$log"
}

step "IPC transport + snapshot + backpressure (dotterm-core)" \
  cargo test -p dotterm-core --bin dotterm-core perf_ipc_p0 -- --ignored --nocapture --test-threads=1

step "Scrollback memory 1M lines (dotterm-terminal-model)" \
  cargo test -p dotterm-terminal-model perf_scrollback -- --ignored --nocapture --test-threads=1

step "GUI 100k scrolling frame p95 / coalescing (dotterm-gui, no-gpu)" \
  cargo test -p dotterm-gui --no-default-features perf_gui_scroll -- --ignored --nocapture --test-threads=1

step "Profile editor 10k lines (dotterm-gui, no-gpu)" \
  cargo test -p dotterm-gui --no-default-features perf_editor_10k -- --ignored --nocapture --test-threads=1

echo "== IPC P0 perf summary: FAIL=$FAIL"
[ "$FAIL" = "0" ] || exit 1
echo "IPC P0 PERF PASSED"
