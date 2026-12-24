#!/usr/bin/env bash
# Assemble the Windows Dotterm installation layout (docs/14-naming-and-packaging.md):
#   dist/Dotterm/
#     dotterm-gui.exe
#     dotterm-core.exe
#     bin/dotterm.exe
#     LICENSE / README.md (when present)
#
# Usage: bash scripts/packaging/package-windows.sh [--debug]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PROFILE="release"
if [ "${1:-}" = "--debug" ]; then PROFILE="debug"; fi
TARGET_DIR="$ROOT/target/$PROFILE"
DIST="$ROOT/dist/Dotterm"

cd "$ROOT"
if [ "$PROFILE" = "release" ]; then
  cargo build --release -p dotterm-cli -p dotterm-core -p dotterm-gui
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
[ -f "$ROOT/LICENSE" ] && cp "$ROOT/LICENSE" "$DIST/LICENSE" || true
[ -f "$ROOT/README.md" ] && cp "$ROOT/README.md" "$DIST/README.md" || true

echo "Packaged Dotterm -> $DIST"
find "$DIST" -maxdepth 3 -type f | sort
