#!/usr/bin/env bash
# Full integration suite: Core+CLI e2e, MCP Server e2e, and (on Windows) the
# real GUI end-to-end test.
#
#   bash scripts/e2e/run-all-e2e.sh
#
# Env:
#   SKIP_BUILD=1  reuse existing target/debug binaries
#   SKIP_GUI=1    skip the Windows GUI e2e (also skipped on non-Windows)
#   GUI_ARTIFACT_DIR=...  where GUI e2e screenshots are written

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT" || exit 2

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *) IS_WINDOWS=0 ;;
esac

BIN_DIR="${BIN_DIR:-$ROOT/target/debug}"
GUI_ARTIFACT_DIR="${GUI_ARTIFACT_DIR:-$ROOT/target/gui-e2e}"
export BIN_DIR

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  echo "== build (core, cli, gui) =="
  cargo build -p dotterm-core -p dotterm-cli || exit 2
  if [ "$IS_WINDOWS" = "1" ]; then
    cargo build -p dotterm-gui || exit 2
  fi
fi

echo "== [1/4] Core + CLI e2e =="
bash scripts/e2e/run-core-e2e.sh || exit 1

echo "== [2/4] MCP Server e2e =="
SKIP_BUILD=1 bash scripts/e2e/run-mcp-server-e2e.sh || exit 1

echo "== [3/4] Plugin e2e (external + WASM) =="
SKIP_BUILD=1 bash scripts/e2e/run-plugin-e2e.sh || exit 1
SKIP_BUILD=1 bash scripts/e2e/run-wasm-plugin-e2e.sh || exit 1

if [ "$IS_WINDOWS" = "1" ] && [ "${SKIP_GUI:-0}" != "1" ]; then
  echo "== [4/4] GUI real end-to-end (all modules) =="
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module all -BinDir "$BIN_DIR" -ArtifactDir "$GUI_ARTIFACT_DIR" || exit 1
else
  echo "== [4/4] GUI real end-to-end skipped (Windows-only / SKIP_GUI=1) =="
fi

echo "ALL INTEGRATION E2E PASSED"
