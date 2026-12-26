#!/usr/bin/env bash
# Assemble the Windows Dotterm installation layout (docs/10-naming-and-packaging.md):
#   dist/Dotterm/
#     dotterm-gui.exe
#     dotterm-core.exe
#     bin/dotterm.exe
#     .portable            # explicit portable marker (data/ lives next to the exes)
#     LICENSE / README.md (when present)
#
# Runtime data (profiles/logs/state/plugins) is stored in `<install-root>/data/`
# when the install directory is writable (portable layout); read-only installs
# (e.g. Program Files) fall back to the per-user data directory. Override with
# DOTTERM_DATA_DIR or DOTTERM_PORTABLE=0/1.
#
# Usage: bash scripts/packaging/package-windows.sh [--debug]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PROFILE="release"
if [ "${1:-}" = "--debug" ]; then PROFILE="debug"; fi
# Respect CARGO_TARGET_DIR or a `.cargo/config.toml` `target-dir` (shared target).
TARGET_ROOT="${CARGO_TARGET_DIR:-}"
if [ -z "$TARGET_ROOT" ] && [ -f "$ROOT/.cargo/config.toml" ]; then
  TARGET_ROOT="$(sed -n 's/^[[:space:]]*target-dir[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/.cargo/config.toml" | head -n 1)"
fi
if [ -n "$TARGET_ROOT" ]; then
  case "$TARGET_ROOT" in
    /*|[A-Za-z]:[\\/]*) ;;
    *) TARGET_ROOT="$ROOT/$TARGET_ROOT" ;;
  esac
  TARGET_DIR="$TARGET_ROOT/$PROFILE"
else
  TARGET_DIR="$ROOT/target/$PROFILE"
fi
DIST="$ROOT/dist/Dotterm"

cd "$ROOT"
if [ "$PROFILE" = "release" ]; then
  # Build non-GUI binaries separately from the GPUI app so Cargo feature
  # unification does not pull GUI-only features (gpui-pre enables
  # serde_json `preserve_order`/`raw_value`) into core/CLI. Measured ~0.6 MB
  # smaller shipped core+CLI; see docs/13-release-size-optimization.md.
  cargo build --release -p dotterm-cli -p dotterm-core
  cargo build --release -p dotterm-gui
else
  cargo build -p dotterm-cli -p dotterm-core -p dotterm-gui
fi

ext=""
if [ -f "$TARGET_DIR/dotterm-core.exe" ]; then ext=".exe"; fi

for f in "dotterm-core$ext" "dotterm-gui$ext" "dotterm$ext"; do
  if [ ! -f "$TARGET_DIR/$f" ]; then
    echo "missing build artifact: $TARGET_DIR/$f" >&2
    exit 2
  fi
done

rm -rf "$DIST"
mkdir -p "$DIST/bin"
cp "$TARGET_DIR/dotterm-gui$ext" "$DIST/dotterm-gui$ext"
cp "$TARGET_DIR/dotterm-core$ext" "$DIST/dotterm-core$ext"
cp "$TARGET_DIR/dotterm$ext" "$DIST/bin/dotterm$ext"
# Explicit portable marker: data/ is created under the install root on first run
# when writable; read-only locations (Program Files / read-only media) fall back
# to the per-user data directory automatically.
printf 'portable\n' > "$DIST/.portable"
[ -f "$ROOT/LICENSE" ] && cp "$ROOT/LICENSE" "$DIST/LICENSE" || true
[ -f "$ROOT/README.md" ] && cp "$ROOT/README.md" "$DIST/README.md" || true

echo "Packaged Dotterm -> $DIST"
find "$DIST" -maxdepth 3 -type f | sort
