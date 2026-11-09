#!/usr/bin/env bash
# Orpheus — check build prerequisites (BLD-01/BLD-03). Thin wrapper over `cargo xtask bootstrap`.
# Usage: scripts/bootstrap.sh [--yes] [--strict]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v cargo >/dev/null 2>&1; then
    # rustup installs into ~/.cargo/bin; it may simply be missing from PATH in this shell.
    if [ -x "$HOME/.cargo/bin/cargo" ]; then
        export PATH="$HOME/.cargo/bin:$PATH"
    else
        cat >&2 <<'MSG'
Rust (cargo) не найден / Rust (cargo) was not found.

Установите Rust через rustup / Install Rust with rustup:
    https://rustup.rs
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

Затем откройте новый терминал и повторите / Then open a new terminal and re-run:
    scripts/bootstrap.sh
MSG
        exit 1
    fi
fi

exec cargo xtask bootstrap "$@"
