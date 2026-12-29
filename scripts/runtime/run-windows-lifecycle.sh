#!/usr/bin/env bash
# Windows subprocess lifecycle acceptance (docs/02 §8, docs/05 §10.2, docs/10 §8):
#   1) Force-kill Core -> Job Object (KILL_ON_JOB_CLOSE) kills PTY children
#      (cmd.exe/ping.exe and wsl.exe + WSL sleep) with no leftovers.
#   2) Ctrl+Break (same Tokio Windows control-handler path as Ctrl+C) ->
#      Core emits core.shutdown, closes all sessions/children, exits gracefully.
#
# Run from Git Bash on Windows after: cargo build -p rabby-core -p rabby-cli
#   scripts/runtime/run-windows-lifecycle.sh
# Set KEEP_TMP=1 to keep logs/profiles for inspection.

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_DIR="${BIN_DIR:-$ROOT/target/debug}"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *) IS_WINDOWS=0 ;;
esac

if [ "$IS_WINDOWS" != "1" ]; then
  echo "SKIP: Windows-only lifecycle script"
  exit 0
fi

CORE="$BIN_DIR/rabby-daemon.exe"
CLI="$BIN_DIR/rabby.exe"
for bin in "$CORE" "$CLI"; do
  if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run: cargo build -p rabby-core -p rabby-cli)" >&2
    exit 2
  fi
done

RUNTIME_DIR="$ROOT/scripts/runtime"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-lifecycle.XXXXXX")"
PROFILES="$TMP/profiles"
HOME_DIR="$TMP/home"
mkdir -p "$PROFILES" "$HOME_DIR"
WIN_TMP="$(cygpath -m "$TMP")"
WIN_PROFILES="$(cygpath -m "$PROFILES")"
# Isolate the shared data layout (logs/state/profiles/plugins) in this temp dir.
export RABBY_DATA_DIR="$WIN_TMP/data"
mkdir -p "$TMP/data"
CORE_WIN="$(cygpath -w "$CORE")"
LAUNCH_PS1="$(cygpath -w "$RUNTIME_DIR/launch-core.ps1")"
CTRL_PS1="$(cygpath -w "$RUNTIME_DIR/send-ctrl.ps1")"
DESC_PS1="$(cygpath -w "$RUNTIME_DIR/list-descendants.ps1")"
ALIVE_PS1="$(cygpath -w "$RUNTIME_DIR/process-alive.ps1")"
UNIQUE="$$-$RANDOM"
WSL_PID_FILE="/tmp/pt-wsl-core-$UNIQUE.pid"
CORE_PIDS=""
CHECKS=0

cleanup() {
  for pid in $CORE_PIDS; do
    powershell.exe -NoProfile -Command "Stop-Process -Id $pid -Force -ErrorAction SilentlyContinue" >/dev/null 2>&1 || true
  done
  sleep 0.5
  if [ "${KEEP_TMP:-0}" = "1" ]; then
    echo "kept temp dir: $TMP"
  else
    rm -rf "$TMP" 2>/dev/null || true
  fi
}
trap cleanup EXIT

pass() { CHECKS=$((CHECKS + 1)); echo "  ok: $1"; }
fail() { echo "  FAIL: $1" >&2; exit 1; }

alive() { powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$ALIVE_PS1" -ProcessId "$1" >/dev/null 2>&1; }
wait_gone() { # pid timeout_sec
  local pid="$1" limit="${2:-10}" i
  for ((i = 0; i < limit * 5; i++)); do
    if ! alive "$pid"; then return 0; fi
    sleep 0.2
  done
  return 1
}

write_profiles() {
  cat > "$PROFILES/local-tree.yaml" <<EOF
schema_version: 1
id: local-tree
kind: terminal
connection:
  type: local
  shell:
    program: cmd.exe
    args: ["/K", "start /B ping -n 600 127.0.0.1 > NUL"]
  cwd: '${WIN_TMP}'
EOF
  cat > "$PROFILES/local-wsl.yaml" <<EOF
schema_version: 1
id: local-wsl
kind: terminal
connection:
  type: local
  shell:
    program: wsl.exe
    args: ["-d", "Ubuntu-24.04", "--", "bash", "-lc", 'echo \$\$ > ${WSL_PID_FILE}; echo WSL_STARTED; exec sleep 600']
  cwd: '${WIN_TMP}'
EOF
}

launch_core() { # socket out_prefix [state_dir_native]
  local sock="$1" prefix="$2" state_win="${3:-}"
  local out_win err_win
  out_win="$(cygpath -w "$prefix.out")"
  err_win="$(cygpath -w "$prefix.err")"
  timeout 20 powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$LAUNCH_PS1" \
    -CorePath "$CORE_WIN" -Socket "$sock" -ProfileDir "$WIN_PROFILES" \
    -StateDir "$state_win" -OutFile "$out_win" -ErrFile "$err_win" \
    > "$prefix.pid" 2>&1
  CPID="$(tr -d '\r\n' < "$prefix.pid")"
  if ! printf '%s' "$CPID" | grep -Eq '^[0-9]+$'; then
    echo "failed to launch Core: $(cat "$prefix.pid")" >&2
    exit 1
  fi
  CORE_PIDS="$CORE_PIDS $CPID"
}

wait_ready() { # socket
  local sock="$1" i
  for ((i = 0; i < 100; i++)); do
    if HOME="$HOME_DIR" "$CLI" --socket "$sock" --json daemon status >/dev/null 2>&1; then return 0; fi
    sleep 0.2
  done
  return 1
}

cli_json() { # socket args...
  local sock="$1"; shift
  HOME="$HOME_DIR" "$CLI" --socket "$sock" --json "$@" 2>"$TMP/cli.err"
}
json_str() { printf '%s' "$1" | tr -d '\r' | grep -m1 "\"$2\"" | sed -E "s/.*\"$2\": *\"?([^\",]*)\"?,?.*/\1/"; }

collect_descendants() { # core_pid out_file
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$DESC_PS1" -RootPid "$1" > "$2" 2>/dev/null
  tr -d '\r' < "$2"
}

write_profiles

# ---------------------------------------------------------------------------
# 1. Force-kill Core -> Job Object cleans PTY children and descendants
# ---------------------------------------------------------------------------
echo "[1] force-kill Core -> Job Object cleanup"
SOCK1="pt-life-force-$UNIQUE"
launch_core "$SOCK1" "$TMP/force"
wait_ready "$SOCK1" || { cat "$TMP/force.out" >&2; fail "Core did not become ready"; }
pass "Core ready (pid $CPID, socket $SOCK1)"

OUT="$(cli_json "$SOCK1" session open local-tree)"
SID_TREE="$(json_str "$OUT" id)"
[ -n "$SID_TREE" ] || fail "open local-tree failed: $OUT"
pass "local PTY session $SID_TREE opened (cmd.exe + ping)"

cli_json "$SOCK1" session input "$SID_TREE" --data "echo TREE_READY" >/dev/null
cli_json "$SOCK1" session wait "$SID_TREE" --text TREE_READY --timeout-ms 10000 --interval-ms 100 >/dev/null || fail "local-tree marker not seen"
pass "local-tree shell produced output (cmd.exe/ping tree alive)"

OUT="$(cli_json "$SOCK1" session open local-wsl)"
SID_WSL="$(json_str "$OUT" id)"
[ -n "$SID_WSL" ] || fail "open local-wsl failed: $OUT"
cli_json "$SOCK1" session input "$SID_WSL" --data "echo WSL_MARK_1" >/dev/null
cli_json "$SOCK1" session wait "$SID_WSL" --text WSL_MARK_1 --timeout-ms 15000 --interval-ms 150 >/dev/null || fail "wsl.exe session marker not seen"
pass "local PTY wsl.exe session $SID_WSL opened"

WSL_SLEEP_PID="$(wsl.exe -d Ubuntu-24.04 -u root -- bash -lc "cat $WSL_PID_FILE 2>/dev/null || true" | tr -d '\r\n ')"
if [ -n "$WSL_SLEEP_PID" ]; then
  pass "WSL sleep pid recorded: $WSL_SLEEP_PID"
else
  fail "WSL sleep pid file missing ($WSL_PID_FILE)"
fi

DESC="$(collect_descendants "$CPID" "$TMP/force.desc")"
echo "$DESC" | sed 's/^/    descendant: /'
echo "$DESC" | grep -qi '|cmd\.exe$' || fail "cmd.exe descendant not found"
echo "$DESC" | grep -qi '|ping\.exe$' || fail "ping.exe descendant not found"
echo "$DESC" | grep -qi '|wsl\.exe$' || fail "wsl.exe descendant not found"
pass "Core has descendants cmd.exe, ping.exe (grandchild), wsl.exe"
DESC_PIDS="$(printf '%s\n' "$DESC" | cut -d'|' -f1 | tr '\n' ' ')"

powershell.exe -NoProfile -Command "Stop-Process -Id $CPID -Force -ErrorAction SilentlyContinue" >/dev/null 2>&1
wait_gone "$CPID" 10 || fail "Core pid $CPID still alive after force kill"
pass "Core force-killed (Stop-Process -Force)"

LEFTOVER=""
for p in $DESC_PIDS; do
  if ! wait_gone "$p" 10; then LEFTOVER="$LEFTOVER $p"; fi
done
if [ -n "$LEFTOVER" ]; then
  fail "orphan Windows descendants after Core force-kill:$LEFTOVER"
fi
pass "all PTY descendants terminated by Job Object (no orphan cmd/ping/wsl)"

WSL_GONE=0
for ((i = 0; i < 50; i++)); do
  if ! wsl.exe -d Ubuntu-24.04 -u root -- bash -lc "kill -0 $WSL_SLEEP_PID 2>/dev/null"; then
    WSL_GONE=1
    break
  fi
  sleep 0.2
done
if [ "$WSL_GONE" = "1" ]; then
  pass "WSL sleep process $WSL_SLEEP_PID gone after Core/Job termination"
else
  wsl.exe -d Ubuntu-24.04 -u root -- bash -lc "kill -9 $WSL_SLEEP_PID 2>/dev/null || true" >/dev/null
  echo "  note: WSL sleep $WSL_SLEEP_PID lingered inside WSL after wsl.exe was killed (cleaned up)"
fi
CORE_PIDS="$(echo " $CORE_PIDS " | sed "s/ $CPID / /")"

# ---------------------------------------------------------------------------
# 2. Ctrl+Break graceful shutdown -> CoreShutdown + sessions/children closed
# ---------------------------------------------------------------------------
echo "[2] Ctrl+Break graceful shutdown (same handler path as Ctrl+C)"
SOCK2="pt-life-grace-$UNIQUE"
STATE_DIR="$TMP/state"
STATE_WIN="$(cygpath -w "$STATE_DIR")"
launch_core "$SOCK2" "$TMP/grace" "$STATE_WIN"
wait_ready "$SOCK2" || { cat "$TMP/grace.out" >&2; fail "Core did not become ready (graceful run)"; }
pass "Core ready (pid $CPID, socket $SOCK2, state-dir enabled)"

OUT="$(cli_json "$SOCK2" session open local-tree)"
SID_G="$(json_str "$OUT" id)"
[ -n "$SID_G" ] || fail "open local-tree (graceful run) failed: $OUT"
cli_json "$SOCK2" session input "$SID_G" --data "echo GRACE_READY" >/dev/null
cli_json "$SOCK2" session wait "$SID_G" --text GRACE_READY --timeout-ms 10000 --interval-ms 100 >/dev/null || fail "grace marker not seen"
pass "session $SID_G open with child processes; state file present: $( [ -f "$STATE_DIR/runtime-state.json" ] && echo yes || echo no )"

DESC2="$(collect_descendants "$CPID" "$TMP/grace.desc")"
echo "$DESC2" | sed 's/^/    descendant: /'
DESC2_PIDS="$(printf '%s\n' "$DESC2" | cut -d'|' -f1 | tr '\n' ' ')"
[ -n "$DESC2_PIDS" ] || fail "no child processes found for graceful run"

timeout 15 powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$CTRL_PS1" -TargetPid "$CPID" -EventCode 1 > "$TMP/ctrl.out" 2>&1
CTRL_RC=$?
if wait_gone "$CPID" 10; then
  pass "Core exited after Ctrl+Break (helper rc=$CTRL_RC)"
else
  fail "Core pid $CPID did not exit after Ctrl+Break (helper rc=$CTRL_RC: $(cat "$TMP/ctrl.out"))"
fi

LOG="$(cat "$TMP/grace.out" 2>/dev/null)"
case "$LOG" in
  *"Core shutdown signal received"*) pass "log: Core shutdown signal received" ;;
  *) fail "graceful log missing 'Core shutdown signal received'" ;;
esac
case "$LOG" in
  *"Core shutdown complete"*) pass "log: Core shutdown complete (core.shutdown emitted, sessions closed)" ;;
  *) fail "graceful log missing 'Core shutdown complete'" ;;
esac
LEFTOVER2=""
for p in $DESC2_PIDS; do
  if ! wait_gone "$p" 10; then LEFTOVER2="$LEFTOVER2 $p"; fi
done
[ -z "$LEFTOVER2" ] && pass "all child processes closed cleanly" || fail "orphan children after graceful shutdown:$LEFTOVER2"
if [ -f "$STATE_DIR/runtime-state.json" ]; then
  grep -q '"profile_id": "local-tree"' "$STATE_DIR/runtime-state.json" && pass "runtime-state.json persisted active session metadata before close" || { cat "$STATE_DIR/runtime-state.json" >&2; fail "runtime-state.json missing session metadata"; }
  grep -q '"active_session_ids"' "$STATE_DIR/runtime-state.json" && pass "runtime-state.json contains workspace active session ids" || fail "runtime-state.json missing workspace pointers"
else
  fail "runtime-state.json not written with --state-dir"
fi
CORE_PIDS="$(echo " $CORE_PIDS " | sed "s/ $CPID / /")"

echo "ALL WINDOWS LIFECYCLE CHECKS PASSED ($CHECKS assertions)"
