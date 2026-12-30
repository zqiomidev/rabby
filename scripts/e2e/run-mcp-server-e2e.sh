#!/usr/bin/env bash
# End-to-end test for rabby MCP Server (stdio + Streamable HTTP).
#
# Runs on Windows Git Bash (MINGW/MSYS) and Unix-like systems:
#   scripts/e2e/run-mcp-server-e2e.sh
#
# Builds `core` and `cli`, starts an isolated Core daemon (temp
# --profile-dir + unique --socket), writes the `local-mcp` Profile fixture and a
# writable `global` Profile, then runs the mcp-server integration tests against
# it. The tests speak real MCP (initialize -> tools/list -> tools/call) over
# stdio, raw JSON-RPC and Streamable HTTP (Bearer token auth), drive a real
# local PTY through Core, and verify:
#   - token 401/200 and no token leakage (keychain-backed when available)
#   - permission matrix (allow/deny/default/whitelist/hard-forbidden secrets)
#   - --profile default session and --close-on-exit
#   - core_unavailable without spawning Core (mcp-server and `rabby mcp --json`)
#
# The shared MCP Server library lives in `crates/mcp-server`; tests drive stdio through
# `rabby mcp --json` and embedded Streamable HTTP through Core (no standalone mcp-server exe).
#
# Env:
#   SKIP_BUILD=1  skip `cargo build -p rabby-core -p rabby-cli`
#   KEEP_TMP=1    keep the temp directory (Core log + Profile fixtures)
#   BIN_DIR=...   override the binary directory (default: target/debug)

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

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  echo "Building core and cli..."
  (cd "$ROOT" && cargo build -p rabby-core -p rabby-cli) || {
    echo "cargo build failed" >&2
    exit 2
  }
fi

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

TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-mcp-e2e.XXXXXX")"
PROFILES="$TMP/profiles"
HOME_DIR="$TMP/home"
WORK_DIR="$TMP/work"
DATA_DIR="$TMP/data"
mkdir -p "$PROFILES" "$HOME_DIR" "$WORK_DIR" "$DATA_DIR"
SOCKET="pt-mcp-e2e-$$-$RANDOM"
CORE_PID=""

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

PROFILE_DIR_NATIVE="$(to_native "$PROFILES")"
WORK_DIR_NATIVE="$(to_native "$WORK_DIR")"
DATA_NATIVE="$(to_native "$DATA_DIR")"
CLI_NATIVE="$(to_native "$CLI")"
# Isolate the shared data layout (profiles/logs/state/plugins) for Core and the
# MCP Server / CLI processes started by the cargo tests.
export RABBY_DATA_DIR="$DATA_NATIVE"

if [ "$IS_WINDOWS" = "1" ]; then
  LOCAL_SHELL_YAML="  shell:
    program: cmd.exe
    args: [\"/Q\"]"
else
  LOCAL_SHELL_YAML="  shell:
    program: /bin/sh"
fi

cat > "$PROFILES/local-mcp.yaml" <<EOF
schema_version: 1
id: local-mcp
kind: terminal
name: MCP E2E Local Shell
connection:
  type: local
${LOCAL_SHELL_YAML}
  cwd: '${WORK_DIR_NATIVE}'
terminal:
  scrollback_lines: 5000
quick_commands:
  - id: greet
    command: echo \${name}_OK
    parameters:
      - name: name
        required: true
EOF

# Writable global Profile (Extra scope overrides the built-in read-only one);
# permission/auth tests rewrite it through Core and restore this default.
cat > "$PROFILES/global.yaml" <<'EOF'
schema_version: 1
id: global
kind: global
name: Global
mcp_server:
  enabled: true
  session_access:
    allow_temporary: true
EOF

echo "Starting isolated Core on socket $SOCKET (profiles: $PROFILE_DIR_NATIVE)"
HOME="$HOME_DIR" RABBY_SOCKET="$SOCKET" "$CORE" \
  --socket "$SOCKET" --profile-dir "$PROFILE_DIR_NATIVE" --log-level info \
  >"$TMP/rabby-daemon.log" 2>&1 &
CORE_PID=$!

READY=0
for ((i = 0; i < 150; i++)); do
  if grep -q "Core daemon listening" "$TMP/rabby-daemon.log" 2>/dev/null && kill -0 "$CORE_PID" 2>/dev/null; then
    READY=1
    break
  fi
  sleep 0.1
done
if [ "$READY" != "1" ]; then
  echo "Core did not become ready on socket $SOCKET" >&2
  cat "$TMP/rabby-daemon.log" >&2
  exit 1
fi
echo "Core ready (pid $CORE_PID)"

echo "Running MCP Server e2e tests (rabby mcp --json stdio + raw JSON-RPC + embedded Core HTTP + permissions + cli mcp)..."
(cd "$ROOT" && \
  PT_E2E_SOCKET="$SOCKET" PT_E2E_PROFILE_ID="local-mcp" PT_E2E_REQUIRE_CORE=1 \
  PT_CORE_BIN="$CORE" PT_CLI_BIN="$CLI_NATIVE" \
  cargo test -p rabby-mcp-server --test e2e -- --nocapture --test-threads=1)
TEST_RC=$?
if [ "$TEST_RC" != "0" ]; then
  echo "MCP Server e2e tests FAILED (exit $TEST_RC)" >&2
  echo "--- core log tail ---" >&2
  tail -n 60 "$TMP/rabby-daemon.log" >&2
  exit "$TEST_RC"
fi
echo "MCP SERVER E2E CHECKS PASSED"
exit 0
