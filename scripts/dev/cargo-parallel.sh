#!/usr/bin/env bash
# Run cargo in the current worktree with an isolated target directory.
#
# Every worktree now builds into its own `<worktree>/target` (Cargo's default;
# no `.cargo/config.toml` target-dir override). This wrapper keeps the
# documented parallel-slot commands working without sharing build artifacts or
# serializing across worktrees. Cargo's global download cache (`CARGO_HOME`,
# default `~/.cargo`) remains shared, so dependencies are not re-downloaded.
#
# Usage:
#   bash scripts/dev/cargo-parallel.sh test -p rabby-gui --lib
#   bash scripts/dev/cargo-parallel.sh check -p rabby-gui
#
# Env:
#   CARGO_TARGET_DIR   optional explicit target dir (default: <worktree>/target)
set -euo pipefail

if [ "$#" -eq 0 ]; then
  echo "usage: bash scripts/dev/cargo-parallel.sh <cargo args...>" >&2
  exit 2
fi

ROOT="$(git rev-parse --show-toplevel)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

cd "$ROOT"
exec cargo "$@"
