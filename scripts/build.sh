#!/usr/bin/env bash
# Orpheus — one command for people who don't know Rust (BLD-03):
#   bootstrap (check prerequisites) → build → run.
#
# Usage: scripts/build.sh [--release] [--skip-bootstrap] [--no-run] [-- app args]
#   --release         optimised build
#   --skip-bootstrap  build even if prerequisites are reported missing
#                     (also: ORPHEUS_SKIP_BOOTSTRAP=1)
#   --no-run          only build
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

RELEASE=()
SKIP_BOOTSTRAP="${ORPHEUS_SKIP_BOOTSTRAP:-0}"
RUN=1
APP_ARGS=()
while [ $# -gt 0 ]; do
    case "$1" in
        --release) RELEASE=(--release) ;;
        --skip-bootstrap) SKIP_BOOTSTRAP=1 ;;
        --no-run) RUN=0 ;;
        --) shift; APP_ARGS=("$@"); break ;;
        -h|--help) sed -n '2,9p' "$ROOT/scripts/build.sh"; exit 0 ;;
        *) echo "Unknown option: $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done

if [ "$SKIP_BOOTSTRAP" != "1" ]; then
    if ! "$ROOT/scripts/bootstrap.sh"; then
        cat >&2 <<'MSG'

Не все зависимости установлены (см. «What to do» выше).
Some prerequisites are missing (see "What to do" above).

Исправьте их или попробуйте собрать всё равно / Fix them, or try building anyway:
    scripts/build.sh --skip-bootstrap
(Qt 6 обязателен для UI (sd-ui); libmpv/PDFium подгружаются во время работы /
 Qt 6 is required for the UI (sd-ui); libmpv/PDFium are loaded at run time)
MSG
        exit 1
    fi
fi

# cxx-qt finds Qt via QMAKE. On Apple Silicon use the native Homebrew Qt unless the user chose
# one (an x86_64 Qt under /usr/local would not link). xtask does the same; exported here so
# plain `cargo` calls made by this script agree.
if [ -z "${QMAKE:-}" ] && [ "$(uname -s)" = "Darwin" ] && [ "$(uname -m)" = "arm64" ] \
    && [ -x /opt/homebrew/opt/qt/bin/qmake6 ]; then
    export QMAKE=/opt/homebrew/opt/qt/bin/qmake6
fi

cargo xtask build "${RELEASE[@]+"${RELEASE[@]}"}"

if [ "$RUN" = "1" ]; then
    if [ ${#APP_ARGS[@]} -gt 0 ]; then
        cargo xtask run "${RELEASE[@]+"${RELEASE[@]}"}" -- "${APP_ARGS[@]}"
    else
        cargo xtask run "${RELEASE[@]+"${RELEASE[@]}"}"
    fi
fi
