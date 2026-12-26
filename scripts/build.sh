#!/usr/bin/env bash
# Orpheus — one-command build, install, or portable build (macOS / Linux):
#
# Usage: scripts/build.sh [OPTIONS] [-- app args]
#   --install         build release and install into the system application menu
#   --user            with --install on macOS: install to ~/Applications instead of /Applications
#   --portable        build a single self-contained portable executable in dist/
#   --release         optimised build (for run / --no-run)
#   --skip-bootstrap  build even if prerequisites are reported missing
#                     (also: ORPHEUS_SKIP_BOOTSTRAP=1)
#   --no-run          only build (do not launch)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

MODE="run"
RELEASE=()
INSTALL_ARGS=()
SKIP_BOOTSTRAP="${ORPHEUS_SKIP_BOOTSTRAP:-0}"
RUN=1
APP_ARGS=()
while [ $# -gt 0 ]; do
    case "$1" in
        --install) MODE="install" ;;
        --user) INSTALL_ARGS+=(--user) ;;
        --portable) MODE="portable" ;;
        --release) RELEASE=(--release) ;;
        --skip-bootstrap) SKIP_BOOTSTRAP=1 ;;
        --no-run) RUN=0 ;;
        --) shift; APP_ARGS=("$@"); break ;;
        -h|--help) sed -n '2,12p' "$ROOT/scripts/build.sh"; exit 0 ;;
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
(Qt 6 обязателен для интерфейса; FFmpeg и Poppler нужны во время работы для видео и PDF)
MSG
        exit 1
    fi
fi

# cxx-qt finds Qt via QMAKE. On Apple Silicon use the native Homebrew Qt unless the user chose
# one (an x86_64 Qt under /usr/local would not link).
if [ -z "${QMAKE:-}" ] && [ "$(uname -s)" = "Darwin" ] && [ "$(uname -m)" = "arm64" ] \
    && [ -x /opt/homebrew/opt/qt/bin/qmake6 ]; then
    export QMAKE=/opt/homebrew/opt/qt/bin/qmake6
fi

case "$MODE" in
    install)
        cargo xtask install "${INSTALL_ARGS[@]+"${INSTALL_ARGS[@]}"}"
        ;;
    portable)
        cargo xtask portable
        ;;
    run)
        cargo xtask build "${RELEASE[@]+"${RELEASE[@]}"}"
        if [ "$RUN" = "1" ]; then
            if [ ${#APP_ARGS[@]} -gt 0 ]; then
                cargo xtask run "${RELEASE[@]+"${RELEASE[@]}"}" -- "${APP_ARGS[@]}"
            else
                cargo xtask run "${RELEASE[@]+"${RELEASE[@]}"}"
            fi
        fi
        ;;
esac
