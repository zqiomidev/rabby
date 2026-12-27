#!/usr/bin/env bash
# Run cargo safely from parallel worktrees sharing D:/Workplace/Codes/.cargo-target.
#
# Problem: all worktrees share one Cargo target dir. Cargo's freshness check can
# reuse a binary built from another worktree (same package path/metadata), and
# concurrent builds/leftover executable locks corrupt or block results.
#
# This wrapper:
#   1. Takes an atomic shared lock (D:/Workplace/Codes/.cargo-build.lock) so
#      wrapped cargo invocations from parallel slots serialize.
#   2. If the target dir was last used by a different worktree or commit, it
#      touches all workspace .rs files so Cargo reliably rebuilds workspace
#      crates for the current checkout (registry dependency artifacts stay).
#   3. Releases the lock on exit and preserves cargo's exit status.
#
# Usage:
#   bash scripts/dev/cargo-parallel.sh test -p dotterm-gui --lib
#   DOTTERM_SKIP_TOUCH=1 bash scripts/dev/cargo-parallel.sh check -p dotterm-gui
#
# Env:
#   CARGO_TARGET_DIR          target dir (default D:/Workplace/Codes/.cargo-target)
#   DOTTERM_CARGO_LOCK        lock dir (default D:/Workplace/Codes/.cargo-build.lock)
#   DOTTERM_CARGO_LOCK_TIMEOUT seconds to wait for lock (default 1800)
#   DOTTERM_SKIP_TOUCH=1      do not touch source files when stamp changes
set -euo pipefail

if [ "$#" -eq 0 ]; then
  echo "usage: bash scripts/dev/cargo-parallel.sh <cargo args...>" >&2
  exit 2
fi

ROOT="$(git rev-parse --show-toplevel)"
TARGET_DIR="${CARGO_TARGET_DIR:-D:/Workplace/Codes/.cargo-target}"
LOCK="${DOTTERM_CARGO_LOCK:-D:/Workplace/Codes/.cargo-build.lock}"
TIMEOUT="${DOTTERM_CARGO_LOCK_TIMEOUT:-1800}"

mkdir -p "$TARGET_DIR"
STAMP="$TARGET_DIR/.worktree-stamp"

if ! mkdir "$LOCK" 2>/dev/null; then
  deadline=$(( $(date +%s) + TIMEOUT ))
  while ! mkdir "$LOCK" 2>/dev/null; do
    if [ "$(date +%s)" -ge "$deadline" ]; then
      echo "cargo-parallel.sh: timeout waiting for lock $LOCK (owner: $(cat "$LOCK/owner" 2>/dev/null || echo unknown))" >&2
      exit 1
    fi
    sleep 2
  done
fi
printf 'pid=%s root=%s args=%s\n' "$$" "$ROOT" "$*" > "$LOCK/owner" 2>/dev/null || true
cleanup() { rm -rf "$LOCK" 2>/dev/null || true; }
trap cleanup EXIT INT TERM

commit="$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo unknown)"
stamp_val="$ROOT@$commit"
prev="$(cat "$STAMP" 2>/dev/null || true)"
if [ "$prev" != "$stamp_val" ] && [ "${DOTTERM_SKIP_TOUCH:-0}" != "1" ]; then
  echo "cargo-parallel.sh: shared target last used by '${prev:-none}', refreshing workspace source timestamps for $stamp_val" >&2
  for dir in "$ROOT/apps" "$ROOT/crates" "$ROOT/tools" "$ROOT/examples"; do
    [ -d "$dir" ] || continue
    find "$dir" -name '*.rs' -print0 2>/dev/null | xargs -0 touch 2>/dev/null || true
  done
  printf '%s\n' "$stamp_val" > "$STAMP"
fi

cd "$ROOT"
set +e
cargo "$@"
status=$?
set -e
exit "$status"
