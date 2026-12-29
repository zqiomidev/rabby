#!/usr/bin/env bash
# Build Windows Rabby distribution artifacts (docs/09-naming-and-packaging.md):
#
#   dist/Rabby-<version>-windows-x64-setup.exe     # per-user NSIS installer
#   dist/Rabby-<version>-windows-x64-portable.zip  # portable layout with `.portable`
#   dist/SHA256SUMS.txt
#
# Staging directories (kept for inspection, both ignored via /dist/):
#   dist/installer/Rabby/  install layout WITHOUT `.portable` (input to NSIS)
#   dist/portable/Rabby/   portable layout WITH `.portable` (zipped)
#
# Layout of both forms (docs/09 §2):
#   Rabby/
#     rabby-gui.exe        # GUI; desktop/Start Menu shortcuts target this
#     rabby-daemon.exe       # Core daemon (not on PATH)
#     bin/rabby.exe        # CLI; the only binary added to PATH by the installer
#     .portable              # portable ZIP only (selects <install-root>/data)
#     LICENSE / README.md    # when present in the repository root
#
# Data directory semantics:
#   - installed build (no `.portable`): %APPDATA%\rabby (Roaming AppData)
#   - portable build (`.portable`):     <install-root>/data
#   - RABBY_DATA_DIR still wins; RABBY_PORTABLE=0 disables portable mode.
#
# Prerequisites:
#   - Rust toolchain (cargo); release builds compile CLI/Core and GUI separately
#     so feature unification does not pull GUI-only features into core/CLI.
#   - NSIS 3 (`makensis`) for the installer, unless `--portable-only` is used.
#     Detected via $MAKENSIS, PATH, the Tauri-bundled NSIS under
#     %LOCALAPPDATA%\tauri\NSIS-*, or the standard Program Files locations.
#     Install with `winget install --id NSIS.NSIS -e` if missing.
#   - PowerShell (Windows PowerShell 5.1+) for the portable ZIP when `zip` is
#     unavailable; also used at install/uninstall time by NSIS to update PATH.
#
# Usage:
#   bash scripts/packaging/package-windows.sh [--debug] [--portable-only] [--skip-build]
#
# Options:
#   --debug           package target/debug binaries instead of release
#   --portable-only   only build the portable ZIP (skip NSIS installer)
#   --skip-build      reuse already-built binaries in the target directory
#
# Env:
#   CARGO_TARGET_DIR            shared target root (default: .cargo/config.toml)
#   MAKENSIS                    explicit path to makensis(.exe)
#   RABBY_USE_CARGO_PARALLEL  set to 1 to run cargo through
#                               scripts/dev/cargo-parallel.sh (repo parallel slots)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PROFILE="release"
PORTABLE_ONLY="0"
SKIP_BUILD="0"

usage() {
  sed -n '2,/^set -euo pipefail$/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --debug) PROFILE="debug" ;;
    --portable-only) PORTABLE_ONLY="1" ;;
    --skip-build) SKIP_BUILD="1" ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1 (try --help)" >&2; exit 2 ;;
  esac
  shift
done

# Workspace version from root Cargo.toml [workspace.package].
VERSION="$(awk '
  /^\[workspace\.package\]/ { in_pkg = 1; next }
  /^\[/ { in_pkg = 0 }
  in_pkg && /^[[:space:]]*version[[:space:]]*=/ {
    line = $0
    sub(/^[^=]*=[[:space:]]*"/, "", line)
    sub(/".*$/, "", line)
    print line
    exit
  }
' "$ROOT/Cargo.toml")"
if [ -z "$VERSION" ]; then
  echo "error: could not read [workspace.package] version from $ROOT/Cargo.toml" >&2
  exit 2
fi
# NSIS VIProductVersion needs four numeric fields.
if [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  VERSION4="${VERSION}.0"
elif [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  VERSION4="$VERSION"
else
  VERSION4="0.0.0.0"
fi
ARCH="x64"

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
DIST_ROOT="$ROOT/dist"
SETUP_NAME="Rabby-${VERSION}-windows-${ARCH}-setup.exe"
ZIP_NAME="Rabby-${VERSION}-windows-${ARCH}-portable.zip"
SETUP_OUT="$DIST_ROOT/$SETUP_NAME"
ZIP_OUT="$DIST_ROOT/$ZIP_NAME"

find_makensis() {
  if [ -n "${MAKENSIS:-}" ]; then
    if [ -x "$MAKENSIS" ] || command -v "$MAKENSIS" >/dev/null 2>&1; then
      command -v "$MAKENSIS" >/dev/null 2>&1 && { command -v "$MAKENSIS"; return 0; }
      printf '%s\n' "$MAKENSIS"; return 0
    fi
    echo "error: MAKENSIS=$MAKENSIS is not executable" >&2
    return 1
  fi
  if command -v makensis >/dev/null 2>&1; then
    command -v makensis; return 0
  fi
  local local_app="${LOCALAPPDATA:-}"
  if [ -n "$local_app" ]; then
    local base candidate
    base="$(printf '%s' "$local_app" | sed 's#\\#/#g')"
    for candidate in "$base"/tauri/NSIS-*/makensis.exe "$base"/tauri/NSIS-*/Bin/makensis.exe; do
      if [ -x "$candidate" ]; then
        printf '%s\n' "$candidate"
        return 0
      fi
    done
  fi
  for candidate in \
    "/c/Program Files (x86)/NSIS/makensis.exe" \
    "/c/Program Files/NSIS/makensis.exe" \
    "/c/Program Files (x86)/NSIS/makensis" \
    "/c/Program Files/NSIS/makensis"; do
    if [ -x "$candidate" ]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  return 1
}

MAKENSIS_BIN=""
if [ "$PORTABLE_ONLY" != "1" ]; then
  if ! MAKENSIS_BIN="$(find_makensis)"; then
    echo "error: NSIS makensis was not found (required for the setup installer)." >&2
    echo "  Install it with: winget install --id NSIS.NSIS -e" >&2
    echo "  or download NSIS 3.x from https://nsis.sourceforge.io and set MAKENSIS=/path/to/makensis." >&2
    echo "  Use --portable-only to build only the portable ZIP without NSIS." >&2
    exit 3
  fi
fi

cd "$ROOT"

build_cargo() {
  if [ "${RABBY_USE_CARGO_PARALLEL:-0}" = "1" ] && [ -f "$ROOT/scripts/dev/cargo-parallel.sh" ]; then
    bash "$ROOT/scripts/dev/cargo-parallel.sh" "$@"
  else
    cargo "$@"
  fi
}

if [ "$SKIP_BUILD" != "1" ]; then
  if [ "$PROFILE" = "release" ]; then
    # Build non-GUI binaries separately from the GPUI app so Cargo feature
    # unification does not pull GUI-only features (gpui-pre enables
    # serde_json `preserve_order`/`raw_value`) into core/CLI. Measured ~0.6 MB
    # smaller shipped core+CLI.
    build_cargo build --release -p rabby-cli -p rabby-core
    build_cargo build --release -p rabby-gui
  else
    build_cargo build -p rabby-cli -p rabby-core -p rabby-gui
  fi
fi

ext=""
if [ -f "$TARGET_DIR/rabby-daemon.exe" ]; then ext=".exe"; fi

for f in "rabby-daemon$ext" "rabby-gui$ext" "rabby$ext"; do
  if [ ! -f "$TARGET_DIR/$f" ]; then
    echo "missing build artifact: $TARGET_DIR/$f (build the workspace first or drop --skip-build)" >&2
    exit 2
  fi
done

stage_layout() {
  local dest="$1"
  mkdir -p "$dest/bin"
  cp "$TARGET_DIR/rabby-gui$ext" "$dest/rabby-gui$ext"
  cp "$TARGET_DIR/rabby-daemon$ext" "$dest/rabby-daemon$ext"
  cp "$TARGET_DIR/rabby$ext" "$dest/bin/rabby$ext"
  if [ -f "$ROOT/LICENSE" ]; then cp "$ROOT/LICENSE" "$dest/LICENSE"; fi
  if [ -f "$ROOT/README.md" ]; then cp "$ROOT/README.md" "$dest/README.md"; fi
}

# Clean old artifacts so stale versions never linger.
rm -rf "$DIST_ROOT"
mkdir -p "$DIST_ROOT"

INSTALL_STAGE="$DIST_ROOT/installer/Rabby"
PORTABLE_STAGE="$DIST_ROOT/portable/Rabby"
# Installer layout deliberately has no `.portable` marker -> Roaming AppData.
stage_layout "$INSTALL_STAGE"
# Portable layout carries `.portable` -> <install-root>/data on first run.
stage_layout "$PORTABLE_STAGE"
printf 'portable\n' > "$PORTABLE_STAGE/.portable"

# Portable ZIP (top-level Rabby/ directory).
if command -v zip >/dev/null 2>&1; then
  (cd "$DIST_ROOT/portable" && zip -qr -X "$ZIP_OUT" Rabby)
else
  PS_BIN="$(command -v powershell.exe || command -v powershell || true)"
  if [ -z "$PS_BIN" ]; then
    echo "error: neither 'zip' nor 'powershell' is available to create $ZIP_NAME" >&2
    exit 3
  fi
  if command -v cygpath >/dev/null 2>&1; then
    ZIP_SRC_WIN="$(cygpath -w "$PORTABLE_STAGE")"
    ZIP_OUT_WIN="$(cygpath -w "$ZIP_OUT")"
  else
    ZIP_SRC_WIN="$PORTABLE_STAGE"
    ZIP_OUT_WIN="$ZIP_OUT"
  fi
  # Add entries explicitly with forward-slash names: .NET Framework's
  # CreateFromDirectory writes backslash entry names, which non-Windows unzip
  # tools treat as literal characters.
  RABBY_ZIP_SRC="$ZIP_SRC_WIN" RABBY_ZIP_OUT="$ZIP_OUT_WIN" RABBY_ZIP_TOP="Rabby" "$PS_BIN" -NoProfile -NonInteractive -Command '
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$src = $env:RABBY_ZIP_SRC
$top = $env:RABBY_ZIP_TOP
$zip = [System.IO.Compression.ZipFile]::Open($env:RABBY_ZIP_OUT, [System.IO.Compression.ZipArchiveMode]::Create)
try {
  $files = Get-ChildItem -LiteralPath $src -Recurse -Force -File | Sort-Object FullName
  foreach ($file in $files) {
    $rel = $file.FullName.Substring($src.Length).TrimStart("\", "/").Replace("\", "/")
    $entry = $top + "/" + $rel
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file.FullName, $entry, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
  }
} finally {
  $zip.Dispose()
}'
fi

if [ "$PORTABLE_ONLY" != "1" ]; then
  # NSIS resolves relative File/OutFile paths against the script directory, so
  # pass absolute paths (forward-slash Windows form via cygpath when available).
  NSIS_SOURCE="$INSTALL_STAGE"
  NSIS_OUTPUT="$SETUP_OUT"
  NSIS_HELPER="$ROOT/scripts/packaging/rabby-path-env.ps1"
  if command -v cygpath >/dev/null 2>&1; then
    NSIS_SOURCE="$(cygpath -w "$INSTALL_STAGE")"
    NSIS_OUTPUT="$(cygpath -w "$SETUP_OUT")"
    NSIS_HELPER="$(cygpath -w "$NSIS_HELPER")"
  fi
  SIZE_KB="$(du -sk "$INSTALL_STAGE" | awk '{print $1}')"
  if [ -z "$SIZE_KB" ]; then SIZE_KB=0; fi

  DEFINES=(
    "-DAPP_VERSION=$VERSION"
    "-DAPP_VERSION4=$VERSION4"
    "-DAPP_SIZE_KB=$SIZE_KB"
    "-DSOURCE_DIR=$NSIS_SOURCE"
    "-DOUTPUT_FILE=$NSIS_OUTPUT"
    "-DPATH_HELPER=$NSIS_HELPER"
  )
  ICON_SOURCE="$ROOT/apps/gui/assets/rabby.ico"
  if [ -f "$ICON_SOURCE" ]; then
    ICON_ARG="$ICON_SOURCE"
    if command -v cygpath >/dev/null 2>&1; then ICON_ARG="$(cygpath -w "$ICON_SOURCE")"; fi
    DEFINES+=("-DICON_PATH=$ICON_ARG")
  fi
  if [ -f "$INSTALL_STAGE/LICENSE" ]; then DEFINES+=("-DINCLUDE_LICENSE=1"); fi
  if [ -f "$INSTALL_STAGE/README.md" ]; then DEFINES+=("-DINCLUDE_README=1"); fi

  echo "Building installer with $MAKENSIS_BIN"
  MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' "$MAKENSIS_BIN" "${DEFINES[@]}" scripts/packaging/windows-installer.nsi
fi

# Checksums for the generated distribution artifacts.
checksum_files=()
if [ "$PORTABLE_ONLY" != "1" ] && [ -f "$SETUP_OUT" ]; then checksum_files+=("$SETUP_NAME"); fi
if [ -f "$ZIP_OUT" ]; then checksum_files+=("$ZIP_NAME"); fi
if [ "${#checksum_files[@]}" -eq 0 ]; then
  echo "error: no distribution artifacts were produced" >&2
  exit 2
fi
(cd "$DIST_ROOT" && sha256sum "${checksum_files[@]}" > SHA256SUMS.txt)

echo "Packaged Rabby ${VERSION} ->"
if [ "$PORTABLE_ONLY" != "1" ]; then
  echo "  installer: $SETUP_OUT"
fi
echo "  portable:  $ZIP_OUT"
echo "  checksums: $DIST_ROOT/SHA256SUMS.txt"
echo "--- SHA256SUMS.txt ---"
cat "$DIST_ROOT/SHA256SUMS.txt"
echo "--- portable layout ---"
find "$PORTABLE_STAGE" -maxdepth 3 -type f | sort
if [ "$PORTABLE_ONLY" != "1" ]; then
  echo "--- installer layout ---"
  find "$INSTALL_STAGE" -maxdepth 3 -type f | sort
fi
