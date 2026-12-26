#!/usr/bin/env bash
# Performance acceptance suite (docs/10 §8), runnable on Windows Git Bash:
#   1. Profile 100 full load            <= 500 ms  (in-process Registry timing)
#   2. Profile hot update               <= 300 ms  (external file write -> Registry event)
#   3. Local Shell start                <= 1.5 s   (real dotterm-core.exe + dotterm.exe, 10-run median)
#   4. Core shutdown -> client notified <= 3 s     (core.shutdown / IPC close seen by CLI stream)
#   5. 10 SSH sessions                             (delegated to scripts/runtime/run-ssh-stress.sh;
#                                                   set PT_PERF_SSH=1 to run it, not duplicated here)
#
# Prerequisites: cargo build -p dotterm-core -p dotterm-cli, Windows Git Bash for 3/4.
#   bash scripts/perf/run-perf.sh
# Set KEEP_TMP=1 to keep logs/profiles. Results template: scripts/perf/README.md.

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_DIR="${BIN_DIR:-$ROOT/target/debug}"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WINDOWS=1 ;;
  *) IS_WINDOWS=0 ;;
esac

PASS=0
FAIL=0
check() { # name value target [unit]
  local name="$1" value="$2" target="$3" unit="${4:-ms}" ok
  ok="$(awk -v v="$value" -v t="$target" 'BEGIN { print (v <= t) ? 1 : 0 }')"
  if [ "$ok" = "1" ]; then
    PASS=$((PASS + 1))
    printf 'PASS  %-42s %8s %-3s (target <= %s %s)\n' "$name" "$value" "$unit" "$target" "$unit"
  else
    FAIL=$((FAIL + 1))
    printf 'FAIL  %-42s %8s %-3s (target <= %s %s)\n' "$name" "$value" "$unit" "$target" "$unit"
  fi
}

ms_now() { echo $(( $(date +%s%N) / 1000000 )); }

echo "== [1/5] Profile 100 load + hot update (cargo test, ignored perf tests)"
PERF_OUT="$(cd "$ROOT" && cargo test -p dotterm-core --bin dotterm-core perf_profile -- --ignored --nocapture --test-threads=1 2>&1)"
PERF_RC=$?
echo "$PERF_OUT" | grep -E "PERF |^test result" | sed 's/^/  /'
LOAD_MS="$(printf '%s\n' "$PERF_OUT" | sed -n 's/.*profile_load_100_ms=\([0-9.]*\).*/\1/p' | head -1)"
HOT_MS="$(printf '%s\n' "$PERF_OUT" | sed -n 's/.*hot_update_ms=\([0-9.]*\).*/\1/p' | head -1)"
if [ "$PERF_RC" != "0" ] || [ -z "$LOAD_MS" ] || [ -z "$HOT_MS" ]; then
  echo "FAIL  perf_profile tests did not produce measurements (rc=$PERF_RC)" >&2
  exit 1
fi
check "profile_load_100" "$LOAD_MS" 500
check "profile_hot_update" "$HOT_MS" 300

if [ "$IS_WINDOWS" != "1" ]; then
  echo "SKIP  local shell start / core shutdown measurements (Windows Git Bash only)"
else
  CORE="$BIN_DIR/dotterm-core.exe"
  CLI="$BIN_DIR/dotterm.exe"
  for bin in "$CORE" "$CLI"; do
    if [ ! -x "$bin" ]; then
      echo "missing binary: $bin (run: cargo build -p dotterm-core -p dotterm-cli)" >&2
      exit 2
    fi
  done

  RUNTIME_DIR="$ROOT/scripts/runtime"
  TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-perf.XXXXXX")"
  PROFILES="$TMP/profiles"
  HOME_DIR="$TMP/home"
  mkdir -p "$PROFILES" "$HOME_DIR"
  WIN_PROFILES="$(cygpath -m "$PROFILES")"
  # Isolate the shared data layout (logs/state/profiles/plugins) in this temp dir.
  export DOTTERM_DATA_DIR="$(cygpath -m "$TMP/data")"
  mkdir -p "$TMP/data"
  CORE_WIN="$(cygpath -w "$CORE")"
  LAUNCH_PS1="$(cygpath -w "$RUNTIME_DIR/launch-core.ps1")"
  CTRL_PS1="$(cygpath -w "$RUNTIME_DIR/send-ctrl.ps1")"
  UNIQUE="$$-$RANDOM"
  SOCK="pt-perf-$UNIQUE"
  CORE_PIDS=""

  cleanup() {
    for pid in $CORE_PIDS; do
      powershell.exe -NoProfile -Command "Stop-Process -Id $pid -Force -ErrorAction SilentlyContinue" >/dev/null 2>&1 || true
    done
    sleep 0.3
    if [ "${KEEP_TMP:-0}" = "1" ]; then echo "kept temp dir: $TMP"; else rm -rf "$TMP" 2>/dev/null || true; fi
  }
  trap cleanup EXIT

  cat > "$PROFILES/local-perf.yaml" <<EOF
schema_version: 1
id: local-perf
kind: terminal
name: Local Perf
connection:
  type: local
  shell:
    program: cmd.exe
  cwd: "~"
EOF

  cli_json() { local sock="$1"; shift; HOME="$HOME_DIR" "$CLI" --socket "$sock" "$@" 2>"$TMP/cli.err"; }
  json_str() { printf '%s' "$1" | tr -d '\r' | grep -m1 "\"$2\"" | sed -E "s/.*\"$2\": *\"?([^\",]*)\"?,?.*/\1/"; }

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
    if HOME="$HOME_DIR" "$CLI" --socket "$SOCK" core status >/dev/null 2>&1; then READY=1; break; fi
    sleep 0.1
  done
  [ "$READY" = "1" ] || { cat "$TMP/core.out" "$TMP/core.err" >&2; echo "Core not ready" >&2; exit 1; }

  echo "== [2/5] Local Shell start (10 runs, real dotterm-core.exe + dotterm.exe)"
  TIMES=""
  for i in $(seq 1 10); do
    T0="$(ms_now)"
    OUT="$(cli_json "$SOCK" session open local-perf)"
    T1="$(ms_now)"
    SID="$(json_str "$OUT" id)"
    if [ -z "$SID" ]; then
      echo "$OUT" >&2
      echo "FAIL  local session open run $i" >&2
      exit 1
    fi
    TIMES="$TIMES $((T1 - T0))"
    cli_json "$SOCK" session close "$SID" >/dev/null
  done
  SORTED="$(printf '%s\n' $TIMES | sort -n | tr '\n' ' ')"
  MEDIAN="$(printf '%s\n' $TIMES | sort -n | awk '{a[NR]=$1} END { printf "%.1f", (a[5]+a[6])/2.0 }')"
  MAX="$(printf '%s\n' $TIMES | sort -n | tail -1)"
  echo "  runs_ms=[${SORTED% }] median=${MEDIAN} max=${MAX}"
  check "local_shell_start_median_10" "$MEDIAN" 1500

  echo "== [3/5] Core shutdown -> client notified (CLI session stream)"
  OUT="$(cli_json "$SOCK" session open local-perf)"
  SID_SH="$(json_str "$OUT" id)"
  [ -n "$SID_SH" ] || { echo "$OUT" >&2; echo "FAIL  open session for shutdown test" >&2; exit 1; }
  HOME="$HOME_DIR" "$CLI" --socket "$SOCK" session stream "$SID_SH" --max-events 0 --timeout-ms 15000 \
    > "$TMP/stream.out" 2>&1 &
  STREAM_PID=$!
  sleep 0.5
  T0="$(ms_now)"
  timeout 15 powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$CTRL_PS1" -TargetPid "$CPID" -EventCode 1 > "$TMP/ctrl.out" 2>&1
  STREAM_EXIT_MS=""
  for ((i = 0; i < 600; i++)); do
    if ! kill -0 "$STREAM_PID" 2>/dev/null; then STREAM_EXIT_MS="$(ms_now)"; break; fi
    sleep 0.01
  done
  wait "$STREAM_PID" 2>/dev/null
  if [ -z "$STREAM_EXIT_MS" ]; then
    kill "$STREAM_PID" 2>/dev/null || true
    echo "FAIL  CLI stream client did not exit after Core shutdown" >&2
    FAIL=$((FAIL + 1))
  else
    SHUTDOWN_MS=$((STREAM_EXIT_MS - T0))
    echo "  client_notified_ms=${SHUTDOWN_MS} (includes PowerShell Ctrl+Break helper startup)"
    check "core_shutdown_client_notified" "$SHUTDOWN_MS" 3000
  fi
  ALIVE_PS1="$(cygpath -w "$RUNTIME_DIR/process-alive.ps1")"
  for ((i = 0; i < 100; i++)); do
    if ! powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$ALIVE_PS1" -ProcessId "$CPID" >/dev/null 2>&1; then break; fi
    sleep 0.1
  done
  if grep -q "Core shutdown complete" "$TMP/core.out" 2>/dev/null; then
    echo "  core log: Core shutdown signal received / Core shutdown complete"
  else
    echo "  WARN  core log missing 'Core shutdown complete' (stream.out: $(head -c 200 "$TMP/stream.out" 2>/dev/null))"
  fi
  CORE_PIDS="$(echo " $CORE_PIDS " | sed "s/ $CPID / /")"

  echo "== [4/5] 10 SSH sessions: delegated to scripts/runtime/run-ssh-stress.sh"
  if [ "${PT_PERF_SSH:-0}" = "1" ]; then
    bash "$RUNTIME_DIR/run-ssh-stress.sh" && PASS=$((PASS + 1)) || FAIL=$((FAIL + 1))
  else
    echo "  SKIP  set PT_PERF_SSH=1 to run the real 10-session SSH stress (needs WSL sshd env);"
    echo "        script: scripts/runtime/run-ssh-stress.sh (unchanged, reports throughput/RSS itself)"
  fi
fi

echo "== Summary: PASS=$PASS FAIL=$FAIL"
[ "$FAIL" = "0" ] || exit 1
echo "PERF ACCEPTANCE PASSED"
