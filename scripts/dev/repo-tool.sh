#!/usr/bin/env sh
# Run repository tool crates (rabby-docs / rabby-i18n / rabby-guard) from a
# prebuilt local cache under .deps/bin, rebuilding only when sources changed.
#
# Why: pre-commit used `cargo run` directly, so every commit built/waited on the
# shared Cargo target dir lock held by parallel worktrees and could hang until
# the caller timed out. Cached binaries keep hooks fast and lock-free.
#
# Usage:
#   sh scripts/dev/repo-tool.sh <package> [tool args...]
#   sh scripts/dev/repo-tool.sh --build-only <package>...
#
# Env:
#   RABBY_TOOL_CACHE    cache dir (default <root>/.deps/bin)
#   CARGO_TARGET_DIR    Cargo target dir override (default: repo config)
set -eu

root="$(git rev-parse --show-toplevel)"
cache="${RABBY_TOOL_CACHE:-$root/.deps/bin}"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) ext=".exe" ;;
  *) ext="" ;;
esac

resolve_target_dir() {
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    printf '%s\n' "$CARGO_TARGET_DIR"
    return
  fi
  target=""
  cfg="$root/.cargo/config.toml"
  if [ -f "$cfg" ]; then
    target="$(sed -n 's/^[[:space:]]*target-dir[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$cfg" | head -n 1)"
  fi
  if [ -z "$target" ] && [ -d "D:/Workplace/Codes/.cargo-target" ]; then
    target="D:/Workplace/Codes/.cargo-target"
  fi
  if [ -z "$target" ]; then
    target="$root/target"
  fi
  printf '%s\n' "$target"
}

# Returns 0 when the cached binary is missing or older than any tool/crate
# source file (or workspace manifest), 1 when it is safe to run as-is.
is_stale() {
  pkg="$1"
  bin="$cache/$pkg$ext"
  [ -x "$bin" ] || return 0
  src="$root/tools/${pkg#rabby-}"
  newer="$(find "$src" "$root/crates" "$root/Cargo.toml" "$root/Cargo.lock" \
    -type f -newer "$bin" -print -quit 2>/dev/null || true)"
  [ -n "$newer" ]
}

ensure_built() {
  pkg="$1"
  if ! is_stale "$pkg"; then
    return 0
  fi
  bin="$cache/$pkg$ext"
  echo "[repo-tool] building $pkg (cache missing or stale)..." >&2
  bash "$root/scripts/dev/cargo-parallel.sh" build --quiet -p "$pkg"
  built="$(resolve_target_dir)/debug/$pkg$ext"
  if [ ! -f "$built" ]; then
    echo "[repo-tool] built binary not found: $built" >&2
    exit 1
  fi
  mkdir -p "$cache"
  cp "$built" "$bin.tmp.$$"
  mv -f "$bin.tmp.$$" "$bin"
}

if [ "${1:-}" = "--build-only" ]; then
  shift
  if [ "$#" -eq 0 ]; then
    echo "usage: repo-tool.sh --build-only <package>..." >&2
    exit 2
  fi
  for pkg in "$@"; do
    ensure_built "$pkg"
  done
  exit 0
fi

pkg="${1:-}"
if [ -z "$pkg" ]; then
  echo "usage: repo-tool.sh <package> [tool args...]" >&2
  exit 2
fi
shift
ensure_built "$pkg"
exec "$cache/$pkg$ext" "$@"
