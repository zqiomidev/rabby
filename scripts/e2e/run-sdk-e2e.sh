#!/usr/bin/env bash
# End-to-end smoke test for the external `rabby-sdk` examples against a real
# isolated Core instance (docs/10 §4, §9).
#
#   scripts/e2e/run-sdk-e2e.sh
#
# Prerequisites: cargo build -p rabby-core -p rabby-sdk --examples
# Uses an isolated temp directory, unique socket name and always cleans up.
# Covers: system/profile/session/plugin management operations, plugin-side
# `plugin.hello` binding + observe-only Hooks + `session.read`, and the stable
# `core_unavailable` behavior when Core is unreachable.

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PROTOCOL_VERSION="$(sed -n 's/^pub const PROTOCOL_VERSION: u32 = \([0-9][0-9]*\);.*/\1/p' "$ROOT/crates/protocol/src/lib.rs" | head -n 1)"
if [ -z "$PROTOCOL_VERSION" ]; then
  echo "could not read PROTOCOL_VERSION from crates/protocol/src/lib.rs" >&2
  exit 2
fi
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
SDK_EXAMPLE="$BIN_DIR/examples/quickstart$EXE"
PLUGIN_EXAMPLE="$BIN_DIR/examples/plugin_hooks$EXE"
for bin in "$CORE" "$SDK_EXAMPLE" "$PLUGIN_EXAMPLE"; do
  if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run: cargo build -p rabby-core -p rabby-sdk --examples)" >&2
    exit 2
  fi
done

to_native() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi
}

TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-sdk-e2e.XXXXXX")"
PROFILES="$TMP/profiles"
HOME_DIR="$TMP/home"
DATA_DIR="$TMP/data"
PLUGINS_DIR="$TMP/plugins"
mkdir -p "$PROFILES" "$HOME_DIR" "$DATA_DIR" "$PLUGINS_DIR"
cp -R "$ROOT/examples/plugins/hello-plugin" "$PLUGINS_DIR/hello-plugin"
# Example defaults to the PowerShell entry on Windows; on POSIX point at the .sh wrapper.
if [ "$IS_WINDOWS" = "0" ]; then
  sed -i 's#bin/hello-plugin.ps1#bin/hello-plugin.sh#' "$PLUGINS_DIR/hello-plugin/plugin.yaml"
fi
SOCKET="pt-sdk-e2e-$$-$RANDOM"
CORE_PID=""
CHECKS=0

cleanup() {
  if [ -n "$CORE_PID" ] && kill -0 "$CORE_PID" 2>/dev/null; then
    kill "$CORE_PID" 2>/dev/null
    wait "$CORE_PID" 2>/dev/null
  fi
  if [ "${KEEP_TMP:-0}" = "1" ]; then
    echo "kept temp dir: $TMP"
  else
    rm -rf "$TMP"
  fi
}
trap cleanup EXIT

pass() { CHECKS=$((CHECKS + 1)); echo "  ok: $1"; }
fail() {
  echo "  FAIL: $1" >&2
  echo "  --- SDK output ---" >&2
  cat "$TMP/sdk.out" 2>/dev/null >&2
  echo "  --- SDK stderr ---" >&2
  cat "$TMP/sdk.err" 2>/dev/null >&2
  echo "  --- plugin SDK output ---" >&2
  cat "$TMP/plugin.out" 2>/dev/null >&2
  echo "  --- plugin SDK stderr ---" >&2
  cat "$TMP/plugin.err" 2>/dev/null >&2
  echo "  --- core log tail ---" >&2
  tail -n 60 "$TMP/rabby-daemon.log" 2>/dev/null >&2
  exit 1
}
expect_out() { case "$SDK_OUT" in *"$1"*) pass "$2" ;; *) fail "$2 (missing '$1')" ;; esac; }
expect_plugin_out() { case "$PLUGIN_OUT" in *"$1"*) pass "$2" ;; *) fail "$2 (missing '$1')" ;; esac; }

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$1" | awk '{print $NF}'
  else
    echo ""
  fi
}

PROFILE_DIR_NATIVE="$(to_native "$PROFILES")"
TMP_NATIVE="$(to_native "$TMP")"
HOME_NATIVE="$(to_native "$HOME_DIR")"
DATA_NATIVE="$(to_native "$DATA_DIR")"
PLUGINS_NATIVE="$(to_native "$PLUGINS_DIR")"
# Isolate the shared data layout (profiles/logs/state/plugins) for Core.
export RABBY_DATA_DIR="$DATA_NATIVE"

run_sdk() {
  SDK_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_SOCKET="$SOCKET" \
    "$SDK_EXAMPLE" "$@" 2>"$TMP/sdk.err")"
  SDK_RC=$?
  printf '%s\n' "$SDK_OUT" >"$TMP/sdk.out"
  return 0
}

if [ "$IS_WINDOWS" = "1" ]; then
  LOCAL_SHELL_YAML="  shell:
    program: cmd.exe
    args: [\"/Q\"]"
else
  LOCAL_SHELL_YAML="  shell:
    program: /bin/sh"
fi

cat > "$PROFILES/global.yaml" <<EOF
schema_version: 1
id: global
kind: global
name: Global
logging:
  sessions:
    enabled: false
plugins:
  entries:
    com.rabby.example.hello:
      enabled: true
      operations: [session.list, session.read, hooks.subscribe]
      events: [session.opened, session.closed]
EOF

cat > "$PROFILES/sdk-e2e.yaml" <<EOF
schema_version: 1
id: sdk-e2e
kind: terminal
name: SDK E2E Local Shell
connection:
  type: local
${LOCAL_SHELL_YAML}
  cwd: '${TMP_NATIVE}'
terminal:
  scrollback_lines: 2000
EOF

cd "$TMP" || exit 2
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_SOCKET="$SOCKET" "$CORE" \
  --socket "$SOCKET" --profile-dir "$PROFILE_DIR_NATIVE" \
  --plugin-dir "$PLUGINS_NATIVE" --log-level info \
  >"$TMP/core.out" 2>"$TMP/rabby-daemon.log" &
CORE_PID=$!

echo "[1] wait for Core and run no-arg quickstart"
READY=0
for ((i = 0; i < 100; i++)); do
  run_sdk
  if [ "$SDK_RC" = "0" ]; then
    READY=1
    break
  fi
  sleep 0.2
done
if [ "$READY" != "1" ]; then
  fail "SDK quickstart could not connect to isolated Core"
fi
expect_out "connected: core=" "handshake reports Core version"
expect_out "protocol=$PROTOCOL_VERSION" "handshake reports protocol version $PROTOCOL_VERSION"
expect_out "source=sdk" "audit source is fixed to sdk"
# docs/10 §2: system.hello is the single handshake (no separate system.negotiate step).
expect_out "system hello: protocol=$PROTOCOL_VERSION capabilities=" "single system.hello handshake reports protocol and capabilities"
expect_out "metrics: frames_sent=" "system.metrics operation works"
expect_out "profiles: " "profile list returned"
expect_out "sdk-e2e" "profile id listed"
expect_out "plugins: " "plugin.list operation works"

echo "[2] open session, input, wait, snapshot and close via SDK"
run_sdk sdk-e2e
if [ "$SDK_RC" != "0" ]; then
  fail "quickstart with profile failed (exit $SDK_RC)"
fi
expect_out "profile diagnostics: " "profile.validate operation works"
expect_out "profile read: id=sdk-e2e revision=" "profile.read operation works"
expect_out "opened session s-" "session opened via SDK"
expect_out "logging: recording=" "session.logging query works"
expect_out "focus: session=" "session.focus query works"
expect_out "resize: resized=true cols=80 rows=24" "session.resize operation works"
expect_out "matched text at seq" "session.wait matched output"
expect_out "RABBY_SDK_OK" "terminal output rendered in snapshot"
expect_out "stats: input_bytes=" "session.stats operation works"
expect_out "read: lines=" "session.read operation works"
expect_out "history: lines=" "session.history operation works"
expect_out "slice: start_row=" "session.snapshotSlice operation works"
expect_out "closed session s-" "session closed via SDK"

echo "[3] Core log records SDK handshake/source"
if grep -q "system.hello .*source=Sdk protocol_version=$PROTOCOL_VERSION" "$TMP/rabby-daemon.log"; then
  pass "Core logged single system.hello handshake with Sdk source and protocol $PROTOCOL_VERSION"
else
  fail "Core log missing system.hello handshake with Sdk source"
fi
if grep -q "Sdk" "$TMP/rabby-daemon.log"; then
  pass "Core audit log records Sdk source"
else
  fail "Core log missing Sdk source"
fi

echo "[4] plugin management + plugin.hello + hooks + session.read via SDK"
PLUGIN_ID="com.rabby.example.hello"
PLUGIN_DIGEST="$(sha256_file "$PLUGINS_DIR/hello-plugin/plugin.yaml")"
if [ -z "$PLUGIN_DIGEST" ]; then
  fail "could not compute manifest digest for the example plugin"
fi
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_SOCKET="$SOCKET" \
  "$PLUGIN_EXAMPLE" "$PLUGIN_ID" "$PLUGIN_DIGEST" sdk-e2e \
  >"$TMP/plugin.out" 2>"$TMP/plugin.err"
PLUGIN_RC=$?
PLUGIN_OUT="$(cat "$TMP/plugin.out" 2>/dev/null)"
if [ "$PLUGIN_RC" != "0" ]; then
  fail "plugin_hooks example failed (exit $PLUGIN_RC)"
fi
expect_plugin_out "plugin: id=$PLUGIN_ID source=plugin" "plugin.hello bound fixed plugin source"
expect_plugin_out "session.read" "plugin.hello reports granted operations"
expect_plugin_out "hooks.subscribe" "plugin.hello reports granted hooks capability"
expect_plugin_out "plugins: count=" "SDK plugin.list works against real Core"
expect_plugin_out "plugin status: enabled=true valid=true" "SDK plugin.status works against real Core"
expect_plugin_out "plugin action: ok=true" "SDK plugin.action invokes the plugin process"
expect_plugin_out "hooks subscribed:" "hooks.subscribe works on plugin connection"
expect_plugin_out "trigger opened: session=s-" "regular SDK opened the trigger session"
expect_plugin_out "hook: name=session.opened" "session.opened hook delivered to SDK"
expect_plugin_out "plugin session list: sessions=" "plugin session.list works"
expect_plugin_out "plugin read: lines=" "plugin session.read works"
expect_plugin_out "trigger closed: session=s-" "regular SDK closed the trigger session"
expect_plugin_out "hook: name=session.closed" "session.closed hook delivered to SDK"
expect_plugin_out "hooks unsubscribed" "hooks.unsubscribe works"

echo "[5] unreachable Core returns stable core_unavailable without spawning"
SDK_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" \
  RABBY_SOCKET="pt-sdk-e2e-missing-$$-$RANDOM" "$SDK_EXAMPLE" 2>&1)"
SDK_RC=$?
if [ "$SDK_RC" != "0" ]; then
  pass "missing Core exits non-zero"
else
  fail "missing Core unexpectedly succeeded"
fi
case "$SDK_OUT" in
  *"core_unavailable"*) pass "missing Core returns core_unavailable" ;;
  *) fail "missing Core did not report core_unavailable" ;;
esac

echo "SDK e2e passed ($CHECKS checks)"
