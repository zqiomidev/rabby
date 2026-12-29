#!/usr/bin/env bash
# WSL connection adapter end-to-end acceptance (Windows Git Bash):
#   - opens a real WSL Profile (Ubuntu-24.04) through Windows rabby-daemon.exe + rabby.exe
#   - verifies Linux/WSL output, Profile env forwarding (WSLENV), resize, close
#   - verifies the WSL process tree leaves no wsl.exe (Windows) or bash (WSL)
#     behind after close
#   - verifies default distro/user/shell profile and error paths
#     (wsl_config_error / wsl_open_failed / wsl_unavailable)
#
# Prerequisites: cargo build -p rabby-core -p rabby-cli, and a WSL distribution with root
# access (default Ubuntu-24.04; override with WSL_DISTRO=...).
#   scripts/runtime/run-wsl-e2e.sh
# Set KEEP_TMP=1 to keep logs/profiles for inspection.

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_DIR="${BIN_DIR:-$ROOT/target/debug}"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *) IS_WINDOWS=0 ;;
esac

if [ "$IS_WINDOWS" != "1" ]; then
  echo "SKIP: WSL adapter e2e is Windows-only"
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

WSL_DISTRO="${WSL_DISTRO:-Ubuntu-24.04}"
RUNTIME_DIR="$ROOT/scripts/runtime"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-wsl-e2e.XXXXXX")"
PROFILES="$TMP/profiles"
HOME_DIR="$TMP/home"
mkdir -p "$PROFILES" "$HOME_DIR"
WIN_PROFILES="$(cygpath -m "$PROFILES")"
# Isolate the shared data layout (logs/state/profiles/plugins) in this temp dir.
export RABBY_DATA_DIR="$(cygpath -m "$TMP/data")"
mkdir -p "$TMP/data"
CORE_WIN="$(cygpath -w "$CORE")"
LAUNCH_PS1="$(cygpath -w "$RUNTIME_DIR/launch-core.ps1")"
DESC_PS1="$(cygpath -w "$RUNTIME_DIR/list-descendants.ps1")"
ALIVE_PS1="$(cygpath -w "$RUNTIME_DIR/process-alive.ps1")"
UNIQUE="$$-$RANDOM"
SOCK="pt-wsl-e2e-$UNIQUE"
WSL_PID_FILE="/tmp/pt-wsl-e2e-$UNIQUE.pid"
CORE_PIDS=""
CHECKS=0

cleanup() {
  for pid in $CORE_PIDS; do
    powershell.exe -NoProfile -Command "Stop-Process -Id $pid -Force -ErrorAction SilentlyContinue" >/dev/null 2>&1 || true
  done
  wsl.exe -d "$WSL_DISTRO" -u root -- bash -lc "rm -f $WSL_PID_FILE" >/dev/null 2>&1 || true
  sleep 0.3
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

cli_json() { # socket args...
  local sock="$1"; shift
  HOME="$HOME_DIR" "$CLI" --socket "$sock" --json "$@" 2>"$TMP/cli.err"
}
json_str() { printf '%s' "$1" | tr -d '\r' | grep -m1 "\"$2\"" | sed -E "s/.*\"$2\": *\"?([^\",]*)\"?,?.*/\1/"; }

collect_descendants() { # core_pid out_file
  powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$DESC_PS1" -RootPid "$1" > "$2" 2>/dev/null
  tr -d '\r' < "$2"
}

echo "[0] WSL environment check"
wsl.exe --list --quiet >/dev/null 2>&1 || fail "wsl.exe unavailable (WSL not installed?)"
if ! wsl.exe -d "$WSL_DISTRO" -u root -- bash -lc "echo wsl_ok" | grep -q wsl_ok; then
  fail "WSL distribution '$WSL_DISTRO' is not usable as root (set WSL_DISTRO=...)"
fi
pass "WSL distro '$WSL_DISTRO' reachable as root"

cat > "$PROFILES/wsl-e2e.yaml" <<EOF
schema_version: 1
id: wsl-e2e
kind: terminal
name: WSL E2E
connection:
  type: wsl
  distro: ${WSL_DISTRO}
  username: root
  shell:
    program: bash
    args: ["-l"]
  cwd: "~"
  env:
    PT_WSL_ENV: wsl-e2e-env-ok
EOF

cat > "$PROFILES/wsl-default.yaml" <<EOF
schema_version: 1
id: wsl-default
kind: terminal
name: WSL Defaults
connection:
  type: wsl
EOF

cat > "$PROFILES/wsl-bad-config.yaml" <<EOF
schema_version: 1
id: wsl-bad-config
kind: terminal
connection:
  type: wsl
  distro: "Ubuntu; rm -rf /"
EOF

cat > "$PROFILES/wsl-missing-distro.yaml" <<EOF
schema_version: 1
id: wsl-missing-distro
kind: terminal
connection:
  type: wsl
  distro: PtNoSuchDistro-xyz
EOF

echo "[1] launch Core (socket $SOCK)"
timeout 20 powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$LAUNCH_PS1" \
  -CorePath "$CORE_WIN" -Socket "$SOCK" -ProfileDir "$WIN_PROFILES" \
  -OutFile "$(cygpath -w "$TMP/core.out")" -ErrFile "$(cygpath -w "$TMP/core.err")" \
  > "$TMP/core.pid" 2>&1
CPID="$(tr -d '\r\n' < "$TMP/core.pid")"
if ! printf '%s' "$CPID" | grep -Eq '^[0-9]+$'; then
  echo "failed to launch Core: $(cat "$TMP/core.pid")" >&2
  exit 1
fi
CORE_PIDS="$CORE_PIDS $CPID"
READY=0
for ((i = 0; i < 100; i++)); do
  if HOME="$HOME_DIR" "$CLI" --socket "$SOCK" --json daemon status >/dev/null 2>&1; then READY=1; break; fi
  sleep 0.2
done
if [ "$READY" != "1" ]; then
  echo "--- core.out ---"; cat "$TMP/core.out" 2>/dev/null
  echo "--- core.err ---"; cat "$TMP/core.err" 2>/dev/null
  fail "Core did not become ready"
fi
pass "Core ready (pid $CPID)"

echo "[2] open WSL Profile, input, snapshot"
OPEN_OUT="$(cli_json "$SOCK" session open wsl-e2e)"
SID="$(json_str "$OPEN_OUT" id)"
[ -n "$SID" ] || { echo "$OPEN_OUT" >&2; fail "session open wsl-e2e failed"; }
case "$OPEN_OUT" in
  *'"connection_type": "wsl"'*|*'"connection_type":"wsl"'*) ;;
  *) echo "$OPEN_OUT" >&2; fail "session.open did not report connection_type wsl" ;;
esac
pass "wsl-e2e session $SID opened (connection_type=wsl)"

CMD="echo \$\$ > $WSL_PID_FILE; echo WSL_PID_WRITTEN; uname -a; echo WSL_OK; pwd; echo ENV=\$PT_WSL_ENV"
cli_json "$SOCK" session input "$SID" --data "$CMD" >/dev/null
cli_json "$SOCK" session wait "$SID" --text WSL_PID_WRITTEN --timeout-ms 15000 --interval-ms 100 >/dev/null \
  || fail "WSL session did not execute input (WSL_PID_WRITTEN missing)"
cli_json "$SOCK" session wait "$SID" --text WSL_OK --timeout-ms 15000 --interval-ms 100 >/dev/null \
  || fail "WSL session did not print WSL_OK"
cli_json "$SOCK" session wait "$SID" --text "ENV=wsl-e2e-env-ok" --timeout-ms 15000 --interval-ms 100 >/dev/null \
  || fail "Profile env not forwarded into WSL (WSLENV)"
cli_json "$SOCK" session wait "$SID" --text "Linux" --timeout-ms 15000 --interval-ms 100 >/dev/null \
  || fail "uname output missing Linux"
SNAP="$(cli_json "$SOCK" session snapshot "$SID")"
printf '%s' "$SNAP" | grep -q 'WSL_OK' || fail "snapshot missing WSL_OK"
printf '%s' "$SNAP" | grep -qi 'GNU/Linux' || fail "snapshot missing Linux kernel line"
printf '%s' "$SNAP" | grep -q '/root' || fail "snapshot missing cwd /root"
pass "input/uname/pwd/env rendered (Linux/WSL output in snapshot)"

WSL_PID="$(wsl.exe -d "$WSL_DISTRO" -u root -- bash -lc "cat $WSL_PID_FILE 2>/dev/null || true" | tr -d '\r\n ')"
if printf '%s' "$WSL_PID" | grep -Eq '^[0-9]+$'; then
  pass "WSL bash pid recorded: $WSL_PID"
else
  fail "WSL pid file missing or invalid: '$WSL_PID'"
fi

DESC="$(collect_descendants "$CPID" "$TMP/desc-before.txt")"
WSL_WIN_PID="$(printf '%s\n' "$DESC" | grep -i '|wsl\.exe$' | head -1 | cut -d'|' -f1 | tr -d '\r\n ')"
if printf '%s' "$WSL_WIN_PID" | grep -Eq '^[0-9]+$'; then
  pass "wsl.exe descendant of Core recorded: $WSL_WIN_PID"
else
  echo "$DESC" | sed 's/^/    descendant: /'
  fail "no wsl.exe descendant found for Core $CPID"
fi

echo "[3] resize"
cli_json "$SOCK" session resize "$SID" --cols 120 --rows 40 >/dev/null || fail "session resize failed"
SNAP="$(cli_json "$SOCK" session snapshot "$SID")"
printf '%s' "$SNAP" | grep -Eq '"cols": *120' || fail "snapshot cols not updated to 120"
printf '%s' "$SNAP" | grep -Eq '"rows": *40' || fail "snapshot rows not updated to 40"
cli_json "$SOCK" session input "$SID" --data 'stty size' >/dev/null
cli_json "$SOCK" session wait "$SID" --text "40 120" --timeout-ms 10000 --interval-ms 100 >/dev/null \
  || fail "WSL terminal size not applied (stty size != 40 120)"
pass "resize 120x40 applied (snapshot + stty size)"

echo "[4] close and process cleanup"
cli_json "$SOCK" session close "$SID" >/dev/null || fail "session close failed"
LIST="$(cli_json "$SOCK" session list)"
printf '%s' "$LIST" | grep -q "\"$SID\"" && fail "session $SID still listed after close"
pass "session closed (session list empty)"

wait_gone "$WSL_WIN_PID" 10 || fail "wsl.exe pid $WSL_WIN_PID still alive after close"
pass "wsl.exe pid $WSL_WIN_PID terminated after close"

WSL_GONE=0
for ((i = 0; i < 50; i++)); do
  if ! wsl.exe -d "$WSL_DISTRO" -u root -- bash -lc "kill -0 $WSL_PID 2>/dev/null"; then
    WSL_GONE=1
    break
  fi
  sleep 0.2
done
if [ "$WSL_GONE" = "1" ]; then
  pass "WSL bash process $WSL_PID gone after close"
else
  wsl.exe -d "$WSL_DISTRO" -u root -- bash -lc "kill -9 $WSL_PID 2>/dev/null || true" >/dev/null
  fail "WSL bash process $WSL_PID lingered after session close"
fi

DESC_AFTER="$(collect_descendants "$CPID" "$TMP/desc-after.txt")"
if printf '%s\n' "$DESC_AFTER" | grep -qi '|wsl\.exe$'; then
  echo "$DESC_AFTER" | sed 's/^/    descendant: /'
  fail "wsl.exe still a Core descendant after close"
fi
pass "no wsl.exe descendant remains after close"

echo "[5] default profile (no distro/user/shell specified)"
OPEN_OUT="$(cli_json "$SOCK" session open wsl-default)"
SID_DEF="$(json_str "$OPEN_OUT" id)"
[ -n "$SID_DEF" ] || { echo "$OPEN_OUT" >&2; fail "session open wsl-default failed"; }
cli_json "$SOCK" session input "$SID_DEF" --data 'echo DEFAULT_WSL_OK; uname -s' >/dev/null
cli_json "$SOCK" session wait "$SID_DEF" --text DEFAULT_WSL_OK --timeout-ms 15000 --interval-ms 100 >/dev/null \
  || fail "default WSL profile produced no output"
cli_json "$SOCK" session wait "$SID_DEF" --text "Linux" --timeout-ms 15000 --interval-ms 100 >/dev/null \
  || fail "default WSL profile did not run Linux shell"
cli_json "$SOCK" session close "$SID_DEF" >/dev/null || fail "close default WSL session failed"
pass "default distro/user/shell WSL Profile works"

echo "[6] error paths"
BAD_OUT="$(cli_json "$SOCK" session open wsl-bad-config)"; BAD_RC=$?
if [ "$BAD_RC" = "0" ] || ! printf '%s' "$BAD_OUT" | grep -q '"code": "wsl_config_error"'; then
  echo "$BAD_OUT" >&2
  fail "invalid WSL config did not return wsl_config_error"
fi
pass "invalid distro returns wsl_config_error"

MISS_OUT="$(cli_json "$SOCK" session open wsl-missing-distro)"; MISS_RC=$?
if [ "$MISS_RC" = "0" ] || ! printf '%s' "$MISS_OUT" | grep -Eq '"code": "wsl_(open_failed|unavailable)"'; then
  echo "$MISS_OUT" >&2
  fail "unknown distro did not return wsl_open_failed/wsl_unavailable"
fi
pass "unknown distro returns wsl_open_failed/wsl_unavailable"

LIST="$(cli_json "$SOCK" session list)"
if printf '%s' "$LIST" | grep -q '"session_id"\|"profile_id"'; then
  echo "$LIST" >&2
  fail "sessions remain after error-path checks"
fi
pass "no sessions remain after error paths"

echo "ALL WSL ADAPTER E2E CHECKS PASSED ($CHECKS assertions)"
