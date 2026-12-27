#!/usr/bin/env bash
# End-to-end smoke test for Dotterm Plugin Host + CLI plugin management.
#
#   scripts/e2e/run-plugin-e2e.sh
#
# Prerequisites: `cargo build -p dotterm-core -p dotterm-cli` (or BIN_DIR=...).
# Uses an isolated temp HOME/Profile/plugin directory and a unique Core socket
# so it never touches the default Core or other parallel agent runs.
# Covers: CLI plugin validate (local), CLI plugin enable/disable editing user
# global.yaml, Core plugin discovery/status/contributions, watcher-driven
# reload starting/stopping the external plugin process, native session logging
# (independent of plugins), the read-only `logs` CLI command, absence of
# builtin plugin IDs, and forbidden grants.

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
CLI="$BIN_DIR/dotterm$EXE"
for bin in "$CORE" "$CLI"; do
  if [ ! -x "$bin" ]; then
    echo "missing binary: $bin (run: cargo build -p dotterm-core -p dotterm-cli)" >&2
    exit 2
  fi
done

to_native() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi
}

TMP="$(mktemp -d "${TMPDIR:-/tmp}/dt-plugin-e2e.XXXXXX")"
HOME_DIR="$TMP/home"
PLUGINS="$TMP/plugins"
DATA_DIR="$TMP/data"
mkdir -p "$HOME_DIR" "$PLUGINS" "$DATA_DIR"
cp -R "$ROOT/examples/plugins/hello-plugin" "$PLUGINS/hello-plugin"
# Example defaults to the PowerShell entry on Windows; on POSIX point at the .sh wrapper.
if [ "$IS_WINDOWS" = "0" ]; then
  sed -i 's#bin/hello-plugin.ps1#bin/hello-plugin.sh#' "$PLUGINS/hello-plugin/plugin.yaml"
fi

SOCKET="dt-plugin-e2e-$$-$RANDOM"
CORE_PID=""
CORE_NATIVE="$(to_native "$CORE")"
HOME_NATIVE="$(to_native "$HOME_DIR")"
PLUGINS_NATIVE="$(to_native "$PLUGINS")"
DATA_NATIVE="$(to_native "$DATA_DIR")"
# Terminal Profile used by the builtin-logging session recording checks.
PROFILES_DIR="$DATA_DIR/profiles"
mkdir -p "$PROFILES_DIR"
if [ "$IS_WINDOWS" = "1" ]; then
  LOCAL_SHELL_YAML='  shell:
    program: cmd.exe
    args: ["/Q"]'
else
  LOCAL_SHELL_YAML='  shell:
    program: /bin/sh'
fi
cat > "$PROFILES_DIR/builtin-e2e.yaml" <<EOF
schema_version: 1
id: builtin-e2e
kind: terminal
name: Builtin Plugin E2E
connection:
  type: local
${LOCAL_SHELL_YAML}
EOF
# Seed a user global.yaml containing a comment so plugin enable/disable checks
# that the line-based patch preserves existing user comments.
cat > "$PROFILES_DIR/global.yaml" <<'EOF'
# user global profile comment
schema_version: 1
id: global
kind: global
app:
  theme: graphite-dark
EOF
# Isolate the shared data layout (profiles/logs/state/plugins) for the CLI and
# Core processes launched by this script.
export DOTTERM_DATA_DIR="$DATA_NATIVE"
CLI_OUT=""
CLI_RC=0
CHECKS=0

kill_core_for_socket() {
  local sock="$1"
  [ -z "$sock" ] && return 0
  if [ "$IS_WINDOWS" = "1" ]; then
    powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { \$_.Name -eq 'dotterm-core.exe' -and \$_.CommandLine -like '*$sock*' } | ForEach-Object { Stop-Process -Id \$_.ProcessId -Force -ErrorAction SilentlyContinue }" >/dev/null 2>&1 || true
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
  tail -n 50 "$TMP/core.log" 2>/dev/null >&2
  exit 1
}
expect_rc() { if [ "$CLI_RC" = "$1" ]; then pass "$2"; else fail "$2 (expected exit $1, got $CLI_RC)"; fi; }
expect_out() { case "$CLI_OUT" in *"$1"*) pass "$2" ;; *) fail "$2 (missing '$1')" ;; esac; }
expect_out_not() { case "$CLI_OUT" in *"$1"*) fail "$2 (unexpected '$1' in output)" ;; *) pass "$2" ;; esac; }
json_str() { printf '%s' "$CLI_OUT" | tr -d '\r' | grep -m1 "\"$1\"" | sed -E "s/.*\"$1\": *\"?([^\",]*)\"?,?.*/\1/"; }
wait_for_log_marker() {
  local marker="$1" dir="$2" tries=0
  while [ "$tries" -lt 100 ]; do
    if grep -rq "$marker" "$dir" 2>/dev/null; then return 0; fi
    tries=$((tries + 1))
    sleep 0.1
  done
  return 1
}

run_cli() {
  CLI_OUT="$(HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CLI" --socket "$SOCKET" "$@" 2>"$TMP/cli.err")"
  CLI_RC=$?
  return 0
}

# 1. Local validate on the checked-in example.
run_cli plugin validate "$(to_native "$ROOT/examples/plugins/hello-plugin")"
expect_rc 0 "plugin validate exits 0"
expect_out '"valid": true' "example plugin validates"
expect_out 'com.dotterm.example.hello' "validate reports plugin id"
expect_out '"location": "session_toolbar_more"' "validate exposes declarative toolbar contribution"

# 2. Forbidden permissions are rejected locally.
run_cli plugin enable com.dotterm.example.hello --operation secret.resolve
if [ "$CLI_RC" != "0" ]; then pass "forbidden secret permission rejected"; else fail "secret permission must be rejected"; fi
expect_out_not "null" "error output is structured JSON"

# 3. Enable + explicit grants in user global.yaml.
run_cli plugin enable com.dotterm.example.hello \
  --operation session.list \
  --operation session.read \
  --operation hooks.subscribe \
  --event session.opened \
  --event session.closed \
  --event session.state_changed
expect_rc 0 "plugin enable exits 0"
expect_out '"enabled": true' "enable writes entry"
expect_out '"session.read"' "granted operations persisted"
GLOBAL_YAML="$DATA_DIR/profiles/global.yaml"
if [ -f "$GLOBAL_YAML" ] && grep -q "com.dotterm.example.hello:" "$GLOBAL_YAML"; then
  pass "user global.yaml contains plugins entry"
else
  fail "user global.yaml missing plugins entry"
fi
if grep -q "# user global profile comment" "$GLOBAL_YAML" && grep -q "theme: graphite-dark" "$GLOBAL_YAML"; then
  pass "plugin enable preserved existing user global.yaml comments"
else
  fail "plugin enable dropped existing user global.yaml comments"
fi

# 4. Start Core with the isolated plugin directory.
HOME="$HOME_NATIVE" USERPROFILE="$HOME_NATIVE" "$CORE" \
  --socket "$SOCKET" \
  --plugin-dir "$PLUGINS_NATIVE" \
  --log-level info >"$TMP/core.log" 2>&1 &
CORE_PID=$!

ready=0
for _ in $(seq 1 100); do
  run_cli core status
  if [ "$CLI_RC" = "0" ]; then ready=1; break; fi
  sleep 0.1
done
[ "$ready" = "1" ] && pass "Core started" || fail "Core did not become ready"

# The line-patched user global.yaml must still be valid YAML after enable.
run_cli profile validate global
expect_rc 0 "global.yaml validates after plugin enable patch"
expect_out '"result": "diagnostics"' "profile validate returns diagnostics"
expect_out_not '"severity": "error"' "global.yaml has no validation errors after plugin enable"

# 5. Plugin is discovered, enabled, starts and exposes contributions.
running=0
for _ in $(seq 1 150); do
  run_cli plugin list
  case "$CLI_OUT" in
    *'"id": "com.dotterm.example.hello"'*'"state": "running"'*) running=1; break ;;
  esac
  sleep 0.1
done
[ "$running" = "1" ] && pass "enabled plugin process reached running state" || fail "plugin did not reach running state"
expect_out '"label": "问候"' "plugin list exposes toolbar/action contribution"
expect_out '"effective_operations"' "plugin list exposes effective permissions"
expect_out '"granted_operations"' "plugin list exposes grants"
expect_out_not "secret://" "plugin list contains no secret references"

# 6. Disable -> Core watcher reloads and stops the plugin process.
run_cli plugin disable com.dotterm.example.hello
expect_rc 0 "plugin disable exits 0"
expect_out '"enabled": false' "disable preserves entry with enabled=false"
disabled=0
for _ in $(seq 1 100); do
  run_cli plugin list
  case "$CLI_OUT" in
    *'"id": "com.dotterm.example.hello"'*'"state": "disabled"'*) disabled=1; break ;;
  esac
  sleep 0.1
done
[ "$disabled" = "1" ] && pass "disabled plugin stops and reports disabled state" || fail "plugin did not become disabled"
if grep -q "# user global profile comment" "$GLOBAL_YAML" && grep -q "theme: graphite-dark" "$GLOBAL_YAML"; then
  pass "plugin disable preserved existing user global.yaml comments"
else
  fail "plugin disable dropped existing user global.yaml comments"
fi
run_cli profile validate global
expect_rc 0 "global.yaml validates after plugin disable patch"
expect_out_not '"severity": "error"' "global.yaml has no validation errors after plugin disable"

# 7. Builtin plugin ids are not listed (native features now).
run_cli plugin list
expect_out_not '"id": "com.dotterm.builtin.logging"' "plugin list omits builtin logging"
expect_out_not '"id": "com.dotterm.builtin.command-bar"' "plugin list omits builtin command-bar"
expect_out_not '"kind": "builtin"' "plugin list omits builtin kind"
run_cli plugin status com.dotterm.builtin.logging
expect_out '"code": "plugin_not_found"' "builtin-style id status returns plugin_not_found"

# 8. Native logging works independently of plugins: live recording writes output.
run_cli session open builtin-e2e
expect_rc 0 "session open with native logging exits 0"
SID="$(json_str session_id)"
if [ -n "$SID" ]; then pass "captured builtin-e2e session id $SID"; else fail "could not parse session id"; fi
run_cli session logging "$SID"
expect_rc 0 "session logging query works natively"
expect_out '"recording": false' "session logging defaults to off"
run_cli session logging "$SID" --on
expect_rc 0 "session logging --on works natively"
expect_out '"recording": true' "session logging --on starts recording"
BUILTIN_LOG_MARKER="NATIVE_LOG_MARKER_7c1e"
run_cli session input "$SID" --data "echo $BUILTIN_LOG_MARKER"
run_cli session wait "$SID" --text "$BUILTIN_LOG_MARKER" --timeout-ms 15000 --interval-ms 150
expect_rc 0 "logged marker rendered"
run_cli session logging "$SID" --off
expect_rc 0 "session logging --off works natively"
expect_out '"recording": false' "session logging --off stops recording"
LOG_DIR="$DATA_DIR/logs/sessions"
if wait_for_log_marker "$BUILTIN_LOG_MARKER" "$LOG_DIR"; then
  pass "native logging wrote session output to the safe log dir"
else
  fail "native logging did not write output to $LOG_DIR"
fi

# 9. Builtin-style config entries never produce builtin plugins; native logging keeps working.
run_cli plugin disable com.dotterm.builtin.logging
expect_rc 0 "plugin disable builtin-style id exits 0"
run_cli session logging "$SID"
expect_rc 0 "native session logging works independently of plugin config"
expect_out '"recording": false' "native session logging query still works"
run_cli logs --dir "$(to_native "$LOG_DIR")"
expect_rc 0 "native logs command exits 0 (not plugin-gated)"
expect_out '"result": "logs"' "logs command returns structured result"
expect_out '"files": [' "logs command lists log file metadata"
expect_out_not "$BUILTIN_LOG_MARKER" "logs command never returns log file contents"
run_cli session close "$SID"
expect_rc 0 "closing builtin-e2e session exits 0"

echo "plugin e2e: $CHECKS checks passed"
