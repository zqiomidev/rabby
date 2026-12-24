#!/usr/bin/env bash
# One-shot WSL test environment helper (optional; Windows Git Bash):
#   - verifies wsl.exe, the target distribution and root access
#   - prints WSL version / kernel / available distributions
#   - optionally prepares the dedicated SSH test user + key for
#     scripts/runtime/run-ssh-stress.sh (via scripts/runtime/wsl-test-env.sh)
#
# Usage:
#   scripts/runtime/wsl-env.sh              # check WSL distro + bash availability
#   scripts/runtime/wsl-env.sh --check      # same as above
#   scripts/runtime/wsl-env.sh --ssh-env    # also prepare ptcore user + ed25519 key
#   WSL_DISTRO=Debian scripts/runtime/wsl-env.sh
#
# Does not modify the shared sshd 2222 / telnetd 2323 test setup.

set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
WSL_DISTRO="${WSL_DISTRO:-Ubuntu-24.04}"
MODE="${1:---check}"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) ;;
  *) echo "SKIP: wsl-env.sh is Windows-only" >&2; exit 0 ;;
esac

if ! command -v wsl.exe >/dev/null 2>&1; then
  echo "FAIL: wsl.exe not found on PATH (install WSL: wsl --install)" >&2
  exit 1
fi

echo "[1] distributions (wsl.exe --list --quiet)"
if ! DISTROS="$(wsl.exe --list --quiet 2>/dev/null | tr -d '\0\r')"; then
  echo "FAIL: wsl.exe --list --quiet failed (WSL not installed/enabled?)" >&2
  exit 1
fi
echo "$DISTROS" | sed 's/^/  - /'
if ! printf '%s\n' "$DISTROS" | tr -d ' ' | grep -qi "^${WSL_DISTRO}\$"; then
  echo "FAIL: distribution '$WSL_DISTRO' not found (set WSL_DISTRO=...)" >&2
  exit 1
fi
echo "  ok: '$WSL_DISTRO' present"

echo "[2] root access + shell probe"
if ! WSL_OUT="$(wsl.exe -d "$WSL_DISTRO" -u root --exec bash -lc 'echo "kernel=$(uname -r) shell=$SHELL user=$(id -un)"; command -v bash >/dev/null && echo "bash=ok"' 2>&1)"; then
  echo "FAIL: cannot run commands as root in '$WSL_DISTRO': $WSL_OUT" >&2
  exit 1
fi
printf '%s\n' "$WSL_OUT" | tr -d '\r' | sed 's/^/  /'
printf '%s' "$WSL_OUT" | grep -q "bash=ok" || { echo "FAIL: bash not available in '$WSL_DISTRO'" >&2; exit 1; }

if [ "$MODE" = "--ssh-env" ]; then
  echo "[3] preparing dedicated SSH test user/key (ptcore, sshd port 2223)"
  # shellcheck disable=SC1091
  source "$ROOT/scripts/runtime/wsl-test-env.sh"
  if ensure_wsl_ssh_env >/dev/null; then
    echo "  ok: ptcore user + key prepared in $PT_WSL_DIR (sshd port $PT_SSH_PORT)"
  else
    echo "FAIL: SSH test env preparation failed" >&2
    exit 1
  fi
  echo "  next: bash scripts/runtime/run-ssh-stress.sh  (or PT_PERF_SSH=1 bash scripts/perf/run-perf.sh)"
else
  echo "[3] ssh env not requested (use --ssh-env to prepare ptcore user/key)"
fi

echo "WSL ENV READY: $WSL_DISTRO (next: cargo build -p dotterm-core -p dotterm-cli && bash scripts/runtime/run-wsl-e2e.sh)"
