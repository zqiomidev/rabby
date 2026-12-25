#!/usr/bin/env bash
# End-to-end smoke test for the external `dotterm-sdk` example against a real
# isolated Core instance (docs/15 §9 Phase 1).
#
#   scripts/e2e/run-sdk-e2e.sh
#
# Prerequisites: cargo build -p dotterm-core -p dotterm-sdk --example quickstart
# Uses an isolated temp directory, unique socket name and always cleans up.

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
  if [ ! -f "$BIN_DIR/dotterm-core.exe" ] && [ ! -f "$BIN_DIR/dotterm-core" ]; then
    for cand in "$ROOT/../.cargo-target/debug" "$ROOT/.cargo-target/debug"; do
      if [ -f "$cand/dotterm-core.exe" ] || [ -f "$cand/dotterm-core" ]; then BIN_DIR="$cand"; break; fi
    done
  fi
fi

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *) IS_WINDOWS=0 ;;
esac

if [ -x "$BIN_DIR/dotterm-core.exe" ]; then EXE=".exe"; else EXE=""; fi
CORE="$BIN_DIR/dotterm-core$EXE"
SDK_EXAMPLE="$BIN_DIR/examples/quickstart$EXE"
for bin in "$CORE" "$SDK_EXAMPLE"; do
  if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run: cargo build -p dotterm-core -p dotterm-sdk --example quickstart)" >&2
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
mkdir -p "$PROFILES" "$HOME_DIR" "$DATA_DIR"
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
  echo "  --- core log tail ---" >&2
  tail -n 40 "$TMP/core.log" 2>/dev/null >&2
  exit 1
}
expect_out() { case "$SDK_OUT" in *"$1"*) pass "$2" ;; *) fail "$2 (missing '$1')" ;; esac; }

PROFILE_DIR_NATIVE="$(to_native "$PROFILES")"
TMP_NATIVE="$(to_native "$TMP")"
HOME_NATIVE="$(to_native "$HOME_DIR")"
DATA_NATIVE="$(to_native "$DATA_DIR")"
# Isolate the shared data layout (profiles/logs/state/plugins) for Core.
export DOTTERM_DATA_DIR="$DATA_NATIVE"

run_sdk() {
  SDK_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" DOTTERM_SOCKET="$SOCKET" \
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
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" DOTTERM_SOCKET="$SOCKET" "$CORE" \
  --socket "$SOCKET" --profile-dir "$PROFILE_DIR_NATIVE" --log-level info \
  >"$TMP/core.out" 2>"$TMP/core.log" &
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
expect_out "protocol=1" "handshake reports protocol version 1"
expect_out "source=sdk" "audit source is fixed to sdk"
expect_out "negotiated=true" "capability-gated negotiate was used"
expect_out "profiles: " "profile list returned"
expect_out "sdk-e2e" "profile id listed"

echo "[2] open session, input, wait, snapshot and close via SDK"
run_sdk sdk-e2e
if [ "$SDK_RC" != "0" ]; then
  fail "quickstart with profile failed (exit $SDK_RC)"
fi
expect_out "opened session s-" "session opened via SDK"
expect_out "matched text at seq" "session.wait matched output"
expect_out "DOTTERM_SDK_OK" "terminal output rendered in snapshot"
expect_out "closed session s-" "session closed via SDK"

echo "[3] Core log records SDK negotiation/source"
if grep -q "system.negotiate" "$TMP/core.log"; then
  pass "Core logged system.negotiate"
else
  fail "Core log missing system.negotiate"
fi
if grep -q "Sdk" "$TMP/core.log"; then
  pass "Core audit log records Sdk source"
else
  fail "Core log missing Sdk source"
fi

echo "[4] unreachable Core returns stable core_unavailable without spawning"
SDK_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" \
  DOTTERM_SOCKET="pt-sdk-e2e-missing-$$-$RANDOM" "$SDK_EXAMPLE" 2>&1)"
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
