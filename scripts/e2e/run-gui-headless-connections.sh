#!/usr/bin/env bash
# Run the gpui-kit headless connections UI tests.
# Usage: bash scripts/e2e/run-gui-headless-connections.sh [test-filter] [extra cargo-test args...]
# Serializes across worktrees that share the cargo target dir.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
LOCK="${DOTTERM_HEADLESS_TEST_LOCK_DIR:-/d/Workplace/Codes/.dotterm-cargo-gui-test.lock}"
FILTER="${1:-connections_ui_tests}"
shift || true

acquired=0
for _ in $(seq 1 900); do
  if mkdir "$LOCK" 2>/dev/null; then
    acquired=1
    break
  fi
  sleep 2
done
if [ "$acquired" != "1" ]; then
  echo "timed out waiting for shared cargo test lock: $LOCK" >&2
  exit 1
fi
cleanup() { rmdir "$LOCK" 2>/dev/null || true; }
trap cleanup EXIT

cd "$ROOT"
cargo test -p dotterm-gui --lib --features gpu-test "$FILTER" -- --nocapture --test-threads=1 "$@"
