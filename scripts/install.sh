#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd -P)"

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

die() {
    echo "error: $*" >&2
    exit 1
}

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]

Build and install unframed (ufm) binaries with statically linked Optics,
desktop entry, and default config.

Optics discovery:
  - If a sibling Optics checkout exists at ../optics (or OPTICS_SOURCE_DIR is
    set), builds optimized static Optics archives in
    <optics>/build-static-release and links them directly.
  - Otherwise, links system-installed static Optics archives via pkg-config.

Options:
  --prefix <dir>    Installation prefix (default: ${DEFAULT_PREFIX})
  --destdir <dir>   Staging root directory for packaging (default: empty)
  --no-build        Skip 'cargo build --locked --release' and install existing binaries
  --no-config       Do not install default user config file
  --uninstall       Remove installed binaries and desktop entry
  -h, --help        Show this help message and exit

Environment variables:
  PREFIX            Same as --prefix
  DESTDIR           Same as --destdir
  OPTICS_SOURCE_DIR Path to Optics source checkout (optional)
  OPTICS_BUILD_DIR  Path to static Optics build directory (optional)
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix)
            [[ $# -ge 2 ]] || die "--prefix requires an argument"
            PREFIX="$2"
            shift 2
            ;;
        --prefix=*)
            PREFIX="${1#*=}"
            shift
            ;;
        --destdir)
            [[ $# -ge 2 ]] || die "--destdir requires an argument"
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

check_rpath() {
    local bin="$1"
    command -v readelf >/dev/null 2>&1 || return 0

    local rpaths
    rpaths=$(readelf -d -- "${bin}" | sed -n \
        's/.*(RPATH).*\[\(.*\)\]/\1/p; s/.*(RUNPATH).*\[\(.*\)\]/\1/p' | tr '\n' ':')
    [[ -z "${rpaths}" ]] && return 0

    local IFS=':'
    local entry
    for entry in ${rpaths}; do
        [[ -z "${entry}" ]] && continue
        case "${entry}" in
            /usr/lib|/usr/lib/*|/usr/lib64|/usr/lib64/*|/usr/local/lib|/usr/local/lib/*|/usr/local/lib64|/usr/local/lib64/*)
                ;;
            *)
                die "refusing to install ${bin} with non-system RPATH/RUNPATH: ${entry}"
                ;;
        esac
    done
}

check_no_optics_shared() {
    local bin="$1"
    command -v readelf >/dev/null 2>&1 || return 0

    local needed
    needed=$(readelf -d -- "${bin}" | sed -n \
        's/.*(NEEDED).*Shared library: \[\(liboptics_\(app\|window\|ui\|gfx\|text\)\.so[^]]*\)\]/\1/p')
    if [[ -n "${needed}" ]]; then
        die "refusing to install ${bin} with dynamically linked Optics library: ${needed}"
    fi
}

if [[ "${DO_BUILD}" -eq 1 ]]; then
    if [[ -f "${REPO_ROOT}/.cargo/config.toml" ]] && grep -Fqx '[patch."https://github.com/ming2k/optics"]' "${REPO_ROOT}/.cargo/config.toml"; then
        die "refusing production build in local Optics patch mode (.cargo/config.toml active); run scripts/install.sh from the canonical main worktree"
    fi
    command -v cargo >/dev/null 2>&1 || die "cargo not found in PATH"

    OPTICS_SRC=""
    if [[ -n "${OPTICS_SOURCE_DIR:-}" ]]; then
        OPTICS_SRC="$(cd -- "${OPTICS_SOURCE_DIR}" && pwd -P)"
        [[ -f "${OPTICS_SRC}/meson.build" ]] || die "OPTICS_SOURCE_DIR has no meson.build: ${OPTICS_SRC}"
    elif [[ -f "${REPO_ROOT}/../optics/meson.build" ]]; then
        OPTICS_SRC="$(cd -- "${REPO_ROOT}/../optics" && pwd -P)"
    fi

    if [[ -n "${OPTICS_SRC}" ]]; then
        command -v meson >/dev/null 2>&1 || die "meson not found in PATH (required to build static Optics from ${OPTICS_SRC})"
        OPTICS_BUILD="${OPTICS_BUILD_DIR:-${OPTICS_SRC}/build-static-release}"
        echo "==> Building static Optics (release) in ${OPTICS_BUILD}..."
        if [[ -f "${OPTICS_BUILD}/build.ninja" ]]; then
            meson configure "${OPTICS_BUILD}" \
                -Ddefault_library=static \
                -Dbuildtype=release \
                -Dtests=false \
                -Dexamples=false
        else
            meson setup "${OPTICS_BUILD}" "${OPTICS_SRC}" \
                -Ddefault_library=static \
                -Dbuildtype=release \
                -Dtests=false \
                -Dexamples=false
        fi
        meson compile -C "${OPTICS_BUILD}"

        echo "==> Building unframed (release) with statically linked Optics..."
        (
            cd -- "${REPO_ROOT}"
            unset CARGO_TARGET_DIR \
                OPTICS_DYNAMIC \
                OPTICS_APP_USE_INSTALLED OPTICS_WINDOW_USE_INSTALLED \
                OPTICS_UI_USE_INSTALLED OPTICS_GFX_USE_INSTALLED \
                OPTICS_APP_BUILD_DIR OPTICS_APP_SOURCE_DIR \
                OPTICS_WINDOW_BUILD_DIR OPTICS_WINDOW_SOURCE_DIR \
                OPTICS_UI_BUILD_DIR OPTICS_UI_SOURCE_DIR \
                OPTICS_GFX_BUILD_DIR OPTICS_GFX_SOURCE_DIR

            OPTICS_STATIC=1 \
            OPTICS_SOURCE_DIR="${OPTICS_SRC}" \
            OPTICS_BUILD_DIR="${OPTICS_BUILD}" \
                cargo build --locked --release
        )
    else
        command -v pkg-config >/dev/null 2>&1 || die "pkg-config not found in PATH"
        for mod in optics-app optics-window optics-ui optics-gfx; do
            if ! pkg-config --exists "${mod}" 2>/dev/null; then
                die "missing system Optics pkg-config module: ${mod} (install matching static Optics or place checkout at ../optics)"
            fi
        done

        echo "==> Building unframed (release) against system static Optics..."
        (
            cd -- "${REPO_ROOT}"
            unset CARGO_TARGET_DIR \
                OPTICS_DYNAMIC \
                OPTICS_BUILD_DIR OPTICS_SOURCE_DIR \
                OPTICS_APP_BUILD_DIR OPTICS_APP_SOURCE_DIR \
                OPTICS_WINDOW_BUILD_DIR OPTICS_WINDOW_SOURCE_DIR \
                OPTICS_UI_BUILD_DIR OPTICS_UI_SOURCE_DIR \
                OPTICS_GFX_BUILD_DIR OPTICS_GFX_SOURCE_DIR

            OPTICS_STATIC=1 \
            OPTICS_APP_USE_INSTALLED=1 \
            OPTICS_WINDOW_USE_INSTALLED=1 \
            OPTICS_UI_USE_INSTALLED=1 \
            OPTICS_GFX_USE_INSTALLED=1 \
                cargo build --locked --release
        )
    fi
fi

TARGET_DIR="${REPO_ROOT}/target/release"
for bin in "${BINARIES[@]}"; do
    bin_path="${TARGET_DIR}/${bin}"
    if [[ ! -x "${bin_path}" ]]; then
        die "missing built binary: ${bin_path} (run without --no-build or execute 'cargo build --locked --release' first)"
    fi
    check_rpath "${bin_path}"
    check_no_optics_shared "${bin_path}"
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
