#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

if [[ "${EUID}" -eq 0 ]]; then
    DEFAULT_PREFIX="/usr/local"
else
    DEFAULT_PREFIX="${HOME}/.local"
fi

PREFIX="${PREFIX:-${DEFAULT_PREFIX}}"
DESTDIR="${DESTDIR:-}"
DO_BUILD=1
DO_CONFIG=1
DO_UNINSTALL=0

BINARIES=(ufm unframed ufm-msg unframed-msg)

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]

Build and install unframed (ufm) binaries, desktop entry, and default config.

Options:
  --prefix <dir>    Installation prefix (default: ${DEFAULT_PREFIX})
  --destdir <dir>   Staging root directory for packaging (default: empty)
  --no-build        Skip 'cargo build --release' and install existing binaries
  --no-config       Do not install default user config file
  --uninstall       Remove installed binaries and desktop entry
  -h, --help        Show this help message and exit

Environment variables:
  PREFIX            Same as --prefix
  DESTDIR           Same as --destdir
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix)
            [[ $# -ge 2 ]] || { echo "error: --prefix requires an argument" >&2; exit 1; }
            PREFIX="$2"
            shift 2
            ;;
        --prefix=*)
            PREFIX="${1#*=}"
            shift
            ;;
        --destdir)
            [[ $# -ge 2 ]] || { echo "error: --destdir requires an argument" >&2; exit 1; }
            DESTDIR="$2"
            shift 2
            ;;
        --destdir=*)
            DESTDIR="${1#*=}"
            shift
            ;;
        --no-build)
            DO_BUILD=0
            shift
            ;;
        --no-config)
            DO_CONFIG=0
            shift
            ;;
        --uninstall)
            DO_UNINSTALL=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown option: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

BIN_DIR="${DESTDIR}${PREFIX}/bin"
APP_DIR="${DESTDIR}${PREFIX}/share/applications"
DESKTOP_DST="${APP_DIR}/unframed.desktop"

if [[ "${DO_UNINSTALL}" -eq 1 ]]; then
    echo "==> Uninstalling unframed (ufm) from ${DESTDIR}${PREFIX}..."
    for bin in "${BINARIES[@]}"; do
        if [[ -e "${BIN_DIR}/${bin}" ]]; then
            rm -f "${BIN_DIR}/${bin}"
            echo "    removed ${BIN_DIR}/${bin}"
        fi
    done
    if [[ -e "${DESKTOP_DST}" ]]; then
        rm -f "${DESKTOP_DST}"
        echo "    removed ${DESKTOP_DST}"
    fi
    if [[ -z "${DESTDIR}" ]] && command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true
    fi
    echo "==> Uninstall complete (user config files were left untouched)."
    exit 0
fi

if [[ "${DO_BUILD}" -eq 1 ]]; then
    echo "==> Building release binaries..."
    (cd "${REPO_ROOT}" && cargo build --release)
fi

TARGET_DIR="${REPO_ROOT}/target/release"
for bin in "${BINARIES[@]}"; do
    if [[ ! -x "${TARGET_DIR}/${bin}" ]]; then
        echo "error: missing built binary: ${TARGET_DIR}/${bin}" >&2
        echo "hint: run without --no-build or execute 'cargo build --release' first." >&2
        exit 1
    fi
done

echo "==> Installing binaries to ${BIN_DIR}..."
for bin in "${BINARIES[@]}"; do
    install -Dm755 "${TARGET_DIR}/${bin}" "${BIN_DIR}/${bin}"
    echo "    installed ${BIN_DIR}/${bin}"
done

if [[ -f "${REPO_ROOT}/files/unframed.desktop" ]]; then
    echo "==> Installing desktop entry to ${DESKTOP_DST}..."
    install -Dm644 "${REPO_ROOT}/files/unframed.desktop" "${DESKTOP_DST}"
    if [[ -z "${DESTDIR}" ]] && command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true
    fi
fi

if [[ "${DO_CONFIG}" -eq 1 && -z "${DESTDIR}" && -f "${REPO_ROOT}/files/config" ]]; then
    CONFIG_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/ufm"
    CONFIG_DST="${CONFIG_DIR}/config"
    if [[ ! -e "${CONFIG_DST}" ]]; then
        install -Dm644 "${REPO_ROOT}/files/config" "${CONFIG_DST}"
        echo "==> Installed default config to ${CONFIG_DST}"
    else
        echo "==> Keeping existing config at ${CONFIG_DST}"
    fi
fi

if [[ -z "${DESTDIR}" ]]; then
    echo "==> Verifying installation..."
    "${BIN_DIR}/ufm" --version

    case ":${PATH}:" in
        *":${PREFIX}/bin:"*) ;;
        *)
            echo "note: ${PREFIX}/bin is not in your PATH."
            echo "      add 'export PATH=\"${PREFIX}/bin:\$PATH\"' to your shell profile."
            ;;
    esac
fi

echo "==> Installation complete."
