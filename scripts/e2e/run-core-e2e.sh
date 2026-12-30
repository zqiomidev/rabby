#!/usr/bin/env bash
# End-to-end smoke test for rabby Core + CLI.
#
# Runs on Windows Git Bash (MINGW/MSYS) and Unix-like systems:
#   scripts/e2e/run-core-e2e.sh
#
# Prerequisites: `cargo build -p rabby-core -p rabby-cli` (or set BIN_DIR=...).
# Uses an isolated temp directory (--profile-dir + HOME override), a unique
# Core socket name and always cleans up the Core process and temp files.
# Covers: daemon status/metrics, discovery + unique daemon lock, default human
# text vs --json output, profile list/validate/show/save/watch/import,
# session lifecycle + command.run, secret commands, mcp_server diagnostics,
# CLI auto-start of Core, `rabby mcp --json` never starting Core, and `cli attach`.
# Test-only isolation: `RABBY_TEST_ISOLATED=1` keys the daemon lock/discovery
# by socket name so the auto-start section can spawn extra isolated daemons in
# the same data root; production is strictly one daemon per user.
# Set KEEP_TMP=1 to keep the temp directory (logs + profiles) for inspection.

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

TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-e2e.XXXXXX")"
PROFILES="$TMP/profiles"
HOME_DIR="$TMP/home"
DATA_DIR="$TMP/data"
mkdir -p "$PROFILES" "$HOME_DIR" "$DATA_DIR"
SOCKET="pt-e2e-$$-$RANDOM"
CORE_PID=""
CHECKS=0
CLI_OUT=""
CLI_RC=0
AUTO_SOCKET="pt-e2e-auto-$$-$RANDOM"
AUTO_SOCKET2="pt-e2e-auto2-$$-$RANDOM"
AUTO_SOCKETS=("$AUTO_SOCKET" "$AUTO_SOCKET2")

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
  for sock in "${AUTO_SOCKETS[@]:-}"; do
    [ -n "$sock" ] && kill_core_for_socket "$sock"
  done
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
  echo "  --- last CLI output ---" >&2
  printf '%s\n' "${CLI_OUT:-}" >&2
  echo "  --- last CLI stderr ---" >&2
  cat "$TMP/cli.err" 2>/dev/null >&2
  echo "  --- core log tail ---" >&2
  tail -n 40 "$TMP/rabby-daemon.log" 2>/dev/null >&2
  exit 1
}
expect_rc() { if [ "$CLI_RC" = "$1" ]; then pass "$2"; else fail "$2 (expected exit $1, got $CLI_RC)"; fi; }
expect_out() { case "$CLI_OUT" in *"$1"*) pass "$2" ;; *) fail "$2 (missing '$1')" ;; esac; }
expect_out_not() { case "$CLI_OUT" in *"$1"*) fail "$2 (unexpected '$1' in output)" ;; *) pass "$2" ;; esac; }
json_str() { printf '%s' "$CLI_OUT" | tr -d '\r' | grep -m1 "\"$1\"" | sed -E "s/.*\"$1\": *\"?([^\",]*)\"?,?.*/\1/"; }

PROFILE_DIR_NATIVE="$(to_native "$PROFILES")"
TMP_NATIVE="$(to_native "$TMP")"
HOME_NATIVE="$(to_native "$HOME_DIR")"
DATA_NATIVE="$(to_native "$DATA_DIR")"
CORE_NATIVE="$(to_native "$CORE")"
# Isolate the shared data layout (profiles/logs/state/plugins) for every
# CLI/Core invocation in this script (including auto-started Core processes).
export RABBY_DATA_DIR="$DATA_NATIVE"

# Run the CLI against our isolated Core socket in structured JSON mode; sets
# CLI_OUT / CLI_RC.
run_cli() {
  CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" --json "$@" 2>"$TMP/cli.err")"
  CLI_RC=$?
  return 0
}

# ---------------------------------------------------------------------------
# Fixtures (written before Core starts so the watcher sees the directory)
# ---------------------------------------------------------------------------
if [ "$IS_WINDOWS" = "1" ]; then
  LOCAL_SHELL_YAML="  shell:
    program: cmd.exe
    args: [\"/Q\"]"
else
  LOCAL_SHELL_YAML="  shell:
    program: /bin/sh"
fi

cat > "$PROFILES/local-e2e.yaml" <<EOF
schema_version: 1
id: local-e2e
kind: terminal
name: E2E Local Shell
connection:
  type: local
${LOCAL_SHELL_YAML}
  cwd: '${TMP_NATIVE}'
terminal:
  scrollback_lines: 5000
quick_commands:
  - id: greet
    command: echo hello \${name}
    parameters:
      - name: name
        required: true
        choices: [world, bob]
EOF

write_yaml_profile() {
  local id="$1"
  local name="$2"
  local out="$3"
  cat > "$out" <<EOF
schema_version: 1
id: ${id}
kind: terminal
name: "${name}"
connection:
  type: local
${LOCAL_SHELL_YAML}
  cwd: '${TMP_NATIVE}'
terminal:
  scrollback_lines: 4000
EOF
}
write_yaml_profile "save-e2e" "E2E Save" "$PROFILES/save-e2e.yaml"
write_yaml_profile "save-e2e" "E2E Save v2" "$TMP/save-v2.yaml"

# Legacy TOML Profile must be ignored by discovery (YAML-only).
cat > "$PROFILES/ignored-e2e.toml" <<EOF
schema_version = 1
id = "ignored-e2e"
kind = "terminal"
name = "Ignored TOML"
EOF

LOGS="$TMP/logs"
mkdir -p "$LOGS"
LOGS_NATIVE="$(to_native "$LOGS")"
cat > "$PROFILES/global.yaml" <<EOF
schema_version: 1
id: global
kind: global
name: Global
logging:
  sessions:
    enabled: false
    dir: '${LOGS_NATIVE}'
    format: text
EOF

cat > "$PROFILES/mcp-config-bad.yaml" <<'EOF'
schema_version: 1
id: mcp-config-bad
kind: global
name: Bad MCP Config
mcp_server:
  enabled: true
  transports: [streamable-http]
  http:
    auto_start: true
    bind: 0.0.0.0:9999
    access:
      deny: [not-a-cidr]
  permissions:
    default: allow
    tools:
      allow: [not_a_tool, secret_get]
EOF

# ---------------------------------------------------------------------------
# Start Core in the isolated temp directory
# ---------------------------------------------------------------------------
cd "$TMP" || exit 2
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_SOCKET="$SOCKET" "$CORE" \
  --socket "$SOCKET" --profile-dir "$PROFILE_DIR_NATIVE" --log-level info \
  >"$TMP/core.out" 2>"$TMP/rabby-daemon.log" &
CORE_PID=$!

READY=0
for ((i = 0; i < 100; i++)); do
  if HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" --json daemon status >"$TMP/ready.json" 2>/dev/null; then
    READY=1
    break
  fi
  sleep 0.2
done
if [ "$READY" != "1" ]; then
  echo "Core did not become ready on socket $SOCKET" >&2
  cat "$TMP/rabby-daemon.log" >&2
  exit 1
fi
echo "Core ready on socket $SOCKET (pid $CORE_PID)"

# ---------------------------------------------------------------------------
# 0. unified data layout (RABBY_DATA_DIR override, docs/09 §4)
# ---------------------------------------------------------------------------
echo "[0] data layout"
for sub in profiles logs state runtime plugins; do
  if [ -d "$DATA_DIR/$sub" ]; then
    pass "data layout creates $sub directory"
  else
    fail "data layout missing $DATA_DIR/$sub"
  fi
done

# ---------------------------------------------------------------------------
# 1. daemon status
# ---------------------------------------------------------------------------
echo "[1] daemon status"
run_cli daemon status
expect_rc 0 "daemon status exits 0"
expect_out '"result": "coreStatus"' "daemon status returns structured result"
expect_out '"protocol_version": 2' "daemon status includes handshake protocol_version"
expect_out '"capabilities"' "daemon status includes handshake capabilities"
expect_out '"session.subscribe"' "capabilities advertise session.subscribe"
expect_out '"version"' "daemon status includes real version"
expect_out '"uptime_seconds"' "daemon status includes uptime_seconds"
expect_out '"session_count": 0' "daemon status includes session_count"
expect_out '"mcp_http"' "daemon status includes embedded MCP HTTP status"
expect_out '"state": "stopped"' "embedded MCP HTTP reports stopped without auto_start"

# P0 transport metrics (docs/02 §5.6): aggregate counters, no secrets/contents.
run_cli daemon metrics
expect_rc 0 "daemon metrics exits 0"
expect_out '"result": "metrics"' "daemon metrics returns structured result"
expect_out '"frames_sent"' "daemon metrics includes frames_sent"
expect_out '"bytes_sent"' "daemon metrics includes bytes_sent"
expect_out '"deltas_sent"' "daemon metrics includes deltas_sent"
expect_out '"deltas_dropped"' "daemon metrics includes deltas_dropped"
expect_out '"resyncs"' "daemon metrics includes resyncs"
expect_out '"connected_clients"' "daemon metrics includes connected_clients"
expect_out '"rss_bytes"' "daemon metrics includes process RSS"

# Default output is concise human-friendly text (not JSON); errors go to stderr.
echo "[1b] CLI output modes (default text vs --json)"
CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" daemon status 2>"$TMP/cli.err")"
CLI_RC=$?
expect_rc 0 "daemon status default text exits 0"
expect_out "Rabby daemon" "default text reports daemon header"
expect_out "uptime:" "default text reports uptime"
case "$CLI_OUT" in
  "{"*) fail "default text output must not be JSON" ;;
  *) pass "default text output is not JSON" ;;
esac
expect_out_not '"result"' "default text has no result field"
expect_out_not '"protocol_version"' "default text has no protocol_version field"

CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" profile show no-such-profile 2>"$TMP/text.err")"
CLI_RC=$?
[ "$CLI_RC" != "0" ] && pass "default-mode error exits non-zero" || fail "default-mode error must exit non-zero"
[ -z "$CLI_OUT" ] && pass "default-mode error writes nothing to stdout" || fail "default-mode error wrote stdout: $CLI_OUT"
if grep -q 'error:' "$TMP/text.err" && grep -q 'not_found' "$TMP/text.err"; then
  pass "default-mode error prints readable message + code to stderr"
else
  cat "$TMP/text.err" >&2
  fail "default-mode error stderr missing readable message/code"
fi
run_cli profile show no-such-profile
[ "$CLI_RC" != "0" ] && pass "--json error exits non-zero" || fail "--json error must exit non-zero"
expect_out '"code": "not_found"' "--json error returns structured code"
expect_out '"message"' "--json error returns structured message"

# Discovery file + per-user unique daemon lock.
echo "[1c] daemon discovery and unique lock"
if [ -f "$DATA_DIR/runtime/daemon.json" ]; then
  pass "daemon published runtime discovery file"
else
  fail "daemon discovery file missing at $DATA_DIR/runtime/daemon.json"
fi
case "$(cat "$DATA_DIR/runtime/daemon.json" 2>/dev/null)" in
  *"\"socket\""*"\"pid\""*"\"protocol_version\""*) pass "discovery file carries endpoint/pid/protocol_version" ;;
  *) fail "discovery file fields missing" ;;
esac
CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --json daemon status 2>"$TMP/cli.err")"
CLI_RC=$?
expect_rc 0 "CLI without --socket connects via discovery file"
expect_out '"result": "coreStatus"' "discovery-resolved daemon status works"

SECOND_SOCKET="pt-e2e-second-$$-$RANDOM"
SECOND_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_DATA_DIR="$DATA_NATIVE" \
  timeout 8 "$CORE" --socket "$SECOND_SOCKET" --profile-dir "$PROFILE_DIR_NATIVE" --log-level info 2>&1)"
SECOND_RC=$?
if [ "$SECOND_RC" != "0" ]; then pass "second daemon on another socket is rejected (rc=$SECOND_RC)"; else fail "second daemon must be rejected"; fi
case "$SECOND_OUT" in
  *"another rabby daemon is already running"*) pass "second daemon reports clear single-instance lock error" ;;
  *) printf '%s\n' "$SECOND_OUT" >&2; fail "second daemon missing clear lock error" ;;
esac

# ---------------------------------------------------------------------------
# 2. Profile: list / validate / show / save / conflict / watch (YAML-only)
# ---------------------------------------------------------------------------
echo "[2] profile commands (YAML-only)"
run_cli profile list
expect_rc 0 "profile list exits 0"
expect_out '"id": "local-e2e"' "profile list includes YAML profile"
expect_out '"id": "save-e2e"' "profile list includes second YAML profile"
expect_out '"kind": "terminal"' "profile kind reported as terminal"
expect_out_not '"id": "ignored-e2e"' ".toml profile is ignored by discovery"

run_cli profile validate local-e2e
expect_rc 0 "profile validate local-e2e exits 0"
expect_out '"result": "diagnostics"' "validate returns diagnostics"
expect_out '"data": []' "local-e2e has no diagnostics"

run_cli profile validate save-e2e
expect_rc 0 "profile validate save-e2e (YAML) exits 0"
expect_out '"data": []' "save-e2e YAML has no diagnostics"

# A TOML-only id is not a known Profile (legacy .toml files are no longer loaded).
run_cli profile validate ignored-e2e
[ "$CLI_RC" != "0" ] && pass "validate of .toml-only profile exits non-zero" || fail "ignored .toml profile must not be loaded"
expect_out '"code": "not_found"' "ignored .toml profile returns not_found"

run_cli profile show save-e2e
expect_rc 0 "profile show save-e2e exits 0"
expect_out '"format": "yaml"' "profile show reports yaml format"
expect_out '"revision": 1' "profile show reports revision 1"
expect_out 'name: \"E2E Save\"' "profile show returns raw YAML content"

# Save conflict: stale revision must be rejected without overwriting disk.
run_cli profile save save-e2e --revision 99 --file "$TMP/save-v2.yaml"
[ "$CLI_RC" != "0" ] && pass "stale revision save exits non-zero" || fail "stale revision save must fail"
expect_out '"code": "revision_conflict"' "stale revision maps to revision_conflict"
run_cli profile show save-e2e
expect_out 'name: \"E2E Save\"' "conflicting save did not overwrite disk"

# Correct revision succeeds and re-parses YAML diagnostics.
run_cli profile save save-e2e --revision 1 --file "$TMP/save-v2.yaml"
expect_rc 0 "save with correct revision exits 0"
expect_out '"result": "saved"' "save returns saved response"
expect_out '"revision": 2' "save bumps revision to 2"
run_cli profile show save-e2e
expect_out 'name: \"E2E Save v2\"' "saved YAML content persisted"
expect_out '"revision": 2' "revision persisted after save"
run_cli profile validate save-e2e
expect_out '"data": []' "saved YAML profile still validates cleanly"

# Saving unchanged YAML is a no-op (hash match keeps revision).
run_cli profile save local-e2e --revision 1 --file "$PROFILES/local-e2e.yaml"
expect_rc 0 "saving unchanged YAML keeps revision (no-op hash match)"

# profile watch: subscribe, edit a profile file, expect change events.
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" profile watch --max-events 2 --timeout-ms 10000 \
  >"$TMP/watch.out" 2>"$TMP/watch.err" &
WATCH_PID=$!
sleep 0.8
printf '\n# e2e watch edit\n' >> "$PROFILES/local-e2e.yaml"
WATCH_RC=0
wait "$WATCH_PID" || WATCH_RC=$?
CLI_OUT="$(cat "$TMP/watch.out" 2>/dev/null)"
if [ "$WATCH_RC" = "0" ]; then pass "profile watch exits 0 after events"; else fail "profile watch exited $WATCH_RC"; fi
expect_out '"event":"profileChanged"' "profile watch prints profileChanged event"
expect_out '"id":"local-e2e"' "profile watch event names edited profile"
expect_out '"revision":2' "profile watch reports bumped revision"
expect_out '"event":"profileDiagnostics"' "profile watch prints diagnostics event"

# ---------------------------------------------------------------------------
# 3. Session: open / list / input / wait / snapshot / resize / stream / close
# ---------------------------------------------------------------------------
echo "[3] session lifecycle + command.run"
run_cli session open local-e2e
expect_rc 0 "session open exits 0"
expect_out '"result": "session"' "session open returns session info"
SID="$(json_str session_id)"
if [ -n "$SID" ]; then pass "captured session id $SID"; else fail "could not parse session id"; fi

run_cli session list
expect_rc 0 "session list exits 0"
expect_out "\"id\": \"$SID\"" "session list includes opened session"
expect_out "\"focused_session_id\": \"$SID\"" "newly opened session is focused automatically"

run_cli session focus
expect_rc 0 "session focus (query) exits 0"
expect_out '"focused": true' "session focus query reports focused"
expect_out "\"session_id\": \"$SID\"" "session focus query returns opened session"

run_cli session focus s-does-not-exist
[ "$CLI_RC" != "0" ] && pass "focusing unknown session exits non-zero" || fail "focus unknown session must fail"
expect_out '"code": "not_found"' "focus unknown session returns not_found"

run_cli session resize "$SID" --cols 100 --rows 30
expect_rc 0 "session resize exits 0"
expect_out '"result": "ok"' "session resize returns ok"

MARKER="E2E_READY_9f3a"
run_cli session input "$SID" --data "echo $MARKER"
expect_rc 0 "session input exits 0"
run_cli session wait "$SID" --text "$MARKER" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "session wait finds echoed marker"
expect_out '"result": "waitMatched"' "session wait returns waitMatched"
expect_out "\"session_id\": \"$SID\"" "session wait reports session id"

run_cli session wait "$SID" --text "NEVER_APPEARS_XYZ" --timeout-ms 500 --interval-ms 100
[ "$CLI_RC" != "0" ] && pass "session wait times out with non-zero exit" || fail "session wait timeout must exit non-zero"
expect_out '"code": "wait_timeout"' "session wait timeout returns JSON error code"

run_cli session snapshot "$SID"
expect_rc 0 "session snapshot exits 0"
expect_out '"result": "snapshot"' "snapshot response type"
expect_out "$MARKER" "snapshot contains marker text"
# Default text snapshot (without --json) prints rendered terminal content.
CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" session snapshot "$SID" 2>"$TMP/cli.err")"
CLI_RC=$?
expect_rc 0 "session snapshot default text exits 0"
expect_out "$MARKER" "default text snapshot contains marker text"
case "$CLI_OUT" in
  "{"*) fail "default text snapshot must not be JSON" ;;
  *) pass "default text snapshot is not JSON" ;;
esac

# Live session-log recording toggle: query -> on -> truly writes log -> off.
run_cli session logging "$SID"
expect_rc 0 "session logging query exits 0"
expect_out '"recording": false' "session logging defaults to off"
run_cli session logging "$SID" --on
expect_rc 0 "session logging --on exits 0"
expect_out '"recording": true' "session logging --on starts recording"
run_cli session list
expect_out '"recording": true' "session list reports live recording state"
LOG_MARKER="LOG_E2E_MARKER_51c9"
run_cli session input "$SID" --data "echo $LOG_MARKER"
expect_rc 0 "session input while recording exits 0"
run_cli session wait "$SID" --text "$LOG_MARKER" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "recorded marker rendered"
run_cli session logging "$SID" --off
expect_rc 0 "session logging --off exits 0"
expect_out '"recording": false' "session logging --off stops recording"
if grep -q "$LOG_MARKER" "$LOGS"/* 2>/dev/null; then
  pass "session recorder wrote real session output to the safe log dir"
else
  fail "session recorder did not write output to $LOGS"
fi
run_cli session logging "$SID"
expect_out '"recording": false' "session logging query after stop reports off"
run_cli session reconnect "$SID"
expect_rc 0 "session reconnect on connected session exits 0 (idempotent)"
expect_out '"accepted": true' "session reconnect reports accepted"
expect_out "\"id\": \"$SID\"" "session reconnect keeps the same session id"
run_cli session reconnect s-does-not-exist
[ "$CLI_RC" != "0" ] && pass "reconnect of unknown session exits non-zero" || fail "reconnect unknown session must fail"
expect_out '"code": "not_found"' "reconnect unknown session returns not_found"

# session stream: subscribe, send input, expect one TerminalDelta event.
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" session stream "$SID" --max-events 1 --timeout-ms 10000 \
  >"$TMP/stream.out" 2>"$TMP/stream.err" &
STREAM_PID=$!
sleep 0.8
run_cli session input "$SID" --data "echo STREAM_MARKER_42"
expect_rc 0 "session input during stream exits 0"
STREAM_RC=0
wait "$STREAM_PID" || STREAM_RC=$?
CLI_OUT="$(cat "$TMP/stream.out" 2>/dev/null)"
if [ "$STREAM_RC" = "0" ]; then pass "session stream exits 0 after one delta"; else fail "session stream exited $STREAM_RC"; fi
expect_out '"result":"snapshot"' "session stream prints initial snapshot (last_seq=0)"
expect_out '"event":"terminalDelta"' "session stream prints terminalDelta event"
expect_out "\"session_id\":\"$SID\"" "terminalDelta carries session id"

# command.run: parameter validation, shell escaping, delivery to session.
run_cli command run local-e2e greet --arg name=world --target "session:$SID"
expect_rc 0 "command run greet exits 0"
expect_out '"result": "ok"' "command run returns ok"
run_cli session wait "$SID" --text "hello" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "command run output reached the session"

run_cli command run local-e2e greet --arg name=evil --target "session:$SID"
[ "$CLI_RC" != "0" ] && pass "command run rejects invalid choice" || fail "invalid choice must fail"
expect_out '"code": "invalid_choice"' "invalid choice error code"

run_cli command run local-e2e greet --target "session:$SID"
[ "$CLI_RC" != "0" ] && pass "command run rejects missing required parameter" || fail "missing parameter must fail"
expect_out '"code": "missing_parameter"' "missing parameter error code"

run_cli command run local-e2e greet --arg nope=1 --target "session:$SID"
[ "$CLI_RC" != "0" ] && pass "command run rejects unknown parameter" || fail "unknown parameter must fail"
expect_out '"code": "unknown_parameter"' "unknown parameter error code"

# Focus switching: open a second session, focus the first, verify `--target active`
# routes to the focused session even when another session id is passed as hint.
run_cli session open local-e2e
expect_rc 0 "second session open exits 0"
SID2="$(json_str session_id)"
if [ -n "$SID2" ]; then pass "captured second session id $SID2"; else fail "could not parse second session id"; fi
run_cli session list
expect_out "\"focused_session_id\": \"$SID2\"" "opening a second session moves focus to it"

run_cli session focus "$SID"
expect_rc 0 "session focus switch exits 0"
expect_out '"result": "sessionFocus"' "session focus returns sessionFocus"
expect_out '"focused": true' "session focus switch reports focused"
expect_out "\"session_id\": \"$SID\"" "session focus switch returns target id"

FOCUS_MARKER="CLI_FOCUS_ACTIVE_7b1e"
run_cli session input "$SID2" --target active --data "echo $FOCUS_MARKER"
expect_rc 0 "active-target input with non-focused hint exits 0"
run_cli session wait "$SID" --text "$FOCUS_MARKER" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "active-target input reached focused session"
run_cli session snapshot "$SID2"
expect_rc 0 "non-focused session snapshot exits 0"
expect_out_not "$FOCUS_MARKER" "active-target input did not leak into hint session"

# command.run defaults to active -> focused session.
run_cli command run local-e2e greet --arg name=world
expect_rc 0 "command run without target exits 0"
expect_out '"target": "active"' "command run defaulted to active target"
run_cli session wait "$SID" --text "hello" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "command run defaulted to focused session"

# Background / non-focusing CLI mode: open/input/wait/snapshot/command/close
# must leave Core's focused session (SID) untouched.
run_cli --background session open local-e2e
expect_rc 0 "background session open exits 0"
SIDBG="$(json_str session_id)"
if [ -n "$SIDBG" ]; then pass "captured background session id $SIDBG"; else fail "could not parse background session id"; fi
if [ "$SIDBG" != "$SID" ]; then pass "background session is distinct from focused session"; else fail "background session id equals focused"; fi
run_cli session list
expect_out "\"focused_session_id\": \"$SID\"" "background open did not change focused_session_id"

BG_MARKER="CLI_BG_MARK_4c9f"
run_cli session input "$SIDBG" --background --data "echo $BG_MARKER"
expect_rc 0 "background session input exits 0"
run_cli session list
expect_out "\"focused_session_id\": \"$SID\"" "background input did not change focused_session_id"
run_cli --background session snapshot "$SIDBG"
expect_rc 0 "background session snapshot exits 0"
run_cli --background session wait "$SIDBG" --text "$BG_MARKER" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "background input reached background session"
run_cli session snapshot "$SID"
expect_out_not "$BG_MARKER" "background input did not leak into focused session"
run_cli --background command run local-e2e greet --arg name=bob --session "$SIDBG"
expect_rc 0 "background command run exits 0"
expect_out "\"target\": \"session:$SIDBG\"" "background command run targeted explicit session"
run_cli session wait "$SIDBG" --text "hello" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "background command run output reached background session"
run_cli session list
expect_out "\"focused_session_id\": \"$SID\"" "background command run did not change focused_session_id"
run_cli --background session focus "$SIDBG"
expect_rc 0 "explicit focus ignores background flag and still focuses"
expect_out "\"session_id\": \"$SIDBG\"" "explicit focus in background mode selected target"
run_cli session focus "$SID"
expect_rc 0 "restore focused session exits 0"
run_cli session close "$SIDBG"
expect_rc 0 "background session close exits 0"
run_cli session focus
expect_out "\"session_id\": \"$SID\"" "closing background session kept focused session"
run_cli --background session focus "s-does-not-exist-bg"
[ "$CLI_RC" != "0" ] && pass "explicit focus of unknown session still fails in background mode" || fail "focus unknown in background mode must fail"
expect_out '"code": "not_found"' "background explicit focus unknown returns not_found"

# Closing the focused session falls back to the remaining session.
run_cli session focus "$SID2"
expect_rc 0 "session focus second exits 0"
run_cli session close "$SID2"
expect_rc 0 "close focused second session exits 0"
run_cli session focus
expect_rc 0 "focus query after closing focused session exits 0"
expect_out "\"session_id\": \"$SID\"" "closing focused session falls back to remaining session"

run_cli session close "$SID"
expect_rc 0 "session close exits 0"
expect_out '"result": "ok"' "session close returns ok"
run_cli session list
expect_rc 0 "session list after close exits 0"
case "$CLI_OUT" in *"\"id\": \"$SID\""*) fail "closed session still listed" ;; *) pass "closed session removed from list" ;; esac
expect_out '"focused_session_id": null' "focus clears when the last session closes"
run_cli session focus
expect_out '"focused": false' "session focus query reports no focus after last close"

# In-place reconnect after a local process exit: same session id, old output
# preserved, new shell usable; failed/unknown cases return structured errors.
echo "[3b] session reconnect in place"
run_cli session open local-e2e
expect_rc 0 "session open for reconnect exits 0"
SID_R="$(json_str session_id)"
if [ -n "$SID_R" ]; then pass "captured reconnect session id $SID_R"; else fail "could not parse reconnect session id"; fi
RECONNECT_A="RECONNECT_A_2f4d"
RECONNECT_B="RECONNECT_B_8a10"
run_cli session input "$SID_R" --data "echo $RECONNECT_A"
run_cli session wait "$SID_R" --text "$RECONNECT_A" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "reconnect test first marker rendered"
run_cli session input "$SID_R" --data "exit"
RECONNECT_STATE=""
for ((i = 0; i < 80; i++)); do
  run_cli session list
  if printf '%s' "$CLI_OUT" | grep -q '"state": "Disconnected"'; then
    RECONNECT_STATE="Disconnected"
    break
  fi
  sleep 0.15
done
if [ "$RECONNECT_STATE" = "Disconnected" ]; then
  pass "local process exit moves session to Disconnected (retryable, not Closed)"
else
  fail "session did not become Disconnected after process exit"
fi
run_cli session reconnect "$SID_R"
expect_rc 0 "session reconnect exits 0"
expect_out '"result": "sessionReconnect"' "session reconnect returns sessionReconnect"
expect_out '"accepted": true' "session reconnect accepted"
expect_out "\"id\": \"$SID_R\"" "session reconnect preserves session id"
run_cli session reconnect "$SID_R"
expect_rc 0 "duplicate reconnect click is coalesced"
expect_out '"accepted": true' "duplicate reconnect accepted without error"
RECONNECT_CONNECTED=0
for ((i = 0; i < 100; i++)); do
  run_cli session list
  if printf '%s' "$CLI_OUT" | grep -q '"state": "Connected"'; then
    RECONNECT_CONNECTED=1
    break
  fi
  sleep 0.15
done
if [ "$RECONNECT_CONNECTED" = "1" ]; then
  pass "reconnected session returned to Connected"
else
  fail "reconnected session never became Connected"
fi
run_cli session list
if [ "$(printf '%s' "$CLI_OUT" | grep -c "\"id\": \"$SID_R\"")" = "1" ]; then
  pass "reconnect did not create a duplicate session/tab"
else
  fail "reconnect created duplicate sessions"
fi
run_cli session input "$SID_R" --data "echo $RECONNECT_B"
run_cli session wait "$SID_R" --text "$RECONNECT_B" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "reconnected shell accepts input"
run_cli session snapshot "$SID_R"
expect_out "$RECONNECT_A" "reconnect preserved prior output/scrollback"
expect_out "$RECONNECT_B" "reconnect shows new output"
run_cli session close "$SID_R"
expect_rc 0 "reconnect session close exits 0"

# ---------------------------------------------------------------------------
# 4. attach: no-GUI streaming view + line input forwarding
# ---------------------------------------------------------------------------
echo "[4] attach"
run_cli session open local-e2e
expect_rc 0 "session open for attach exits 0"
SID_ATTACH="$(json_str session_id)"
if [ -n "$SID_ATTACH" ]; then pass "captured attach session id $SID_ATTACH"; else fail "could not parse attach session id"; fi
printf 'echo ATTACH_MARK_77\r\n' | HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" attach "$SID_ATTACH" --timeout-ms 5000 \
  >"$TMP/attach.out" 2>"$TMP/attach.err"
ATTACH_RC=$?
CLI_OUT="$(cat "$TMP/attach.out" 2>/dev/null)"
if [ "$ATTACH_RC" = "0" ]; then pass "attach exits 0 after timeout"; else fail "attach exited $ATTACH_RC"; fi
expect_out "ATTACH_MARK_77" "attach streamed output from input command"
run_cli session close "$SID_ATTACH"
expect_rc 0 "attach session close exits 0"

# ---------------------------------------------------------------------------
# 5. secret commands (local OS keychain; never prints/accepts values via argv)
# ---------------------------------------------------------------------------
echo "[5] secret commands"
SECRET_URI="secret://e2e/pt-e2e-$RANDOM/password"
run_cli secret status "not-a-uri"
[ "$CLI_RC" != "0" ] && pass "secret status rejects invalid URI" || fail "invalid URI must fail"
expect_out '"code": "secret_invalid_format"' "invalid secret URI error code"
expect_out_not 'not-a-uri' "invalid secret error does not echo raw argument"

run_cli secret status "$SECRET_URI"
if [ "$CLI_RC" = "0" ]; then
  expect_out '"configured": false' "secret status reports not configured before set"

  CLI_OUT="$(printf 'e2e-secret-value-%s\n' "$$" | HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" --json secret set "$SECRET_URI" 2>"$TMP/cli.err")"
  CLI_RC=$?
  expect_rc 0 "secret set (stdin) exits 0"
  expect_out '"result": "secretSet"' "secret set returns secretSet"
  expect_out '"configured": true' "secret set reports configured"
  expect_out_not 'e2e-secret-value' "secret set never echoes the secret value"

  run_cli secret status "$SECRET_URI"
  expect_rc 0 "secret status after set exits 0"
  expect_out '"configured": true' "secret status reports configured after set"
  expect_out_not 'e2e-secret-value' "secret status never prints the secret value"

  ENV_URI="secret://e2e/pt-e2e-$RANDOM/token"
  CLI_OUT="$(E2E_ENV_SECRET='env-secret-value-123' HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" --json secret set "$ENV_URI" --from-env E2E_ENV_SECRET 2>"$TMP/cli.err")"
  CLI_RC=$?
  expect_rc 0 "secret set --from-env exits 0"
  expect_out_not 'env-secret-value-123' "secret set --from-env never echoes the secret value"

  run_cli secret delete "$ENV_URI"
  expect_rc 0 "secret delete exits 0"
  expect_out '"result": "secretDeleted"' "secret delete returns secretDeleted"
  run_cli secret status "$ENV_URI"
  expect_out '"configured": false' "secret status reports not configured after delete"

  run_cli secret delete "$ENV_URI"
  [ "$CLI_RC" != "0" ] && pass "deleting missing secret exits non-zero" || fail "deleting missing secret must fail"
  expect_out '"code": "secret_not_found"' "missing secret delete maps to secret_not_found"

  # Clean up the remaining entry.
  run_cli secret delete "$SECRET_URI"
  expect_rc 0 "cleanup secret delete exits 0"
else
  expect_out 'secret_backend_unavailable' "keyring unavailable reported as explicit JSON error (no panic)"
  echo "  note: OS keychain backend unavailable in this environment: set/delete verified only via error path"
fi

# ---------------------------------------------------------------------------
# 6. profile import
# ---------------------------------------------------------------------------
echo "[6] profile import"
IMPORT_SRC="$TMP/import-src.yaml"
cat > "$IMPORT_SRC" <<EOF
schema_version: 1
id: imported-e2e
kind: terminal
name: Imported E2E
connection:
  type: local
${LOCAL_SHELL_YAML}
EOF
run_cli profile import "$IMPORT_SRC"
expect_rc 0 "profile import exits 0"
expect_out '"result": "profileImported"' "profile import returns profileImported"
expect_out '"id": "imported-e2e"' "profile import reports imported id"
if [ -f "$DATA_DIR/profiles/imported-e2e.yaml" ]; then pass "import wrote user profile file"; else fail "import did not write user profile file"; fi

SEEN=0
for ((i = 0; i < 40; i++)); do
  run_cli profile show imported-e2e
  if [ "$CLI_RC" = "0" ]; then SEEN=1; break; fi
  sleep 0.2
done
if [ "$SEEN" = "1" ]; then pass "Core watcher reloaded imported profile"; else fail "Core did not see imported profile"; fi
expect_out 'Imported E2E' "imported profile content visible through Core"
expect_out '"format": "yaml"' "imported profile reported as yaml"

# duplicate import rejected unless --force
run_cli profile import "$IMPORT_SRC"
[ "$CLI_RC" != "0" ] && pass "duplicate import exits non-zero" || fail "duplicate import must fail"
expect_out '"code": "profile_exists"' "duplicate import returns profile_exists"

cat > "$TMP/import-src-v2.yaml" <<EOF
schema_version: 1
id: imported-e2e
kind: terminal
name: Imported E2E v2
connection:
  type: local
${LOCAL_SHELL_YAML}
EOF
run_cli profile import "$TMP/import-src-v2.yaml" --force
expect_rc 0 "import --force overwrites existing user profile"
if grep -q "Imported E2E v2" "$DATA_DIR/profiles/imported-e2e.yaml"; then pass "import --force updated file content"; else fail "import --force did not update content"; fi

# invalid profile rejected with diagnostics
cat > "$TMP/import-bad.yaml" <<'EOF'
schema_version: 1
id: import-bad
kind: terminal
unknown_field: 42
EOF
run_cli profile import "$TMP/import-bad.yaml"
[ "$CLI_RC" != "0" ] && pass "invalid import exits non-zero" || fail "invalid import must fail"
expect_out '"code": "import_invalid"' "invalid import returns import_invalid"
if [ ! -f "$DATA_DIR/profiles/import-bad.yaml" ]; then pass "invalid import wrote nothing"; else fail "invalid import must not write a file"; fi

# --id overrides the imported id and serializes the profile
cat > "$TMP/import-src2.yaml" <<EOF
schema_version: 1
id: original-id
kind: terminal
name: Renamed Import
connection:
  type: local
${LOCAL_SHELL_YAML}
EOF
run_cli profile import "$TMP/import-src2.yaml" --id custom-e2e
expect_rc 0 "profile import --id exits 0"
expect_out '"id": "custom-e2e"' "profile import --id reports overridden id"
if grep -q "id: custom-e2e" "$DATA_DIR/profiles/custom-e2e.yaml" 2>/dev/null; then pass "import --id rewrote profile id"; else fail "import --id did not rewrite profile id"; fi

# imports of built-in ids are protected
cat > "$TMP/import-builtin.yaml" <<'EOF'
schema_version: 1
id: global
kind: global
EOF
run_cli profile import "$TMP/import-builtin.yaml"
[ "$CLI_RC" != "0" ] && pass "importing built-in id exits non-zero" || fail "built-in id import must fail"
expect_out '"code": "profile_exists"' "built-in id import returns profile_exists"

# TOML import is rejected with a clear unsupported_format JSON error.
cat > "$TMP/import-src.toml" <<'EOF'
schema_version = 1
id = "imported-toml"
kind = "terminal"
name = "Imported TOML"
EOF
run_cli profile import "$TMP/import-src.toml"
[ "$CLI_RC" != "0" ] && pass "profile import .toml exits non-zero" || fail "profile import .toml must fail"
expect_out '"code": "unsupported_format"' "profile import .toml returns unsupported_format"
expect_out 'no longer supported' "profile import .toml error explains TOML is unsupported"
expect_out 'YAML (.yaml/.yml)' "profile import .toml error points to YAML-only support"
if [ ! -f "$DATA_DIR/profiles/imported-toml.yaml" ] && [ ! -f "$DATA_DIR/profiles/imported-toml.toml" ]; then
  pass "rejected TOML import wrote nothing"
else
  fail "rejected TOML import must not write a file"
fi

# Non-YAML extensions are rejected too.
cat > "$TMP/import-src.json" <<'EOF'
{"schema_version": 1, "id": "imported-json", "kind": "terminal"}
EOF
run_cli profile import "$TMP/import-src.json"
[ "$CLI_RC" != "0" ] && pass "profile import .json exits non-zero" || fail "profile import .json must fail"
expect_out '"code": "unsupported_format"' "profile import .json returns unsupported_format"

# ---------------------------------------------------------------------------
# 7. mcp_server diagnostics (invalid global configuration)
# ---------------------------------------------------------------------------
echo "[7] mcp_server diagnostics"
run_cli profile validate mcp-config-bad
expect_rc 0 "validate mcp-config-bad exits 0"
expect_out 'profile.semantic.mcp_http_token_required' "HTTP transport without token diagnosed"
expect_out 'profile.semantic.mcp_autostart_requires_token' "auto_start without token diagnosed"
expect_out 'profile.semantic.mcp_bind_non_loopback' "non-loopback bind diagnosed"
expect_out 'profile.semantic.mcp_access_rule_invalid' "invalid CIDR access rule diagnosed"
expect_out 'profile.semantic.mcp_unknown_tool' "unknown permission tool diagnosed"
expect_out 'profile.semantic.mcp_forbidden_tool' "secret-like permission tool diagnosed"

# ---------------------------------------------------------------------------
# 8. CLI auto-start of Core (detached background launch)
# ---------------------------------------------------------------------------
echo "[8] CLI auto-start Core"
# Test-only isolation allows separate isolated daemons per socket in one data root.
CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_CORE="$CORE_NATIVE" RABBY_TEST_ISOLATED=1 "$CLI" --socket "$AUTO_SOCKET" --json daemon status 2>"$TMP/cli.err")"
CLI_RC=$?
expect_rc 0 "daemon status auto-starts Core when not running"
expect_out '"result": "coreStatus"' "auto-started Core answers status"
expect_out '"protocol_version": 2' "auto-started Core handshake works"

CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_CORE="$CORE_NATIVE" RABBY_TEST_ISOLATED=1 "$CLI" --socket "$AUTO_SOCKET" --json daemon status 2>"$TMP/cli.err")"
CLI_RC=$?
expect_rc 0 "second daemon status connects directly to existing Core"
expect_out '"result": "coreStatus"' "direct connection returns status"

# Concurrent invocations race safely (single instance lock + socket wait).
( HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_CORE="$CORE_NATIVE" RABBY_TEST_ISOLATED=1 "$CLI" --socket "$AUTO_SOCKET2" --json daemon status >"$TMP/auto-a.out" 2>"$TMP/auto-a.err"; echo $? >"$TMP/auto-a.rc" ) &
AUTO_PA=$!
( HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_CORE="$CORE_NATIVE" RABBY_TEST_ISOLATED=1 "$CLI" --socket "$AUTO_SOCKET2" --json daemon status >"$TMP/auto-b.out" 2>"$TMP/auto-b.err"; echo $? >"$TMP/auto-b.rc" ) &
AUTO_PB=$!
wait "$AUTO_PA" 2>/dev/null || true
wait "$AUTO_PB" 2>/dev/null || true
AUTO_A_RC="$(cat "$TMP/auto-a.rc" 2>/dev/null || echo 1)"
AUTO_B_RC="$(cat "$TMP/auto-b.rc" 2>/dev/null || echo 1)"
if [ "$AUTO_A_RC" = "0" ] && [ "$AUTO_B_RC" = "0" ]; then
  pass "concurrent CLI invocations both succeed with one Core"
else
  CLI_OUT="$(cat "$TMP/auto-a.out" "$TMP/auto-a.err" "$TMP/auto-b.out" "$TMP/auto-b.err" 2>/dev/null)"
  fail "concurrent auto-start failed (rc $AUTO_A_RC / $AUTO_B_RC)"
fi
if grep -q '"result": "coreStatus"' "$TMP/auto-a.out" && grep -q '"result": "coreStatus"' "$TMP/auto-b.out"; then
  pass "both concurrent invocations returned coreStatus"
else
  fail "concurrent auto-start outputs missing coreStatus"
fi

# Missing/broken Core binary produces a structured error (no panic).
CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_CORE="$TMP_NATIVE/no-such-core" RABBY_TEST_ISOLATED=1 "$CLI" --socket "pt-e2e-nobin-$$-$RANDOM" --json daemon status 2>"$TMP/cli.err")"
CLI_RC=$?
[ "$CLI_RC" != "0" ] && pass "missing core executable exits non-zero" || fail "missing core executable must fail"
expect_out '"code": "core_not_found"' "missing core executable returns core_not_found"

# ---------------------------------------------------------------------------
# 9. `rabby mcp` requires --json and never starts Core
# ---------------------------------------------------------------------------
echo "[9] rabby mcp requires --json and does not start Core"
MCP_MISSING_SOCKET="pt-e2e-mcp-missing-$$-$RANDOM"
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_CORE="$TMP_NATIVE/no-such-core" \
  "$CLI" --socket "$MCP_MISSING_SOCKET" mcp --profile local-e2e </dev/null \
  >"$TMP/cli-mcp-plain.out" 2>"$TMP/cli-mcp-plain.err"
MCP_PLAIN_RC=$?
if [ "$MCP_PLAIN_RC" != "0" ]; then pass "rabby mcp without --json exits non-zero"; else fail "rabby mcp without --json must fail"; fi
if grep -q -- '--json' "$TMP/cli-mcp-plain.err" && grep -q 'never starts Core' "$TMP/cli-mcp-plain.err"; then
  pass "rabby mcp without --json prints human usage hint mentioning --json and Core boundary"
else
  CLI_OUT="$(cat "$TMP/cli-mcp-plain.err" 2>/dev/null)"; fail "rabby mcp usage hint incomplete"
fi
if [ -s "$TMP/cli-mcp-plain.out" ]; then fail "rabby mcp without --json wrote stdout"; else pass "rabby mcp without --json stdout stayed clean"; fi
# With explicit --json, stdio MCP mode runs (and still never launches Core).
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" RABBY_CORE="$TMP_NATIVE/no-such-core" \
  "$CLI" --socket "$MCP_MISSING_SOCKET" mcp --json --profile local-e2e </dev/null \
  >"$TMP/cli-mcp.out" 2>"$TMP/cli-mcp.err"
CLI_MCP_RC=$?
if [ "$CLI_MCP_RC" != "0" ]; then pass "cli mcp --json --profile without Core exits non-zero"; else fail "cli mcp --json --profile without Core must fail"; fi
if grep -q 'core_unavailable' "$TMP/cli-mcp.err"; then pass "cli mcp --json reports structured core_unavailable"; else
  CLI_OUT="$(cat "$TMP/cli-mcp.err" 2>/dev/null)"; fail "cli mcp --json missing core_unavailable error"
fi
if grep -q 'core_not_found' "$TMP/cli-mcp.err"; then fail "cli mcp --json must not attempt to launch Core"; else pass "cli mcp --json did not attempt to launch Core"; fi
if [ -s "$TMP/cli-mcp.out" ]; then fail "cli mcp --json wrote non-MCP output to stdout on failure"; else pass "cli mcp --json stdout stayed clean"; fi

# ---------------------------------------------------------------------------
# Done
# ---------------------------------------------------------------------------
echo "ALL E2E CHECKS PASSED ($CHECKS assertions)"
exit 0
