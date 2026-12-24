#!/usr/bin/env bash
#
# QemuMac Dependency Installer - Installs QEMU and required dependencies
# Supports macOS (Homebrew) and Ubuntu/Debian Linux (apt)
#

set -Eeuo pipefail

# Load common library
source "$(dirname "$0")/lib/common.sh"

# --- Configuration ---
QEMU_GIT_URL="https://gitlab.com/qemu-project/qemu.git"
QEMU_SOURCE_DIR="qemu-source"
# The release the stable source build uses, and the commit its tag names.
# Change both to move on; see docs/QEMU-BUILDS.md.
QEMU_STABLE_RELEASE="v11.2.0"
QEMU_STABLE_COMMIT="88504569ca0b866453260fbc01f7990bbbf40b47"
QEMU_STABLE_TAG="${QEMU_STABLE_TAG:-$QEMU_STABLE_RELEASE}"

# QEMU_MIN_VERSION comes from lib/common.sh - run-mac.sh enforces the same
# floor at launch, so the two must not drift apart.

# Assembled by build_and_install_qemu and add_if_available
CONFIGURE_ARGS=()

# Homebrew reads stdin while it builds and upgrades, so without </dev/null it
# swallows the answers queued for the menus that follow: `printf '3\n1\n' |
# ./install-deps.sh` reached the second menu with nothing left and quit.
require_brew() {
    command_exists brew && return 0
    error "Homebrew is not installed. Install it first:"
    echo "  /bin/bash -c \"\$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)\""
    die "Homebrew required"
}

brew_install() {
    require_brew
    brew install "$@" </dev/null
}

# ============================================================================
# Runtime dependencies (needed by the QemuMac scripts themselves)
# ============================================================================

install_runtime_dependencies() {
    local os_type="$1"

    header "Installing Runtime Dependencies"

    if [[ "$os_type" == "macos" ]]; then
        require_brew
        info "Installing via Homebrew: jq, hfsutils"
        brew_install jq hfsutils || {
            command_exists jq || die "Homebrew could not install jq, which the scripts need"
            command_exists hmount || error "hfsutils is missing - ./mount-shared.sh will not work until it is installed"
        }
    else
        info "Installing via apt: jq, curl, unzip, lsof, hfsprogs"
        sudo apt-get update
        sudo apt-get install -y jq curl unzip lsof || die "Could not install jq, curl, unzip and lsof"
        # hfsprogs lives in universe and may be unavailable on some derivatives
        sudo apt-get install -y hfsprogs || \
            error "hfsprogs unavailable - ./mount-shared.sh will not work until it is installed"
    fi

    success "Required runtime dependencies are installed"
}

# ============================================================================
# QEMU via package manager (fast path)
# ============================================================================

install_qemu_from_packages() {
    local os_type="$1"

    header "Installing QEMU from Package Manager"

    if [[ "$os_type" == "macos" ]]; then
        info "Installing QEMU via Homebrew..."
        brew_install qemu || die "Failed to install QEMU via Homebrew"
    else
        info "Installing QEMU via apt..."
        # qemu-system-misc provides qemu-system-m68k on Debian/Ubuntu.
        # qemu-utils provides qemu-img (there is no 'qemu-img' package).
        sudo apt-get update
        sudo apt-get install -y \
            qemu-system-misc \
            qemu-system-ppc \
            qemu-utils || die "Failed to install QEMU via apt"
    fi

    success "QEMU installed"
}

# ============================================================================
# Build dependencies (source build only)
# ============================================================================

install_build_dependencies() {
    local os_type="$1"

    header "Installing Build Dependencies"

    if [[ "$os_type" == "macos" ]]; then
        require_brew

        info "Installing core build toolchain..."
        brew_install libffi gettext glib pkg-config pixman ninja meson \
            || die "Failed to install core build dependencies"

        info "Installing optional feature dependencies..."
        # Each is probed by pkg-config at configure time, so failures are not fatal
        brew_install sdl2 sdl2_image libusb gnutls libssh libslirp jpeg libpng \
            || error "Some optional libraries failed to install; the build will lack those features"
    else
        info "Installing core build toolchain..."
        sudo apt-get update
        sudo apt-get install -y \
            git \
            build-essential \
            python3 \
            python3-venv \
            python3-dev \
            ninja-build \
            meson \
            pkg-config \
            libglib2.0-dev \
            libfdt-dev \
            libpixman-1-dev \
            zlib1g-dev || die "Failed to install core build dependencies"

        info "Installing optional feature dependencies..."
        sudo apt-get install -y \
            libsdl2-dev \
            libsdl2-image-dev \
            libgtk-3-dev \
            libncurses-dev \
            libusb-1.0-0-dev \
            libusbredirhost-dev \
            libusbredirparser-dev \
            libpulse-dev \
            libasound2-dev \
            libpipewire-0.3-dev \
            libslirp-dev \
            libgnutls28-dev \
            nettle-dev \
            libssh-dev \
            libjpeg-dev \
            libpng-dev \
            || error "Some optional libraries failed to install; the build will lack those features"
    fi

    success "Build dependencies installed"
}

# ============================================================================
# Source build
# ============================================================================

# $1 = "stable" for the QEMU release, or "radeon" for the fork that carries the
# ATI Radeon 9700. Either way the commit is checked, unless the caller chose
# another tag or branch.
clone_qemu_source() {
    local flavour="${1:-stable}"
    header "Downloading QEMU Source"

    local url="$QEMU_GIT_URL" ref="$QEMU_STABLE_TAG" commit=""
    if [[ "$flavour" == "radeon" ]]; then
        url="$RADEON_QEMU_GIT_URL"
        ref="$RADEON_QEMU_BRANCH"
        [[ -n "$ref" ]] || commit="$RADEON_QEMU_PIN"
        info "QEMU with the ATI Radeon 9700: ${url} (${ref:-commit ${commit}})"
    else
        [[ "$ref" != "$QEMU_STABLE_RELEASE" ]] || commit="$QEMU_STABLE_COMMIT"
        info "QEMU release: ${ref}"
    fi

    if dir_exists "$QEMU_SOURCE_DIR"; then
        info "${QEMU_SOURCE_DIR}/ is from an earlier build. It will be deleted, with any changes made in it."
        confirm "Delete ${QEMU_SOURCE_DIR}/ and download again?" no \
            || die "Kept ${QEMU_SOURCE_DIR}/. Move it away, or pass --yes to replace it."
        rm -rf "$QEMU_SOURCE_DIR"
    fi

    # Shallow: a full QEMU history is over 1GB
    info "Cloning QEMU..."
    if [[ -n "$ref" ]]; then
        git clone --depth 1 --branch "$ref" "$url" "$QEMU_SOURCE_DIR" \
            || die "Failed to clone QEMU repository"
    else
        # A commit cannot be cloned by name, only fetched.
        { git init -q "$QEMU_SOURCE_DIR" \
            && git -C "$QEMU_SOURCE_DIR" remote add origin "$url" \
            && git -C "$QEMU_SOURCE_DIR" fetch --depth 1 origin "$commit" \
            && git -C "$QEMU_SOURCE_DIR" checkout -q FETCH_HEAD; } \
            || die "Failed to fetch QEMU commit ${commit}"
    fi

    local built
    built=$(git -C "$QEMU_SOURCE_DIR" rev-parse HEAD 2>/dev/null) || built=""
    [[ -z "$commit" || "$built" == "$commit" ]] \
        || die "QEMU source is at commit '${built}', not ${commit}. The tag moved; nothing was built."

    success "QEMU downloaded, commit ${built:-unknown}"
}

# Append a configure flag to CONFIGURE_ARGS only when one of the named
# pkg-config packages is present, so a missing optional library degrades the
# build instead of failing it. Uses a global rather than a nameref to stay
# compatible with bash 3.2 (the version macOS ships).
add_if_available() {
    local flag="$1"; shift
    local pkg
    for pkg in "$@"; do
        if pkg-config --exists "$pkg" 2>/dev/null; then
            CONFIGURE_ARGS+=("$flag")
            return 0
        fi
    done
    return 0
}

# SHA-256 of a file. Linux/coreutils has sha256sum, macOS has shasum.
compute_sha256() {
    if command_exists sha256sum; then
        sha256sum "$1" | awk '{print $1}'
    elif command_exists shasum; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        return 1
    fi
}

# Record what ./qemu-install was built from (build-host#148), so the fleet's
# install-audit compares the binary that will actually run, not the source
# checkout's HEAD. $1 = install dir, $2 = source dir it was built from.
write_qemu_build_info() {
    local install_dir="$1" source_dir="$2"
    local bin="${install_dir}/bin/qemu-system-ppc" commit sha
    commit=$(git -C "$source_dir" rev-parse HEAD 2>/dev/null) || return 1
    sha=$(compute_sha256 "$bin") || return 1
    [[ -n "$commit" && -n "$sha" ]] || return 1
    printf 'commit=%s\nsha256=%s\nbuilt=%s\n' "$commit" "$sha" \
        "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "${install_dir}/BUILD_INFO"
}

build_and_install_qemu() {
    local install_type="$1"
    local os_type="$2"

    header "Building QEMU"

    local install_prefix
    if [[ "$install_type" == "local" ]]; then
        ensure_directory "$LOCAL_QEMU_DIR" "Creating local installation directory"
        install_prefix="$(cd "$LOCAL_QEMU_DIR" && pwd)"
    else
        install_prefix="/usr/local"
    fi
    info "Installation prefix: $install_prefix"

    cd "$QEMU_SOURCE_DIR" || die "Could not enter ${QEMU_SOURCE_DIR}"
    set_configure_args "$install_prefix" "$os_type"

    info "Configuring QEMU build..."
    ./configure "${CONFIGURE_ARGS[@]}" || {
        error "QEMU configuration failed - check the messages above for missing dependencies"
        die "QEMU configuration failed"
    }
    make_and_install "$install_type" "$os_type"

    cd ..
    if [[ "$install_type" == "local" ]]; then
        write_qemu_build_info "$LOCAL_QEMU_DIR" "$QEMU_SOURCE_DIR" \
            || error "Could not write ${LOCAL_QEMU_DIR}/BUILD_INFO"
    fi
    success "QEMU built and installed successfully"
}

# Sets CONFIGURE_ARGS: what to build, with the optional libraries this host has.
set_configure_args() {
    local install_prefix="$1" os_type="$2"

    CONFIGURE_ARGS=(
        "--prefix=$install_prefix"
        "--target-list=m68k-softmmu,ppc-softmmu"
        "--disable-docs"
        "--disable-guest-agent"
    )

    # Display backends. Cocoa needs no external library; SDL is the Linux
    # default and the fallback everywhere else.
    if [[ "$os_type" == "macos" ]]; then
        CONFIGURE_ARGS+=("--enable-cocoa")
    fi
    add_if_available "--enable-sdl" sdl2
    add_if_available "--enable-sdl-image" SDL2_image
    add_if_available "--enable-gtk" gtk+-3.0
    add_if_available "--enable-curses" ncursesw ncurses

    # Audio. Required for Quadra 800 sound via the emulated Apple Sound Chip.
    if [[ "$os_type" == "macos" ]]; then
        CONFIGURE_ARGS+=("--audio-drv-list=coreaudio")
    else
        local audio_drivers="alsa"
        pkg-config --exists libpulse 2>/dev/null && audio_drivers+=",pa"
        pkg-config --exists libpipewire-0.3 2>/dev/null && audio_drivers+=",pipewire"
        CONFIGURE_ARGS+=("--audio-drv-list=${audio_drivers}")
    fi

    # Networking, crypto, image formats. VDE is left to configure's own
    # detection: Homebrew's vde has no libvdeplug.h, so forcing it on failed
    # every macOS source build. nettle is turned off outright: with it, QEMU
    # 11.1 compiles its gnutls TLS code without gnutls's include path, which
    # Homebrew keeps outside /usr/include, and configure would pick nettle up
    # by itself. QemuMac uses neither VDE networking nor QEMU's crypto.
    CONFIGURE_ARGS+=("--enable-slirp" "--disable-nettle")
    add_if_available "--enable-gnutls" gnutls
    add_if_available "--enable-png" libpng libpng16
    add_if_available "--enable-libusb" libusb-1.0
    add_if_available "--enable-usb-redir" libusbredirparser-0.5
    add_if_available "--enable-libssh" libssh
}

# Run in the configured source folder.
make_and_install() {
    local install_type="$1" os_type="$2" num_jobs
    if [[ "$os_type" == "macos" ]]; then
        num_jobs=$(sysctl -n hw.ncpu)
    else
        num_jobs=$(nproc)
    fi

    # The macOS build and install both sign the binaries with Apple's Rez,
    # found on PATH. A Mac OS toolchain's Rez (Retro68, MPW) earlier on PATH
    # takes different arguments and fails at that last step, so Apple's goes
    # first for both.
    local build_path="$PATH"
    [[ "$os_type" == "macos" ]] && build_path="/usr/bin:${PATH}"

    info "Building QEMU with $num_jobs parallel jobs..."
    PATH="$build_path" make -j"$num_jobs" || die "QEMU build failed"

    info "Installing QEMU..."
    if [[ "$install_type" == "local" ]]; then
        PATH="$build_path" make install || die "QEMU installation failed"
    else
        sudo env PATH="$build_path" make install || die "QEMU installation failed"
    fi
}

# ============================================================================
# Verification
# ============================================================================

# Run a QEMU probe and echo its combined output. Probes are expected to exit
# non-zero (they deliberately fail after argument parsing), so the status is
# discarded - callers must inspect the text, not the exit code.
qemu_probe() {
    "$@" 2>&1 || true
}

check_qemu_features() {
    local qemu_m68k="$1" qemu_ppc="$2"

    header "Feature Check"

    local version
    version=$(qemu_version "$qemu_m68k")
    if [[ -z "$version" ]]; then
        info "Could not read the QEMU version - not checked against ${QEMU_MIN_VERSION}"
    elif version_at_least "$version" "$QEMU_MIN_VERSION"; then
        success "✓ Version supports all QemuMac features"
    else
        error "✗ QEMU ${version} is older than ${QEMU_MIN_VERSION} - run-mac.sh will refuse to launch"
        error "  Re-run this installer and choose the source build to get the pinned release"
    fi

    # 24-bit colour on the Quadra framebuffer
    if qemu_probe "$qemu_m68k" -M q800 -g 800x600x24 -display none \
            | grep "unknown display mode" >/dev/null; then
        error "✗ 24-bit colour at 800x600 unavailable (DISPLAY_RES limited to 8-bit)"
    else
        success "✓ 24-bit colour available at 640x480 and 800x600"
    fi

    # Quadra 800 Apple Sound Chip
    if qemu_probe "$qemu_m68k" -M q800,help | grep "audiodev" >/dev/null; then
        success "✓ Quadra 800 audio (Apple Sound Chip) supported"
    else
        error "✗ Quadra 800 audio unsupported by this build"
    fi

    # Resizable, scaling window. Cocoa-only, so only meaningful on macOS.
    # An unloadable -bios makes QEMU exit right after it parses -display.
    if [[ "$(detect_os)" == "macos" ]]; then
        if qemu_probe "$qemu_m68k" -M q800 -display cocoa,zoom-to-fit=on -bios /nonexistent \
                | grep "is unexpected" >/dev/null; then
            error "✗ DISPLAY_ZOOM unsupported - set DISPLAY_ZOOM=false in your VM configs"
        else
            success "✓ Resizable scaling window (DISPLAY_ZOOM) supported"
        fi
    fi

    # Only the Radeon source build has it; its absence is normal.
    if qemu_has_radeon "$qemu_ppc"; then
        success "✓ ATI Radeon 9700 PRO available (DISPLAY_GPU=\"radeon9700\")"
    else
        info "ATI Radeon 9700 PRO not in this build - Mac OS X 3D needs the Radeon source build"
    fi
}

# $2 = "radeon" when the Radeon build was installed, which must then have it.
verify_installation() {
    local install_type="$1" flavour="${2:-stable}"

    header "Verifying Installation"

    local prefix=""
    [[ "$install_type" == "local" ]] && prefix="${LOCAL_QEMU_DIR}/bin/"

    local ok=true arch
    for arch in m68k ppc; do
        local bin="${prefix}qemu-system-${arch}"
        if command_exists "$bin"; then
            success "✓ $("$bin" --version | head -n1)"
        else
            error "✗ qemu-system-${arch} not found"
            ok=false
        fi
    done

    # qemu-img is built alongside the emulators, so for a local install it
    # lives under the prefix too. Checking the bare name made every local
    # source build report "Installation is incomplete" unless the machine
    # happened to have a system qemu-img - even though run-mac.sh resolves it
    # correctly from ./qemu-install/bin.
    if command_exists "${prefix}qemu-img"; then
        success "✓ qemu-img"
    else
        error "✗ qemu-img not found"
        ok=false
    fi

    # These come from the package manager either way. Linux needs lsof to tell
    # whether a disk is in use; macOS ships it.
    local tool tools="jq curl unzip"
    [[ "$(detect_os)" != "linux" ]] || tools+=" lsof"
    for tool in $tools; do
        if command_exists "$tool"; then
            success "✓ ${tool}"
        else
            error "✗ ${tool} not found"
            ok=false
        fi
    done

    if compute_md5 /dev/null >/dev/null 2>&1; then
        success "✓ md5 checksum tool"
    else
        error "✗ no md5sum or md5 - download checksums cannot be verified"
    fi

    if [[ "$flavour" == "radeon" ]] && ! qemu_has_radeon "${prefix}qemu-system-ppc"; then
        error "✗ qemu-system-ppc was built without the ${RADEON_DEVICE} device"
        ok=false
    fi

    [[ "$ok" == true ]] || return 1
    check_qemu_features "${prefix}qemu-system-m68k" "${prefix}qemu-system-ppc"
}

# ============================================================================
# Main
# ============================================================================

usage() {
    cat << EOF
Usage: $0 [options]

Installs QEMU and the tools QemuMac needs, on macOS or Ubuntu/Debian.
With no options it asks. Uses sudo on Linux, and for a global source build.

Options:
  --method <packages|stable|radeon>
             packages: QEMU from Homebrew or apt
             stable:   build QEMU ${QEMU_STABLE_TAG} from source
             radeon:   build with the ATI Radeon 9700 (macOS)
  --location <local|global>
             where a source build goes: ./${LOCAL_QEMU_DIR}/ or /usr/local
  -y, --yes  do not ask before a long build or replacing ${QEMU_SOURCE_DIR}/
  -h, --help show this help message
EOF
}

# Sets METHOD (packages, stable or radeon) and INSTALL_TYPE (local or global)
# from the menus, where the options did not.
choose_method() {
    local os_type="$1" choice
    local asked_method="$METHOD" asked_location="$INSTALL_TYPE"
    local methods=(
        "Package manager - fast, uses the version your OS ships"
        "Build from source - QEMU ${QEMU_STABLE_TAG}, takes 20-40 minutes"
    )
    # The Radeon's 3D engine runs on Metal, so its build is only offered where
    # it does something. Appended last, so the other choices keep their numbers.
    [[ "$os_type" == "macos" ]] && methods+=(
        "Build from source with the ATI Radeon 9700 - adds Mac OS X 3D and G4 sound, takes 20-40 minutes")

    while true; do
        METHOD="$asked_method" INSTALL_TYPE="$asked_location"
        if [[ -z "$METHOD" ]]; then
            choice=$(menu "How should QEMU be installed?" "${methods[@]}")
            case "$choice" in
                "QUIT") exit 0 ;;
                "Package manager"*) METHOD="packages" ;;
                *"Radeon"*) METHOD="radeon" ;;
                *) METHOD="stable" ;;
            esac
        fi
        if [[ "$METHOD" == "packages" ]]; then
            INSTALL_TYPE="global"
            return 0
        fi
        [[ -z "$INSTALL_TYPE" ]] || return 0

        choice=$(menu "Where should QEMU be installed?" \
            "Local - in ./${LOCAL_QEMU_DIR}/ (run-mac.sh finds it automatically)" \
            "Global - system-wide in /usr/local" \
            "Back")
        case "$choice" in
            "QUIT") exit 0 ;;
            "BACK") [[ -z "$asked_method" ]] || exit 0 ;;
            "Local"*) INSTALL_TYPE="local"; return 0 ;;
            *) INSTALL_TYPE="global"; return 0 ;;
        esac
    done
}

parse_args() {
    while [[ $# -gt 0 ]]; do
        case "$1" in
            -h|--help) usage; exit 0 ;;
            -y|--yes) ASSUME_YES=true; shift ;;
            --method)
                case "${2:-}" in
                    packages|stable|radeon) METHOD="$2" ;;
                    *) die "--method needs packages, stable or radeon" ;;
                esac
                shift 2 ;;
            --location)
                case "${2:-}" in
                    local|global) INSTALL_TYPE="$2" ;;
                    *) die "--location needs local or global" ;;
                esac
                shift 2 ;;
            *) die "Unknown option: $1 (see --help)" ;;
        esac
    done
}

main() {
    local METHOD="" INSTALL_TYPE=""
    parse_args "$@"
    enter_script_dir

    header "QemuMac Dependency Installer"

    local os_type
    os_type=$(detect_os)
    if [[ "$os_type" == "unsupported" ]]; then
        error "This script supports macOS and Ubuntu/Debian Linux only"
        die "Unsupported OS"
    fi
    info "Detected OS: $os_type"
    [[ "$METHOD" != "radeon" || "$os_type" == "macos" ]] || die "The Radeon build is for macOS"

    info "The package manager is enough to start. QemuMac needs QEMU ${QEMU_MIN_VERSION} or later."
    [[ "$os_type" == "linux" ]] && info "apt ships the QEMU your Ubuntu release froze on; a source build is newer."

    choose_method "$os_type"

    if [[ "$METHOD" != "packages" ]]; then
        info "A source build takes 20-40 minutes, several GB of disk and a good connection."
        confirm "Start it?" yes || die "Nothing installed."
    fi

    install_runtime_dependencies "$os_type"

    if [[ "$METHOD" == "packages" ]]; then
        install_qemu_from_packages "$os_type"
    else
        install_build_dependencies "$os_type"
        clone_qemu_source "$METHOD"
        build_and_install_qemu "$INSTALL_TYPE" "$os_type"
    fi

    verify_installation "$INSTALL_TYPE" "$METHOD" || die "Installation is incomplete - see the errors above"

    header "Installation Complete"
    if [[ "$INSTALL_TYPE" == "local" ]]; then
        info "run-mac.sh will automatically prefer ./${LOCAL_QEMU_DIR}/"
    fi
    echo
    info "Next steps:"
    echo "  1. Start a Mac:    ./run-mac.sh   (README.md says which to pick first)"
    echo "  2. More software:  ./iso-downloader.sh"
    echo "  3. Your own VM:    ./run-mac.sh --create-config my-vm"
}

main "$@"
