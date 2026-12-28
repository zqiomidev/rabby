#!/usr/bin/env bash
# 10 concurrent SSH sessions stress/acceptance against real WSL OpenSSH sshd:
#   - concurrent heavy output on 10 SSH sessions through Core's real
#     Supervisor/Actor/SSH adapter path (session.open/session.input)
#   - verifies monotonic delta seq, bounded ring (overflow -> snapshot), snapshot
#     recovery after ring overflow, Core event-bus health, RSS stability across
#     rounds (bounded 10k scrollback)
#   - prints real RSS / throughput / latency summary
#
# Requires WSL Ubuntu-24.04 root access (wsl.exe):
#   scripts/runtime/run-ssh-stress.sh
# Tunables via env: PT_STRESS_LINES (default 30000), PT_STRESS_ROUNDS (2),
#   PT_STRESS_BP_LINES (360), PT_STRESS_SESSIONS (10).

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
RUNTIME_DIR="$ROOT/scripts/runtime"
source "$RUNTIME_DIR/wsl-test-env.sh"

TMP="$(mktemp -d "${TMPDIR:-/tmp}/pt-ssh-stress.XXXXXX")"
cleanup() {
  if [ "${KEEP_SSHD:-0}" != "1" ]; then
    stop_wsl_sshd >/dev/null 2>&1 || true
  fi
  if [ "${KEEP_TMP:-0}" = "1" ]; then
    echo "kept temp dir: $TMP"
  else
    rm -rf "$TMP" 2>/dev/null || true
  fi
}
trap cleanup EXIT

echo "[setup] WSL sshd test environment"
ensure_wsl_ssh_env >/dev/null || { echo "FAIL: WSL env setup" >&2; exit 1; }
start_wsl_sshd >/dev/null || { echo "FAIL: sshd start" >&2; exit 1; }
copy_wsl_private_key "$TMP/id_ed25519" || { echo "FAIL: copy key" >&2; exit 1; }
KEY_WIN="$(cygpath -m "$TMP/id_ed25519")"
echo "  ok: sshd 127.0.0.1:${PT_SSH_PORT} user ${PT_SSH_USER}; key=$KEY_WIN"

cd "$ROOT" || exit 1
PT_STRESS_SSH_PORT="$PT_SSH_PORT" \
PT_STRESS_SSH_USER="$PT_SSH_USER" \
PT_STRESS_SSH_KEY="$KEY_WIN" \
cargo test -p rabby-daemon --bin rabby-daemon stress_ten_ssh_sessions -- --ignored --nocapture --test-threads=1
RC=$?
if [ "$RC" != "0" ]; then
  echo "STRESS FAILED (cargo test rc=$RC)" >&2
  exit "$RC"
fi
echo "SSH STRESS CHECKS PASSED"
