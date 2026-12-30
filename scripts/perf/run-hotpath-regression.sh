#!/usr/bin/env bash
# Headless hot-path regression (槽位 6: triggers / middleware / logging /
# SFTP / config-sync / terminal-render / metrics).
#
# Runs deterministic equivalence, operation-count and boundary unit tests for
# the optimized hot paths. No wall-clock assertions, no real GUI, no long-lived
# daemon, no e2e: safe to run locally on any parallel worktree.
#
# Usage (from repo root):
#   bash scripts/perf/run-hotpath-regression.sh
#   RUN_GUI=1 bash scripts/perf/run-hotpath-regression.sh   # include GUI lib tests
set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT" || exit 1
FAIL=0

run() {
  local title="$1"; shift
  echo "== $title"
  local log
  log="$(mktemp "${TMPDIR:-/tmp}/rabby-hotpath.XXXXXX.log")"
  if "$@" >"$log" 2>&1; then
    grep -E "^running|^test result" "$log" | sed 's/^/  /'
  else
    grep -E "^test |^test result|panicked|FAILED|error" "$log" | tail -30 | sed 's/^/  /'
    echo "FAIL  $title"
    FAIL=$((FAIL + 1))
  fi
  rm -f "$log"
}

run "triggers + middleware (operation-count / equivalence / bounds)" \
  cargo test -p rabby-session --lib

run "session logging decode_chunk / jsonl equivalence" \
  cargo test -p rabby-logging --lib session::tests

run "SFTP pipelined READ window (order / EOF / error)" \
  cargo test -p rabby-adapter-ssh --lib sftp::pipeline::tests

run "config-sync WebDAV concurrent read + manifest hex" \
  cargo test -p rabby-config-sync --lib

run "terminal-render scroll signatures + search equivalence" \
  cargo test -p rabby-terminal-render --lib

run "core metrics rolling percentiles + queue depth" \
  cargo test -p rabby-core --bin rabby-daemon metrics::tests

if [ "${RUN_GUI:-0}" = "1" ]; then
  run "GUI shape cache (no-gpu lib)" \
    cargo test -p rabby-gui --no-default-features --lib terminal_element
fi

echo "== hot-path regression summary: FAIL=$FAIL"
[ "$FAIL" = "0" ] || exit 1
echo "HOT-PATH REGRESSION PASSED"
