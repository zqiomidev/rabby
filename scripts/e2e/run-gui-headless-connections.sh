#!/usr/bin/env bash
# Run the gpui-kit headless connections UI tests.
# Usage: bash scripts/e2e/run-gui-headless-connections.sh [test-filter] [extra cargo-test args...]
# Each worktree builds into its own target/; the tests serialize internally.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
FILTER="${1:-connections_ui_tests}"
shift || true

cd "$ROOT"
cargo test -p rabby-gui --lib --features gpu-test "$FILTER" -- --nocapture --test-threads=1 "$@"
