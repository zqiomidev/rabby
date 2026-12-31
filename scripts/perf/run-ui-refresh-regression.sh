#!/usr/bin/env bash
# Headless UI refresh-rate / repaint-gating regression (槽位 6).
#
# Deterministic, wall-clock-free unit tests for the frame pacing / repaint
# gating logic behind scripts/perf/run-gui-refresh-rate.ps1:
#   - FrameCoalescer merging / caps / leading-edge flush delay
#   - delta flush repaint gate (non-active session deltas must not repaint)
#   - opt-in perf probe (frame / notify / paint JSONL extensions, disabled cost)
#   - cursor blink repaint gate (idle / settings without preview / font preview)
#   - status bar stats poll gate (unchanged samples must not repaint)
#   - terminal-render frame cache: dirty-row minimal rebuild / cursor-only reuse
#
# No real GUI window, no Core/daemon, no e2e lock required. Safe for CI and
# parallel worktrees.
#
# Usage (from repo root):
#   bash scripts/perf/run-ui-refresh-regression.sh
# Env:
#   RABBY_UI_REFRESH_NO_GPU=1  run only --no-default-features GUI tests
#                              (frame_pipeline/perf_probe); GPU gated tests are
#                              reported as SKIP.
#   RABBY_UI_REFRESH_SKIP_RENDER=1  skip rabby-terminal-render tests.
set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT" || exit 1
FAIL=0
PASS=0
SKIP=0

run() {
  local title="$1"; shift
  echo "== $title"
  local log
  log="$(mktemp "${TMPDIR:-/tmp}/rabby-ui-refresh.XXXXXX.log")"
  if "$@" >"$log" 2>&1; then
    grep -E "^running|^test result|tests? passed" "$log" | sed 's/^/  /'
    PASS=$((PASS + 1))
  else
    grep -E "^test |^test result|panicked|FAILED|error" "$log" | tail -30 | sed 's/^/  /'
    echo "FAIL  $title"
    FAIL=$((FAIL + 1))
  fi
  rm -f "$log"
}

if [ "${RABBY_UI_REFRESH_NO_GPU:-0}" = "1" ]; then
  echo "== NOTE: RABBY_UI_REFRESH_NO_GPU=1, GPU-gated GUI tests reported as SKIP"
  SKIP=$((SKIP + 2))
  run "frame_pipeline: coalescer / leading-edge delay / delta repaint gate (no-gpu lib)" \
    cargo test -p rabby-gui --no-default-features --lib frame_pipeline::tests
  run "perf_probe: frame/notify/paint JSONL probe (no-gpu lib)" \
    cargo test -p rabby-gui --no-default-features --lib perf_probe::tests
else
  run "frame_pipeline: coalescer / leading-edge delay / delta repaint gate" \
    cargo test -p rabby-gui --lib frame_pipeline::tests
  run "perf_probe: frame/notify/paint JSONL probe" \
    cargo test -p rabby-gui --lib perf_probe::tests
  run "cursor blink repaint gate (idle / settings / font preview)" \
    cargo test -p rabby-gui --lib cursor_blink_only_animates_when_a_terminal_cursor_is_visible
  run "status bar stats poll gate (unchanged sample does not repaint)" \
    cargo test -p rabby-gui --lib stats_view_computes_rates_from_cumulative_samples
fi

if [ "${RABBY_UI_REFRESH_SKIP_RENDER:-0}" = "1" ]; then
  echo "SKIP  rabby-terminal-render frame cache tests (RABBY_UI_REFRESH_SKIP_RENDER=1)"
  SKIP=$((SKIP + 1))
else
  run "terminal-render: frame cache dirty-row minimal rebuild / cursor-only reuse" \
    cargo test -p rabby-terminal-render --lib
fi

echo "== ui refresh regression summary: PASS=$PASS FAIL=$FAIL SKIP=$SKIP"
if [ "$FAIL" != "0" ]; then
  exit 1
fi
echo "UI REFRESH REGRESSION PASSED"
