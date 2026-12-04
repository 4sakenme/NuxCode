#!/usr/bin/env bash
set -euo pipefail

# ==============================================================================
# NuxCode Installer — Liquid Glass Multi-Language & iOS Simulator IDE for Linux
# ==============================================================================

BOLD="\033[1m"
CYAN="\033[36m"
GREEN="\033[32m"
YELLOW="\033[33m"
RED="\033[31m"
RESET="\033[0m"

info()  { echo -e "${CYAN}==> ${BOLD}$*${RESET}"; }
ok()    { echo -e "${GREEN}  ✓ $*${RESET}"; }
warn()  { echo -e "${YELLOW}  ! $*${RESET}"; }
err()   { echo -e "${RED}  ✗ $*${RESET}" >&2; }

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
INSTALL_BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/256x256/apps"

echo -e "${BOLD}${CYAN}"
cat <<'BANNER'
  _   _            ____          _
 | \ | |_   ___  _/ ___|___   __| | ___
 |  \| | | | \ \/ / |   / _ \ / _` |/ _ \
 | |\  | |_| |>  <| |__| (_) | (_| |  __/
 |_| \_|\__,_/_/\_\\____\___/ \__,_|\___|
 Liquid Glass GPU IDE for Linux (Rust + Slint)
BANNER
echo -e "${RESET}"

# 1. Detect Linux distribution
DISTRO="unknown"
if command -v pacman >/dev/null 2>&1; then
    DISTRO="arch"
elif command -v apt-get >/dev/null 2>&1; then
    DISTRO="debian"
elif command -v dnf >/dev/null 2>&1; then
    DISTRO="fedora"
fi
info "Detected package manager: ${DISTRO}"

# 2. Check missing system packages
MISSING_PKGS=()
check_cmd() {
    local cmd="$1"
    local pkg_arch="$2"
    local pkg_deb="$3"
    local pkg_fed="$4"
    if ! command -v "$cmd" >/dev/null 2>&1; then
        case "$DISTRO" in
            arch)   MISSING_PKGS+=("$pkg_arch") ;;
            debian) MISSING_PKGS+=("$pkg_deb") ;;
            fedora) MISSING_PKGS+=("$pkg_fed") ;;
        esac
    fi
}

check_cmd git git git git
check_cmd pkg-config pkgconf pkg-config pkgconf
check_cmd cc base-devel build-essential gcc
check_cmd wl-copy wl-clipboard wl-clipboard wl-clipboard

# Check fontconfig & libxkbcommon dev headers via pkg-config
if command -v pkg-config >/dev/null 2>&1; then
    for lib in fontconfig xkbcommon; do
        if ! pkg-config --exists "$lib" 2>/dev/null; then
            case "$DISTRO" in
                arch)   MISSING_PKGS+=("fontconfig" "libxkbcommon") ;;
                debian) MISSING_PKGS+=("libfontconfig1-dev" "libxkbcommon-dev" "libwayland-dev") ;;
                fedora) MISSING_PKGS+=("fontconfig-devel" "libxkbcommon-devel" "wayland-devel") ;;
            esac
            break
        fi
    done
fi

if [ ${#MISSING_PKGS[@]} -gt 0 ]; then
    # Deduplicate
    mapfile -t UNIQUE_PKGS < <(printf "%s\n" "${MISSING_PKGS[@]}" | sort -u)
    warn "Missing required system packages: ${UNIQUE_PKGS[*]}"
    echo -e "    NuxCode needs these packages to compile and run cleanly."
    read -r -p "    Install missing packages now with sudo? [Y/n] " ans
    if [[ "${ans:-Y}" =~ ^[Yy]$ ]]; then
        case "$DISTRO" in
            arch)   sudo pacman -S --needed --noconfirm "${UNIQUE_PKGS[@]}" ;;
            debian) sudo apt-get update && sudo apt-get install -y "${UNIQUE_PKGS[@]}" ;;
            fedora) sudo dnf install -y "${UNIQUE_PKGS[@]}" ;;
            *)      err "Unsupported distro. Please install manually: ${UNIQUE_PKGS[*]}"; exit 1 ;;
        esac
        ok "System dependencies installed."
    else
        err "Cannot build without required dependencies. Aborting."
        exit 1
    fi
else
    ok "All required system libraries are present."
fi

# 3. Check Rust & Cargo
if ! command -v cargo >/dev/null 2>&1; then
    warn "Rust/Cargo is not installed."
    read -r -p "    Install Rust toolchain via rustup.rs now? [Y/n] " ans
    if [[ "${ans:-Y}" =~ ^[Yy]$ ]]; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
        # shellcheck disable=SC1091
        source "${HOME}/.cargo/env"
        ok "Rust installed: $(rustc --version)"
    else
        err "Cargo is required to build NuxCode."
        exit 1
    fi
else
    ok "Rust toolchain found: $(rustc --version)"
fi

# 4. Build NuxCode release binary
info "Building NuxCode (release profile)..."
cd "$SCRIPT_DIR"
cargo build --release
ok "Build succeeded: ${SCRIPT_DIR}/target/release/nuxcode"

# 5. Install binary, compatibility symlink, icon, and desktop entry
info "Installing NuxCode to ${INSTALL_BIN_DIR}/nuxcode..."
mkdir -p "$INSTALL_BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -m 755 "${SCRIPT_DIR}/target/release/nuxcode" "${INSTALL_BIN_DIR}/nuxcode"
ln -sf "${INSTALL_BIN_DIR}/nuxcode" "${INSTALL_BIN_DIR}/macstudio"

if [ -f "${SCRIPT_DIR}/assets/macstudio-dark.png" ]; then
    cp "${SCRIPT_DIR}/assets/macstudio-dark.png" "${ICON_DIR}/nuxcode.png"
fi

cat > "${APP_DIR}/nuxcode.desktop" <<DESKTOP
[Desktop Entry]
Name=NuxCode
Comment=Liquid Glass Multi-Language & iOS Simulator IDE for Linux
Exec=${INSTALL_BIN_DIR}/nuxcode %F
Icon=nuxcode
Terminal=false
Type=Application
Categories=Development;IDE;
StartupWMClass=nuxcode
DESKTOP

ok "Installed binary: ${INSTALL_BIN_DIR}/nuxcode"
ok "Installed desktop entry: ${APP_DIR}/nuxcode.desktop"

# Ensure ~/.local/bin is on PATH hint
if [[ ":${PATH}:" != *":${INSTALL_BIN_DIR}:"* ]]; then
    warn "${INSTALL_BIN_DIR} is not in your PATH. Add this to ~/.bashrc or ~/.zshrc:"
    echo "    export PATH=\"\$HOME/.local/bin:\$PATH\""
fi

echo ""
echo -e "${GREEN}${BOLD}NuxCode is ready!${RESET}"
echo "  • Launch IDE:       nuxcode"
echo "  • Open a project:   nuxcode /path/to/project"
echo "  • Start MCP server: nuxcode --mcp"
echo ""
echo -e "${CYAN}Optional iOS / SwiftUI Simulator Setup:${RESET}"
echo "  NuxCode works out-of-the-box for Python, C/C++, Rust, JS/TS, Go, Lua, and Shell."
echo "  For iOS SwiftUI builds + live iPhone Simulator on Linux, follow the optional"
echo "  'iOS & agent-sim Setup' section in README.md on GitHub."
