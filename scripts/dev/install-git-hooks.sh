#!/usr/bin/env bash
# Enable tracked Git hooks (docs index + i18n checks) for this repository.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
git -C "$root" config core.hooksPath scripts/git-hooks
chmod +x "$root/scripts/git-hooks/pre-commit" 2>/dev/null || true
echo "git hooks enabled: core.hooksPath=scripts/git-hooks"
