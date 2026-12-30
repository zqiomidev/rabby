#!/usr/bin/env bash
# Real "SFTP subsystem not provided" acceptance against WSL OpenSSH sshd
# (docs/15-sftp.md §8):
#   - prepares an independent sshd config on a dedicated port (default 2224)
#     with NO `Subsystem sftp` directive, so `request_subsystem("sftp")` is
#     rejected by the server (the shared 2222/2223 instances are untouched);
#   - starts an isolated Core (temp RABBY_DATA_DIR/profiles), opens a normal
#     SSH terminal session (works) and calls `rabby sftp open`, recording the
#     stable error code/message and elapsed time;
#   - asserts the stable `sftp_unsupported` code (after the adapter/core
#     mapping lands), a friendly bounded message and no private-key leakage.
#
# Requires WSL Ubuntu-24.04 root access (wsl.exe), Git Bash, and built binaries:
#   cargo build -p rabby-core -p rabby-cli
#   scripts/runtime/run-sftp-unsupported-e2e.sh
#
# Env:
#   EXPECT_CODE               expected stable code (default `sftp_unsupported`;
#                             use `EXPECT_CODE=ssh_session_failed` to observe
#                             the pre-mapping behavior on older branches)
#   PT_SFTP_UNSUPPORTED_PORT  dedicated no-SFTP sshd port (default 2224)
#   WSL_DISTRO                default Ubuntu-24.04
#   BIN_DIR                   binary directory override
#   KEEP_TMP=1 / KEEP_SSHD=1  keep artifacts for inspection

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_DIR="${BIN_DIR:-$ROOT/target/debug}"
if [ ! -x "$BIN_DIR/rabby-daemon.exe" ] && [ -x "$ROOT/../.cargo-target/debug/rabby-daemon.exe" ]; then
  BIN_DIR="$ROOT/../.cargo-target/debug"
fi
RUNTIME_DIR="$ROOT/scripts/runtime"
source "$RUNTIME_DIR/wsl-test-env.sh"

CORE="$BIN_DIR/rabby-daemon.exe"
CLI="$BIN_DIR/rabby.exe"
for bin in "$CORE" "$CLI"; do
  if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run: cargo build -p rabby-core -p rabby-cli)" >&2
    exit 2
  fi
done

NO_SUB_PORT="${PT_SFTP_UNSUPPORTED_PORT:-2224}"
EXPECT_CODE="${EXPECT_CODE:-sftp_unsupported}"
CORE_PID=""
CHECKS=0

TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-sftp-nosub.XXXXXX")"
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
UNIQUE="$$-$RANDOM"
SOCK="pt-sftp-nosub-$UNIQUE"

stop_no_sub_sshd() {
  wsl.exe -d "$WSL_DISTRO" -u root -- bash -s >/dev/null 2>&1 <<'WSL_EOF' || true
dir="/tmp/pt-sftp-nosub-wt"
if [ -f "$dir/sshd.pid" ]; then
  pid="$(cat "$dir/sshd.pid" 2>/dev/null)"
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 50); do
      kill -0 "$pid" 2>/dev/null || break
      sleep 0.1
    done
    kill -9 "$pid" 2>/dev/null || true
  fi
fi
rm -rf "$dir"
WSL_EOF
}

cleanup() {
  if [ -n "$CORE_PID" ]; then
    powershell.exe -NoProfile -Command "Stop-Process -Id $CORE_PID -Force -ErrorAction SilentlyContinue" >/dev/null 2>&1 || true
  fi
  if [ "${KEEP_SSHD:-0}" != "1" ]; then
    stop_no_sub_sshd
  fi
  if [ "${KEEP_TMP:-0}" = "1" ]; then
    echo "kept temp dir: $TMP"
  else
    rm -rf "$TMP" 2>/dev/null || true
  fi
}
trap cleanup EXIT

pass() { CHECKS=$((CHECKS + 1)); echo "  ok: $1"; }
fail() {
  echo "  FAIL: $1" >&2
  [ -f "$TMP/core.out" ] && { echo "  --- core.out tail ---" >&2; tail -20 "$TMP/core.out" >&2; }
  [ -f "$TMP/core.err" ] && { echo "  --- core.err tail ---" >&2; tail -20 "$TMP/core.err" >&2; }
  exit 1
}

cli_json() { HOME="$HOME_DIR" "$CLI" --socket "$SOCK" --json "$@" 2>"$TMP/cli.err"; }
json_path() { # json_file dotted.path
  node -e 'const fs=require("fs");const j=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));let v=j;for(const p of process.argv[2].split(".")){if(v==null)break;v=v[p];}process.stdout.write(v==null?"":String(v));' "$(cygpath -m "$1")" "$2"
}

echo "[setup] WSL sshd test environment"
ensure_wsl_ssh_env >/dev/null || fail "WSL test environment setup failed (ptcore user/key)"
copy_wsl_private_key "$TMP/id_ed25519" || fail "failed to copy WSL test key"
pass "ptcore user/key ready (shared sshd on :$PT_SSH_PORT untouched)"

echo "[setup] start independent sshd on :$NO_SUB_PORT with no SFTP subsystem"
cat > "$TMP/wsl_setup_sshd.sh" <<'WSL_EOF'
set -e
port="$1"
dir="/tmp/pt-sftp-nosub-wt"
mkdir -p "$dir" /run/sshd
if ss -ltn | grep -q ":$port "; then
  echo "port_in_use"
  exit 3
fi
cat > "$dir/sshd_config" <<CFG
Port $port
ListenAddress 0.0.0.0
HostKey /etc/ssh/ssh_host_ed25519_key
HostKey /etc/ssh/ssh_host_rsa_key
PasswordAuthentication no
PubkeyAuthentication yes
PermitRootLogin no
UsePAM no
StrictModes no
PrintMotd no
PidFile $dir/sshd.pid
CFG
/usr/sbin/sshd -t -f "$dir/sshd_config"
if /usr/sbin/sshd -T -f "$dir/sshd_config" | grep -qi '^subsystem '; then
  echo "unexpected_subsystem"
  rm -rf "$dir"
  exit 4
fi
/usr/sbin/sshd -f "$dir/sshd_config" -E "$dir/sshd.log"
for _ in $(seq 1 50); do
  if ss -ltn | grep -q ":$port "; then echo "sshd_ready"; exit 0; fi
  sleep 0.1
done
echo "sshd_start_failed"
exit 1
WSL_EOF
SETUP_OUT="$(cat "$TMP/wsl_setup_sshd.sh" | wsl.exe -d "$WSL_DISTRO" -u root -- bash -s -- "$NO_SUB_PORT" 2>&1 | tr -d '\r')"
case "$SETUP_OUT" in
  *sshd_ready*) ;;
  *) fail "no-SFTP sshd failed to start on :$NO_SUB_PORT ($SETUP_OUT)" ;;
esac
pass "no-SFTP sshd ready on 127.0.0.1:$NO_SUB_PORT (config has no Subsystem sftp)"

cat > "$PROFILES/sftp-nosub.yaml" <<EOF
schema_version: 1
id: sftp-nosub
kind: terminal
name: SFTP Unsupported
connection:
  type: ssh
  host: 127.0.0.1
  port: ${NO_SUB_PORT}
  username: ${PT_SSH_USER}
  connect_timeout_seconds: 8
  auth:
    method: private_key
    private_keys:
      - '${WIN_TMP}/id_ed25519'
  known_hosts:
    policy: accept-new
    path: '${WIN_TMP}/known_hosts'
EOF

echo "[1] launch isolated Core and open SSH terminal session"
OUT_WIN="$(cygpath -w "$TMP/core.out")"
ERR_WIN="$(cygpath -w "$TMP/core.err")"
timeout 20 powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$LAUNCH_PS1" \
  -CorePath "$CORE_WIN" -Socket "$SOCK" -ProfileDir "$WIN_PROFILES" \
  -StateDir "" -OutFile "$OUT_WIN" -ErrFile "$ERR_WIN" > "$TMP/launch.txt" 2>&1
CORE_PID="$(tr -d '\r\n' < "$TMP/launch.txt")"
printf '%s' "$CORE_PID" | grep -Eq '^[0-9]+$' || fail "failed to launch Core: $(cat "$TMP/launch.txt")"
READY=0
for _ in $(seq 1 100); do
  if cli_json daemon status >/dev/null 2>&1; then READY=1; break; fi
  sleep 0.2
done
[ "$READY" = "1" ] || fail "Core did not become ready"
cli_json session open sftp-nosub > "$TMP/open.out"
OPEN_RC=$?
SID="$(json_path "$TMP/open.out" data.session_id 2>/dev/null || true)"
if [ "$OPEN_RC" != "0" ] || [ -z "$SID" ]; then
  fail "SSH terminal session open failed (rc=$OPEN_RC): $(cat "$TMP/open.out")"
fi
pass "SSH terminal session $SID opened on server without SFTP subsystem"

echo "[2] sftp.open must fail cleanly (stable code/message, bounded time)"
START_MS="$(date +%s%3N)"
cli_json sftp open "$SID" > "$TMP/sftp.out"
SFTP_RC=$?
END_MS="$(date +%s%3N)"
ELAPSED_MS=$((END_MS - START_MS))
[ "$SFTP_RC" != "0" ] || fail "sftp open unexpectedly succeeded: $(cat "$TMP/sftp.out")"
CODE="$(json_path "$TMP/sftp.out" code 2>/dev/null || true)"
MSG="$(json_path "$TMP/sftp.out" message 2>/dev/null || true)"
[ -n "$CODE" ] || fail "sftp open error has no stable code: $(cat "$TMP/sftp.out")"
echo "  observed: code=$CODE elapsed_ms=$ELAPSED_MS"
echo "  message: $MSG"
if [ "$CODE" = "$EXPECT_CODE" ]; then
  pass "sftp open returned expected stable code '$CODE' (${ELAPSED_MS} ms)"
else
  fail "sftp open returned code '$CODE', expected '$EXPECT_CODE' (message: $MSG)"
fi
# Friendly bounded message (no raw panic/backtrace/internal debug noise here).
if [ -z "$MSG" ] || [ "${#MSG}" -gt 512 ]; then
  fail "error message is empty or too verbose (${#MSG} chars): $MSG"
fi
case "${MSG,,}" in
  *sftp*|*subsystem*) ;;
  *) fail "error message does not describe the missing SFTP subsystem: $MSG" ;;
esac
case "${MSG,,}" in
  *panicked*|*backtrace*|*russh::*) fail "error message exposes internal debug details: $MSG" ;;
esac
pass "error message is friendly/bounded (${#MSG} chars) and describes the missing SFTP subsystem"

# The private key secret line must never appear in the error, CLI stderr or
# Core logs; the session must still be alive after the failed SFTP attempt.
KEY_SECRET_LINE="$(sed -n '2p' "$TMP/id_ed25519" | tr -d '\r')"
if [ -n "$KEY_SECRET_LINE" ]; then
  if grep -qF "$KEY_SECRET_LINE" "$TMP/sftp.out" "$TMP/cli.err" "$TMP/core.out" "$TMP/core.err" 2>/dev/null \
     || grep -rqF "$KEY_SECRET_LINE" "$TMP/data/logs" 2>/dev/null; then
    fail "private key material leaked into error output/logs"
  fi
fi
pass "no private-key secret leakage in error/CLI stderr/Core logs"
LIST_OUT="$(cli_json session list)"
printf '%s' "$LIST_OUT" | grep -q "$SID" || fail "SSH session disappeared after failed sftp open: $LIST_OUT"
pass "SSH terminal session remains alive after rejected SFTP subsystem request"

cli_json session close "$SID" >/dev/null || fail "session close failed"
echo "SFTP UNSUPPORTED CHECKS PASSED ($CHECKS assertions)"
