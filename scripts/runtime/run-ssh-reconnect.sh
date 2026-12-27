#!/usr/bin/env bash
# Real transport-reconnect acceptance against WSL OpenSSH sshd (docs/02 §4.1,
# docs/03 §10 runtime.reconnect, docs/05 §10.1):
#   open SSH session -> run command -> kill sshd + session (link drop) ->
#   verify Reconnecting + input rejected (session_not_connected) + snapshot keeps
#   history -> restart sshd -> verify Connected, history preserved, input/resync
#   works again.
#
# Requires WSL Ubuntu-24.04 root access (wsl.exe), Git Bash, and built binaries:
#   cargo build -p dotterm-core -p dotterm-cli
#   scripts/runtime/run-ssh-reconnect.sh

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_DIR="${BIN_DIR:-$ROOT/target/debug}"
RUNTIME_DIR="$ROOT/scripts/runtime"
source "$RUNTIME_DIR/wsl-test-env.sh"

CORE="$BIN_DIR/dotterm-core.exe"
CLI="$BIN_DIR/dotterm.exe"
for bin in "$CORE" "$CLI"; do
  if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run: cargo build -p dotterm-core -p dotterm-cli)" >&2
    exit 2
  fi
done

TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-ssh-reconnect.XXXXXX")"
PROFILES="$TMP/profiles"
HOME_DIR="$TMP/home"
mkdir -p "$PROFILES" "$HOME_DIR"
WIN_TMP="$(cygpath -m "$TMP")"
WIN_PROFILES="$(cygpath -m "$PROFILES")"
# Isolate the shared data layout (logs/state/profiles/plugins) in this temp dir.
export DOTTERM_DATA_DIR="$WIN_TMP/data"
mkdir -p "$TMP/data"
CORE_WIN="$(cygpath -w "$CORE")"
LAUNCH_PS1="$(cygpath -w "$RUNTIME_DIR/launch-core.ps1")"
UNIQUE="$$-$RANDOM"
SOCK="pt-ssh-reconn-$UNIQUE"
CPID=""
CHECKS=0

cleanup() {
  if [ -n "$CPID" ]; then
    powershell.exe -NoProfile -Command "Stop-Process -Id $CPID -Force -ErrorAction SilentlyContinue" >/dev/null 2>&1 || true
  fi
  if [ "${KEEP_SSHD:-0}" != "1" ]; then
    stop_wsl_sshd >/dev/null 2>&1 || true
  fi
  sleep 0.3
  if [ "${KEEP_TMP:-0}" = "1" ]; then
    echo "kept temp dir: $TMP"
  else
    rm -rf "$TMP" 2>/dev/null || true
  fi
}
trap cleanup EXIT

pass() { CHECKS=$((CHECKS + 1)); echo "  ok: $1"; }
fail() { echo "  FAIL: $1" >&2; [ -f "$TMP/core.out" ] && { echo "  --- core log tail ---" >&2; tail -20 "$TMP/core.out" >&2; }; exit 1; }

cli_run() { HOME="$HOME_DIR" "$CLI" --socket "$SOCK" "$@" 2>"$TMP/cli.err"; }
json_str() { printf '%s' "$1" | tr -d '\r' | grep -m1 "\"$2\"" | sed -E "s/.*\"$2\": *\"?([^\",]*)\"?,?.*/\1/"; }
session_state() {
  local out
  out="$(cli_run session list || true)"
  printf '%s' "$out" | tr -d '\r' | grep -o '"state": *"[A-Za-z]*"' | head -1 | sed -E 's/.*"([A-Za-z]+)"/\1/'
}

echo "[setup] WSL sshd test environment"
ensure_wsl_ssh_env >/dev/null || fail "WSL test environment setup failed"
start_wsl_sshd >/dev/null || fail "failed to start independent sshd on :$PT_SSH_PORT"
pass "WSL sshd ready on 127.0.0.1:$PT_SSH_PORT (user $PT_SSH_USER)"
copy_wsl_private_key "$TMP/id_ed25519" || fail "failed to copy WSL test key"

cat > "$PROFILES/ssh-reconnect.yaml" <<EOF
schema_version: 1
id: ssh-reconnect
kind: terminal
connection:
  type: ssh
  host: 127.0.0.1
  port: ${PT_SSH_PORT}
  username: ${PT_SSH_USER}
  connect_timeout_seconds: 8
  auth:
    method: private_key
    private_keys:
      - '${WIN_TMP}/id_ed25519'
  known_hosts:
    policy: accept-new
    path: '${WIN_TMP}/known_hosts'
runtime:
  reconnect:
    enabled: true
    max_retries: 30
    initial_backoff_ms: 300
    max_backoff_ms: 1000
EOF

echo "[1] open SSH session and run command"
OUT_WIN="$(cygpath -w "$TMP/core.out")"
ERR_WIN="$(cygpath -w "$TMP/core.err")"
timeout 20 powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$LAUNCH_PS1" \
  -CorePath "$CORE_WIN" -Socket "$SOCK" -ProfileDir "$WIN_PROFILES" \
  -StateDir "" -OutFile "$OUT_WIN" -ErrFile "$ERR_WIN" > "$TMP/launch.txt" 2>&1
CPID="$(tr -d '\r\n' < "$TMP/launch.txt")"
printf '%s' "$CPID" | grep -Eq '^[0-9]+$' || fail "failed to launch Core: $(cat "$TMP/launch.txt")"
for ((i = 0; i < 100; i++)); do
  if cli_run core status >/dev/null; then break; fi
  sleep 0.2
done
cli_run core status >/dev/null || fail "Core not ready"

OPEN="$(cli_run session open ssh-reconnect)"
SID="$(json_str "$OPEN" id)"
[ -n "$SID" ] || fail "session open failed: $OPEN"
pass "SSH session $SID opened"

MARK1="SSH_RECONN_BEFORE_$UNIQUE"
cli_run session input "$SID" --data "echo $MARK1" >/dev/null || fail "input before drop failed"
cli_run session wait "$SID" --text "$MARK1" --timeout-ms 15000 --interval-ms 100 >/dev/null || fail "marker1 not seen before drop"
pass "command output observed (marker1)"

echo "[2] kill SSH transport (sshd + session) -> Reconnecting / input rejected"
stop_wsl_sshd >/dev/null
SAW_RECONNECTING=0
for ((i = 0; i < 80; i++)); do
  ST="$(session_state)"
  case "$ST" in
    Reconnecting|Disconnected) SAW_RECONNECTING=1; break ;;
  esac
  sleep 0.1
done
[ "$SAW_RECONNECTING" = "1" ] || fail "session never entered Reconnecting (state=$ST)"
pass "session state transitioned to $ST after SSH transport drop"

SNAP_DOWN="$(cli_run session snapshot "$SID")"
case "$SNAP_DOWN" in
  *"$MARK1"*) pass "snapshot during reconnect preserves scrollback/history" ;;
  *) fail "snapshot lost history during reconnect: $SNAP_DOWN" ;;
esac

cli_run session input "$SID" --data "echo SHOULD_BE_REJECTED" > "$TMP/input_down.out" 2>/dev/null
INPUT_RC=$?
DOWN_OUT="$(cat "$TMP/input_down.out")"
if [ "$INPUT_RC" != "0" ] && printf '%s' "$DOWN_OUT" | grep -q 'session_not_connected'; then
  pass "input while reconnecting rejected with session_not_connected"
else
  fail "input during reconnect should fail with session_not_connected (rc=$INPUT_RC out=$DOWN_OUT)"
fi

# Keep sshd down long enough for at least one failed reconnect attempt.
sleep 1.5

echo "[3] restart sshd -> Connected, same terminal model and input works"
start_wsl_sshd >/dev/null || fail "failed to restart sshd"
CONNECTED=0
for ((i = 0; i < 150; i++)); do
  ST="$(session_state)"
  if [ "$ST" = "Connected" ]; then CONNECTED=1; break; fi
  sleep 0.1
done
[ "$CONNECTED" = "1" ] || fail "session did not reconnect to Connected (state=$ST)"
pass "session reconnected: state Connected"

if tr -d '\r' < "$TMP/core.out" | grep -q 'transport reconnect attempt failed'; then
  pass "exponential backoff retry attempt executed and logged while sshd was down"
else
  fail "no failed reconnect attempt logged during sshd downtime"
fi
if tr -d '\r' < "$TMP/core.out" | grep -q 'transport reconnected'; then
  pass "log: transport reconnected (transport rebuilt, same session/model)"
else
  fail "missing transport reconnected log line"
fi

SNAP_UP="$(cli_run session snapshot "$SID")"
case "$SNAP_UP" in
  *"$MARK1"*) pass "scrollback history preserved across reconnect" ;;
  *) fail "history lost after reconnect: $SNAP_UP" ;;
esac

MARK2="SSH_RECONN_AFTER_$UNIQUE"
cli_run session input "$SID" --data "echo $MARK2" >/dev/null || fail "input after reconnect failed"
cli_run session wait "$SID" --text "$MARK2" --timeout-ms 15000 --interval-ms 100 >/dev/null || fail "marker2 not seen after reconnect"
pass "new command executed after reconnect (marker2 observed)"

cli_run session close "$SID" >/dev/null || fail "session close failed"
pass "session closed cleanly"
echo "SSH RECONNECT CHECKS PASSED ($CHECKS assertions)"
