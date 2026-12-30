#!/usr/bin/env bash
# End-to-end test for the in-Core WASM plugin runtime (docs/10 §6.5).
#
#   scripts/e2e/run-wasm-plugin-e2e.sh
#
# Prerequisites: `cargo build -p rabby-core -p rabby-cli` and the
# `wasm32-wasip1` Rust target (`rustup target add wasm32-wasip1`).
# When the wasm target is unavailable, the script reports SKIP (never fakes a
# pass). Builds the checked-in example plugin, installs it into an isolated
# data dir, and drives `plugin list/status/enable/disable/action` end-to-end.

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
if [ -z "${BIN_DIR:-}" ]; then
  BIN_DIR="$ROOT/target/debug"
  if [ -f "$ROOT/.cargo/config.toml" ]; then
    TARGET_ROOT="$(sed -n 's/^[[:space:]]*target-dir[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/.cargo/config.toml" | head -n 1)"
    if [ -n "$TARGET_ROOT" ]; then
      case "$TARGET_ROOT" in
        /*|[A-Za-z]:[\\/]*) ;;
        *) TARGET_ROOT="$ROOT/$TARGET_ROOT" ;;
      esac
      BIN_DIR="$TARGET_ROOT/debug"
    fi
  fi
  if [ ! -f "$BIN_DIR/rabby-daemon.exe" ] && [ ! -f "$BIN_DIR/rabby-daemon" ]; then
    for cand in "$ROOT/../.cargo-target/debug" "$ROOT/.cargo-target/debug"; do
      if [ -f "$cand/rabby-daemon.exe" ] || [ -f "$cand/rabby-daemon" ]; then BIN_DIR="$cand"; break; fi
    done
  fi
fi

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *) IS_WINDOWS=0 ;;
esac
if [ -x "$BIN_DIR/rabby-daemon.exe" ]; then EXE=".exe"; else EXE=""; fi
CORE="$BIN_DIR/rabby-daemon$EXE"
CLI="$BIN_DIR/rabby$EXE"
for bin in "$CORE" "$CLI"; do
  if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run: cargo build -p rabby-core -p rabby-cli)" >&2
    exit 2
  fi
done

to_native() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi
}

# Build the example WASM plugin; skip explicitly if the target is unavailable.
SYSROOT="$(rustc --print sysroot)"
if [ ! -d "$SYSROOT/lib/rustlib/wasm32-wasip1/lib" ]; then
  echo "SKIP: wasm32-wasip1 target not installed (run: rustup target add wasm32-wasip1)" >&2
  exit 0
fi
EXAMPLE="$ROOT/examples/plugins/wasm-hello"
if [ "${SKIP_BUILD:-0}" != "1" ]; then
  (cd "$EXAMPLE" && bash build.sh) || { echo "FAIL: example WASM build failed" >&2; exit 1; }
fi
if [ ! -f "$EXAMPLE/plugin.wasm" ]; then
  echo "SKIP: $EXAMPLE/plugin.wasm not built" >&2
  exit 0
fi

TMP="$(mktemp -d "${TMPDIR:-/tmp}/dt-wasm-e2e.XXXXXX")"
HOME_DIR="$TMP/home"
DATA_DIR="$TMP/data"
PLUGINS="$DATA_DIR/plugins"
mkdir -p "$HOME_DIR" "$PLUGINS/com.example.wasm-hello"
cp "$EXAMPLE/plugin.yaml" "$PLUGINS/com.example.wasm-hello/plugin.yaml"
cp "$EXAMPLE/plugin.wasm" "$PLUGINS/com.example.wasm-hello/plugin.wasm"

SOCKET="dt-wasm-e2e-$$-$RANDOM"
CORE_PID=""
CORE_NATIVE="$(to_native "$CORE")"
HOME_NATIVE="$(to_native "$HOME_DIR")"
DATA_NATIVE="$(to_native "$DATA_DIR")"
PLUGINS_NATIVE="$(to_native "$PLUGINS")"
export RABBY_DATA_DIR="$DATA_NATIVE"
CLI_OUT=""
CLI_RC=0
CHECKS=0

kill_core_for_socket() {
  local sock="$1"
  [ -z "$sock" ] && return 0
  if [ "$IS_WINDOWS" = "1" ]; then
    powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { \$_.Name -eq 'rabby-daemon.exe' -and \$_.CommandLine -like '*$sock*' } | ForEach-Object { Stop-Process -Id \$_.ProcessId -Force -ErrorAction SilentlyContinue }" >/dev/null 2>&1 || true
  else
    pkill -f "$sock" >/dev/null 2>&1 || true
  fi
}
cleanup() {
  if [ -n "$CORE_PID" ] && kill -0 "$CORE_PID" 2>/dev/null; then
    kill "$CORE_PID" 2>/dev/null
    wait "$CORE_PID" 2>/dev/null
  fi
  kill_core_for_socket "$SOCKET"
  [ "${KEEP_TMP:-0}" = "1" ] || rm -rf "$TMP"
}
trap cleanup EXIT

pass() { CHECKS=$((CHECKS + 1)); echo "  ok: $1"; }
fail() {
  echo "  FAIL: $1" >&2
  echo "  --- last CLI output ---" >&2
  printf '%s\n' "${CLI_OUT:-}" >&2
  echo "  --- core log tail ---" >&2
  tail -n 50 "$TMP/rabby-daemon.log" 2>/dev/null >&2
  exit 1
}
expect_rc() { if [ "$CLI_RC" = "$1" ]; then pass "$2"; else fail "$2 (expected exit $1, got $CLI_RC)"; fi; }
expect_out() { case "$CLI_OUT" in *"$1"*) pass "$2" ;; *) fail "$2 (missing '$1')" ;; esac; }
expect_out_not() { case "$CLI_OUT" in *"$1"*) fail "$2 (unexpected '$1')" ;; *) pass "$2" ;; esac; }
run_cli() {
  CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" --json "$@" 2>"$TMP/cli.err")"
  CLI_RC=$?
  return 0
}

# 1. Local manifest validation reports kind=wasm and declared actions.
run_cli plugin validate "$(to_native "$PLUGINS/com.example.wasm-hello")"
expect_rc 0 "plugin validate exits 0"
expect_out '"kind": "wasm"' "validate reports kind=wasm"
expect_out '"valid": true' "wasm manifest validates"
expect_out '"id": "greet"' "validate exposes declared greet action"

# 2. Start Core with the isolated plugin directory.
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CORE" \
  --socket "$SOCKET" \
  --plugin-dir "$PLUGINS_NATIVE" \
  --log-level info >"$TMP/rabby-daemon.log" 2>&1 &
CORE_PID=$!
ready=0
for _ in $(seq 1 100); do
  run_cli daemon status
  if [ "$CLI_RC" = "0" ]; then ready=1; break; fi
  sleep 0.1
done
[ "$ready" = "1" ] && pass "Core started" || fail "Core did not become ready"

# 3. Disabled by default: listed as kind=wasm / disabled, action denied.
run_cli plugin list
expect_out '"id": "com.example.wasm-hello"' "wasm plugin discovered"
expect_out '"kind": "wasm"' "wasm plugin status reports kind=wasm"
expect_out '"state": "disabled"' "wasm plugin disabled by default"
expect_out_not '"kind": "builtin"' "no builtin kind present"
run_cli plugin action com.example.wasm-hello greet --arg name=Rabby
expect_rc 1 "action on disabled wasm plugin fails"
expect_out '"code": "plugin_disabled"' "disabled wasm plugin returns plugin_disabled"

# 4. Enable -> Core hot-loads the module and action executes in Wasmtime.
run_cli plugin enable com.example.wasm-hello
expect_rc 0 "plugin enable exits 0"
running=0
for _ in $(seq 1 100); do
  run_cli plugin list
  case "$CLI_OUT" in
    *'"id": "com.example.wasm-hello"'*'"state": "running"'*) running=1; break ;;
  esac
  sleep 0.1
done
[ "$running" = "1" ] && pass "wasm module reached running state" || fail "wasm module did not reach running state"

run_cli plugin status com.example.wasm-hello
expect_out '"kind": "wasm"' "plugin.status reports kind=wasm"
expect_out '"state": "running"' "plugin.status reports running"

run_cli plugin action com.example.wasm-hello greet --arg name=Rabby
expect_rc 0 "greet action exits 0"
expect_out '"ok": true' "greet action returned ok"
expect_out 'Hello, Rabby!' "greet action returned expected greeting"
expect_out '"from": "wasm-hello"' "greet action returned structured data"

run_cli plugin action com.example.wasm-hello echo --arg text=hello-wasm
expect_rc 0 "echo action exits 0"
expect_out 'hello-wasm' "echo action returned text"

run_cli plugin action com.example.wasm-hello unknown-action
expect_rc 1 "unknown action fails"
expect_out '"code": "plugin_action_unknown"' "unknown action returns stable error code"

# 5. Disable -> hot unload, action denied again.
run_cli plugin disable com.example.wasm-hello
expect_rc 0 "plugin disable exits 0"
disabled=0
for _ in $(seq 1 100); do
  run_cli plugin list
  case "$CLI_OUT" in
    *'"id": "com.example.wasm-hello"'*'"state": "disabled"'*) disabled=1; break ;;
  esac
  sleep 0.1
done
[ "$disabled" = "1" ] && pass "disabled wasm plugin reports disabled state" || fail "wasm plugin did not disable"
run_cli plugin action com.example.wasm-hello greet --arg name=Rabby
expect_rc 1 "disabled wasm plugin action fails"
expect_out '"code": "plugin_disabled"' "disabled wasm plugin returns plugin_disabled"

echo "wasm plugin e2e: $CHECKS checks passed"
