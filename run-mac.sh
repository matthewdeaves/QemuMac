#!/usr/bin/env bash
set -Euo pipefail
source "$(dirname "$0")/lib/common.sh"

# --- Creating a VM -----------------------------------------------------------

# Each choose_* sets its NEW_* value from a menu; 1 means "Back".
choose_arch() {
    local choice
    choice=$(menu "Choose an architecture for '${1}':" \
        "m68k (Macintosh Quadra)" \
        "ppc (PowerMac G4)")
    case "$choice" in
        "QUIT") exit 0 ;;
        "m68k (Macintosh Quadra)") NEW_ARCH="m68k" ;;
        "ppc (PowerMac G4)") NEW_ARCH="ppc" ;;
        *) die "Unrecognised architecture selection: ${choice}" ;;
    esac
}

# "key<tab>name" for every installer in the database that runs on $1.
installers_for() {
    local db
    db=$(load_software_db) || die "Could not read the software database"
    printf '%s' "$db" | jq -r --arg arch "$1" \
        '.cds | to_entries[] | select(.value.architectures // [] | index($arch))
         | "\(.key)\t\(.value.name)"'
}

choose_installer() {
    local names=("None (manual setup)") keys=("") key name choice i
    while IFS=$'\t' read -r key name; do
        [[ -n "$key" ]] || continue
        keys+=("$key")
        names+=("$name")
    done < <(installers_for "$NEW_ARCH")

    header "Select Default Installer (Optional)"
    info "An installer chosen here is downloaded and used on the first run."
    choice=$(menu "Choose a default installer:" "${names[@]}" "Back")
    case "$choice" in
        "QUIT") exit 0 ;;
        "BACK") return 1 ;;
        "NONE") NEW_INSTALLER="none"; return 0 ;;
    esac
    for i in "${!names[@]}"; do
        if [[ "${names[$i]}" == "$choice" ]]; then
            NEW_INSTALLER="${keys[$i]}"
            return 0
        fi
    done
    die "Selection '${choice}' did not match any installer"
}

# The Radeon is accelerated by Mac OS X's own ATI drivers but needs the Radeon
# QEMU build (./install-deps.sh).
choose_gpu() {
    local choice
    choice=$(menu "Choose a display card:" \
        "Standard VGA - any Mac OS, no acceleration" \
        "ATI Radeon 9700 PRO - Mac OS X OpenGL and Quartz Extreme (needs the Radeon QEMU build)" \
        "Back")
    case "$choice" in
        "QUIT") exit 0 ;;
        "BACK") return 1 ;;
        "ATI"*) NEW_GPU="radeon9700" ;;
        *) NEW_GPU="std" ;;
    esac
}

# With --arch nothing is asked: what is not given takes its default.
# Otherwise walk through the menus; Back returns to the previous one.
choose_vm_settings() {
    local vm_name="$1" step=1

    if [[ -n "$NEW_ARCH" ]]; then
        NEW_INSTALLER="${NEW_INSTALLER:-none}"
        NEW_GPU="${NEW_GPU:-std}"
        NEW_DESCRIPTION="${NEW_DESCRIPTION:-$vm_name}"
        return 0
    fi
    [[ -z "${NEW_INSTALLER}${NEW_GPU}" ]] || die "--installer and --gpu need --arch"

    while [[ $step -le 3 ]]; do
        case $step in
            1) choose_arch "$vm_name"; step=2 ;;
            2) if choose_installer; then step=3; else step=1; fi ;;
            3) if [[ "$NEW_ARCH" != "ppc" ]]; then
                   NEW_GPU="std"; step=4
               elif choose_gpu; then step=4
               else step=2
               fi ;;
        esac
    done
    [[ -n "$NEW_DESCRIPTION" ]] || NEW_DESCRIPTION=$(ask_text "Description for the VM menu" "$vm_name")
}

check_vm_settings() {
    case "$NEW_ARCH" in
        m68k|ppc) ;;
        *) die "--arch must be m68k or ppc" ;;
    esac
    case "$NEW_GPU" in
        std) ;;
        radeon9700) [[ "$NEW_ARCH" == "ppc" ]] || die "--gpu radeon9700 needs --arch ppc" ;;
        *) die "--gpu must be std or radeon9700" ;;
    esac
    if [[ "$NEW_INSTALLER" != "none" ]]; then
        installers_for "$NEW_ARCH" | cut -f1 | grep -xF -- "$NEW_INSTALLER" >/dev/null \
            || die "No ${NEW_ARCH} installer called '${NEW_INSTALLER}' in the software database"
    fi
}

# NAME="value" for a config file, which bash reads as code: anything bash
# would act on goes in single quotes.
conf_line() {
    local value="$2"
    case "$value" in
        *[\"\$\`\\]*)
            printf "%s='%s'\n" "$1" "$(printf '%s' "$value" | sed "s/'/'\\\\''/g")" ;;
        *) printf '%s="%s"\n' "$1" "$value" ;;
    esac
}

write_config() {
    local vm_name="$1" vm_dir="$2" mac_addr
    # Apple's OUI (08:00:07) and random bytes
    mac_addr=$(printf '08:00:07:%02x:%02x:%02x' \
        $((RANDOM % 256)) $((RANDOM % 256)) $((RANDOM % 256)))

    echo "# VM Configuration for ${vm_name} (${NEW_ARCH})"
    conf_line ARCH "$NEW_ARCH"
    if [[ "$NEW_ARCH" == "m68k" ]]; then
        conf_line MACHINE_TYPE q800
        conf_line RAM_SIZE 128M
        conf_line HD_SIZE 2G
        conf_line PRAM_FILE "${vm_dir}/pram.img"
    else
        conf_line MACHINE_TYPE mac99
        conf_line RAM_SIZE 512M
        conf_line HD_SIZE 10G
    fi
    conf_line HD_IMAGE "${vm_dir}/hdd.qcow2"
    conf_line DESCRIPTION "$NEW_DESCRIPTION"
    conf_line MAC_ADDRESS "$mac_addr"
    echo
    if [[ "$NEW_ARCH" == "m68k" ]]; then
        cat << 'EOL'
# SCSI IDs. 7 is the host adapter; these three must not collide.
HD_SCSI_ID=6
CD_SCSI_ID=3
SHARED_SCSI_ID=4

# Display. The q800 framebuffer accepts a fixed set of modes:
#   640x480 / 800x600 at depth 1,2,4,8,24
#   1152x870          at depth 1,2,4,8
# Lower resolutions make the Mac OS UI physically larger.
DISPLAY_RES="1152x870x8"
# Resizable window that scales the guest display (macOS Cocoa only).
DISPLAY_ZOOM=true
EOL
    else
        cat << 'EOL'
# Initial display mode - the guest can change it once booted.
DISPLAY_RES="1024x768x32"
# Resizable window that scales the guest display (macOS Cocoa only).
DISPLAY_ZOOM=true
# Display card: "std" (QEMU VGA) or "radeon9700" (ATI Radeon 9700 PRO, 3D in
# Mac OS X; needs the Radeon QEMU build from ./install-deps.sh).
EOL
        conf_line DISPLAY_GPU "$NEW_GPU"
    fi
    [[ "$NEW_INSTALLER" == "none" ]] || conf_line DEFAULT_INSTALLER "$NEW_INSTALLER"
}

generate_config() {
    local vm_name="$1"
    local vm_dir="vms/${vm_name}"
    local conf_file="${vm_dir}/${vm_name}.conf"

    case "$vm_name" in
        ""|-*|.*|*[!A-Za-z0-9._\ -]*)
            die "A VM name may use letters, digits, space, '.', '_' and '-', and may not start with '.' or '-'" ;;
    esac
    dir_exists "$vm_dir" && die "VM '${vm_name}' already exists at '${vm_dir}'."

    choose_vm_settings "$vm_name"
    check_vm_settings
    info "Creating new VM: ${vm_name} (${NEW_ARCH})"

    # Created last, so abandoning any prompt above leaves no empty directory
    ensure_directory "$vm_dir" "Creating VM directory"
    write_config "$vm_name" "$vm_dir" > "$conf_file" || die "Could not write ${conf_file}"

    success "Config created at: ${C_BLUE}${conf_file}${C_RESET}"
    info "Start it with:"
    >&2 echo "  ./run-mac.sh --config \"${conf_file}\""
}

# --- Before starting ---------------------------------------------------------

setup_first_run_installer() {
    local installer_key="$1"
    
    header "Setting up first-run installer"
    info "VM appears to be new - setting up installer media automatically"
    
    local software_db installer_item filename nice_filename url md5
    software_db=$(load_software_db) || die "Could not read the software database"
    installer_item=$(db_item "$software_db" "$installer_key" "cd")

    # Stop here, before any disk exists: once it does, this VM no longer
    # counts as new and the installer is never offered again.
    if [[ "$installer_item" == "null" ]]; then
        die "DEFAULT_INSTALLER=\"${installer_key}\" in ${CONFIG_FILE} is not in the software database. Fix or remove that line, or pass --iso."
    fi

    filename=$(echo "$installer_item" | jq -r '.filename')
    nice_filename=$(echo "$installer_item" | jq -r '.nice_filename // .filename')
    url=$(echo "$installer_item" | jq -r '.url')
    md5=$(echo "$installer_item" | jq -r '.md5')
    
    local iso_path
    iso_path=$(resolve_download_path "cd" "$installer_key" "$filename" "$nice_filename")
    if ! file_exists "$iso_path"; then
        info "'$(echo "$installer_item" | jq -r '.name')' will be downloaded to ${iso_path}."
        info "CD images range from a few hundred MB to several GB."
        confirm "Download it now?" yes \
            || die "Nothing downloaded. Use --iso to supply your own installer."
    fi
    download_and_place_file "$url" "$md5" "$iso_path" "$filename"
    
    # Set up for booting from the installer
    CD_ISO_FILE="$iso_path"
    BOOT_TARGET="cd"
    info "Configured to boot from installer media"
    
    return 0
}

setup_rom_if_missing() {
    local rom_path="$1"
    
    # Check if ROM already exists
    if file_exists "$rom_path"; then
        return 0
    fi
    
    header "Setting up m68k ROM"
    info "ROM file not found - downloading automatically"
    
    # Load the software database
    local software_db
    software_db=$(load_software_db) || die "Could not read the software database"
    
    # Get ROM details from database
    local rom_item filename url md5
    rom_item=$(db_item "$software_db" "quadra800" "rom")
    
    if [[ "$rom_item" == "null" ]]; then
        error "ROM 'quadra800' not found in software database"
        die "Unable to auto-download ROM file. Please obtain '${rom_path}' manually"
    fi
    
    filename=$(echo "$rom_item" | jq -r '.filename')
    url=$(echo "$rom_item" | jq -r '.url')
    md5=$(echo "$rom_item" | jq -r '.md5')
    
    local dest_path
    dest_path=$(resolve_download_path "rom" "quadra800" "$filename" "$filename")
    download_and_place_file "$url" "$md5" "$dest_path" "$filename"
    
    success "ROM file successfully downloaded and installed"
    
    return 0
}

preflight_checks() {
    local first_run=false
    file_exists "$HD_IMAGE" || first_run=true

    # The missing disk image is what marks a VM as "not yet installed", so it
    # is created last: anything that fails here is retried next time.
    # An explicit --iso wins over DEFAULT_INSTALLER.
    if [[ "$first_run" == true && -n "${DEFAULT_INSTALLER:-}" && -z "$CD_ISO_FILE" ]]; then
        setup_first_run_installer "$DEFAULT_INSTALLER"
    elif [[ "$first_run" == true && -n "${DEFAULT_INSTALLER:-}" ]]; then
        info "Using the ISO given on the command line instead of the default installer"
    fi

    [[ "$ARCH" == "m68k" ]] && setup_rom_if_missing "$M68K_ROM"

    [[ -n "$CD_ISO_FILE" ]] && require_file "$CD_ISO_FILE" "ISO file '${CD_ISO_FILE}' is specified but not found."

    [[ "$ARCH" == "m68k" ]] && prepare_pram

    setup_shared_disk

    if [[ "$first_run" == true ]]; then
        info "Hard drive not found. Creating '${HD_IMAGE}' (${HD_SIZE})."
        create_image qcow2 "$HD_IMAGE" "$HD_SIZE"
        FIRST_BOOT=true
    fi
}

# Create a disk image that did not exist. A failed or interrupted creation
# leaves nothing behind.
create_image() {
    local format="$1" path="$2" size="$3"
    ensure_directory "$(dirname "$path")"
    arm_cleanup
    CLEANUP_PATHS=("$path")
    "$qemu_img_path" create -f "$format" "$path" "$size" > /dev/null \
        || die "Failed to create disk image '${path}'"
    CLEANUP_PATHS=()
}

first_boot_help() {
    header "First boot"
    if [[ -z "$CD_ISO_FILE" ]]; then
        info "The new hard disk is empty and no installer is attached."
        info "Shut down, then run again with --iso <installer> --boot-from-cd"
        return
    fi
    info "The new hard disk is empty. In the window that opens:"
    info "  1. Initialise the hard disk (Drive Setup; Disk Utility on Mac OS X)"
    info "  2. Run the installer onto it"
    info "  3. Shut down, run again and choose 'None (Boot from Hard Drive)'"
    info "If you stop before installing, run again, pick the ISO and boot from it."
}

prepare_pram() {
    if ! file_exists "$PRAM_FILE"; then
        info "PRAM file not found. Creating '${PRAM_FILE}'."
        ensure_directory "$(dirname "$PRAM_FILE")"
        dd if=/dev/zero of="$PRAM_FILE" bs=256 count=1 2>/dev/null \
            || die "Failed to create PRAM file '${PRAM_FILE}'"
    fi
    set_boot_m68k "$PRAM_FILE" "$BOOT_TARGET"
}

# Attach the shared disk only when it is known to be free. Nothing arbitrates
# access to the image, so two writers corrupt the HFS volume.
setup_shared_disk() {
    local shared_disk
    shared_disk=$(shared_disk_path)
    SHARED_DISK_AVAILABLE=false

    disk_in_use "$shared_disk"
    case $? in
        0)
            info "Shared disk is in use by another VM or mounted on the host"
            info "This VM will launch without access to ${C_BLUE}${shared_disk}${C_RESET}"
            info "Close other VMs (or run ./mount-shared.sh -u) to regain access"
            return 0
            ;;
        2)
            error "Cannot tell whether ${shared_disk} is in use, so it is not attached"
            info "Install lsof to use the shared disk"
            return 0
            ;;
    esac

    SHARED_DISK_AVAILABLE=true
    SHARED_DISK_PATH="$shared_disk"

    if ! file_exists "$shared_disk"; then
        info "Shared disk not found. Creating '${shared_disk}' (${SHARED_DISK_SIZE:-512M})."
        create_image raw "$shared_disk" "${SHARED_DISK_SIZE:-512M}"
        success "Shared disk created (unformatted)"
        info "Format as Mac OS Standard from within your Mac VM"
        if [[ "$shared_disk" == "$DEFAULT_SHARED_DISK" ]]; then
            info "Then mount with: ./mount-shared.sh"
        else
            info "Then mount with: SHARED_DISK=${shared_disk} ./mount-shared.sh"
        fi
    fi
}

# Patch PRAM boot device: RefNum = ~(SCSI_ID + 32) at offset 120
set_boot_m68k() {
    local pram_file="$1"
    local target="$2"
    local scsi_id refnum_value byte_format_string

    if [[ "$target" == "cd" ]]; then
        scsi_id=$CD_SCSI_ID
        info "Patching PRAM to boot from CD-ROM (SCSI ID ${scsi_id})..."
    else
        scsi_id=$HD_SCSI_ID
        info "Patching PRAM to boot from Hard Drive (SCSI ID ${scsi_id})..."
    fi

    refnum_value=$((~(scsi_id + 32) & 0xFFFF))
    byte_format_string=$(printf '\\xff\\xff\\x%02x\\x%02x' \
        $(((refnum_value >> 8) & 0xFF)) \
        $((refnum_value & 0xFF)))

    # '%b' interprets the \x escapes without treating the value as a format
    # string - a literal '%' in the data would otherwise be consumed.
    printf '%b' "$byte_format_string" | dd of="$pram_file" bs=1 seek=120 count=4 conv=notrunc 2>/dev/null \
        || die "Could not set the boot device in ${pram_file}"
}

# Probe whether this QEMU understands a Cocoa display suboption. An
# unloadable -bios makes QEMU exit immediately after parsing -display, so the
# probe is cheap and touches nothing. Only used for options newer than
# QEMU_MIN_VERSION - anything guaranteed at the floor is passed unconditionally
# rather than paying for a probe that can never fail.
# The probe is expected to exit non-zero, so its output must be captured
# before grepping. Piping it directly would let `set -o pipefail` report the
# probe's own failure as the pipeline status, which `!` then inverts into a
# false "supported".
cocoa_supports() {
    local opt="$1" probe
    probe=$("$qemu_bin_path" -M "$MACHINE_TYPE" -display "cocoa,${opt}" -bios /nonexistent 2>&1 || true)
    ! grep -q "is unexpected" <<<"$probe"
}

# Refuse to launch on a QEMU older than the floor, with a message that says
# what to do about it. Everything below this line - q800 audiodev, Cocoa
# zoom-to-fit - is passed unconditionally, and QEMU's own complaint about an
# unknown machine property gives no hint that the fix is a newer QEMU.
# A build whose --version cannot be parsed is warned about, not blocked: it is
# far more likely to be an unusual distro build string than a 2019 QEMU.
require_qemu_version() {
    local version
    version=$(qemu_version "$1")

    if [[ -z "$version" ]]; then
        info "Could not read the QEMU version from '${1}' - continuing anyway"
        return 0
    fi
    if ! version_at_least "$version" "$QEMU_MIN_VERSION"; then
        die "QEMU ${version} is too old - QemuMac needs ${QEMU_MIN_VERSION} or later.
       Run ./install-deps.sh to install a current build."
    fi
}

build_display_and_input_args() {
    local host_os
    host_os=$(detect_os)

    info "Configuring display and input devices for host OS..."
    if [[ "$host_os" == "macos" ]]; then
        # zoom-to-fit makes the window freely resizable and scales the guest
        # framebuffer to match. Without it the window is locked to the guest
        # resolution, which looks tiny on a Retina display.
        # Command reaches the guest as Command, which is right for an Apple
        # keyboard. swap-opt-cmd was on for every VM, so Command arrived as
        # Option; KEYBOARD_SWAP_OPT_CMD=true keeps that for PC keyboards,
        # whose Alt key sits where Command does.
        local cocoa_opts="cocoa"
        [[ "${KEYBOARD_SWAP_OPT_CMD:-false}" == true ]] && cocoa_opts+=",swap-opt-cmd=on"
        local zoom_active=false
        if [[ "${DISPLAY_ZOOM:-true}" == true ]]; then
            # zoom-to-fit is QEMU 8.2, which require_qemu_version has already
            # guaranteed, so it needs no probe.
            cocoa_opts+=",zoom-to-fit=on"
            zoom_active=true
            # Smooth scaling; off (nearest-neighbour) keeps classic Mac OS
            # pixel art crisp at integer scale factors. This one is 9.0, above
            # the floor, so it is still probed.
            if [[ "${DISPLAY_SMOOTH:-false}" == true ]] && cocoa_supports "zoom-interpolation=on"; then
                cocoa_opts+=",zoom-interpolation=on"
            fi
        fi
        [[ "${DISPLAY_FULLSCREEN:-false}" == true ]] && cocoa_opts+=",full-screen=on"

        info "Using Cocoa display on macOS."
        [[ "$zoom_active" == true ]] && \
            info "→ Drag the window edge to resize; the guest display scales to fit."
        QEMU_ARGS+=(-display "$cocoa_opts")
    else
        # SDL windows are already freely resizable and scale the guest display,
        # so DISPLAY_ZOOM is a no-op here - it exists for the Cocoa backend,
        # which locks the window to the guest resolution without it.
        local sdl_opts="sdl,grab-mod=rctrl"
        [[ "${DISPLAY_FULLSCREEN:-false}" == true ]] && sdl_opts+=",full-screen=on"

        info "Using SDL display on Linux."
        info "→ Drag the window edge to resize; the guest display scales to fit."
        info "→ Press Right-Ctrl + G to release mouse grab."
        info "→ Press Left-Shift + Left-Command + Q/W for Quit/Close in 68k guest."
        info "→ Right-Command + Q/W for Quit/Close in PPC guest."
        QEMU_ARGS+=(-display "$sdl_opts")
    fi
}


# Choose an audio backend explicitly. QEMU defaults to ALSA on Linux, and on
# a machine with no sound card the Quadra's Apple Sound Chip fails to
# initialise and QEMU *segfaults* rather than degrading - so a headless or
# soundless Linux host cannot start a VM at all. AUDIO_BACKEND overrides the
# choice; "none" disables sound entirely.
select_audiodev() {
    if [[ -n "${AUDIO_BACKEND:-}" ]]; then
        echo "$AUDIO_BACKEND"
        return
    fi

    if [[ "$(detect_os)" == "macos" ]]; then
        echo "coreaudio"
        return
    fi

    # Linux: PipeWire/PulseAudio if a server answers, else a real ALSA card,
    # else no sound. /proc/asound/cards lists cards as " 0 [name ...".
    # Only a backend this QEMU was built with.
    if command_exists pactl && pactl info >/dev/null 2>&1 \
        && qemu_has_audiodev "${qemu_bin_path:-}" pa; then
        echo "pa"
    elif [[ -r /proc/asound/cards ]] && grep -qE '^ *[0-9]+ \[' /proc/asound/cards 2>/dev/null \
        && qemu_has_audiodev "${qemu_bin_path:-}" alsa; then
        echo "alsa"
    else
        echo "none"
    fi
}

build_m68k_args() {
    info "Building QEMU arguments for m68k (Quadra 800)..."
    local aio_backend="threads"
    info "Performance optimizations: CPU=m68040, Storage=writeback+${aio_backend}"

    local mac="${MAC_ADDRESS:-08:00:07:12:34:56}"

    # The q800 framebuffer only accepts a fixed set of modes. QEMU lists them
    # if DISPLAY_RES is invalid. 24-bit depth is available at 640x480 and
    # 800x600 only; 1152x870 tops out at 8-bit (256 colours).
    local display_res="${DISPLAY_RES:-1152x870x8}"
    info "Display resolution: ${display_res}"

    # The q800 audiodev property is QEMU 8.2, guaranteed by
    # require_qemu_version, so it is passed unconditionally.
    local audiodev
    audiodev=$(select_audiodev)
    info "Audio backend: ${audiodev}"

    QEMU_ARGS+=(
        -M "${MACHINE_TYPE},audiodev=audio0"
        -audiodev "${audiodev},id=audio0"
        -cpu m68040
        -m "$RAM_SIZE"
        -bios "$M68K_ROM"
        -g "$display_res"
        -nic "user,model=dp83932,mac=${mac}"
        -drive "file=$(qemu_value "$PRAM_FILE"),format=raw,if=mtd"
        -device "scsi-hd,scsi-id=${HD_SCSI_ID},drive=hd0"
        -drive "file=$(qemu_value "$HD_IMAGE"),format=qcow2,cache=writeback,aio=${aio_backend},detect-zeroes=on,if=none,id=hd0"
    )
    if [[ "$SHARED_DISK_AVAILABLE" == true ]]; then
        QEMU_ARGS+=(
            -device "scsi-hd,scsi-id=${SHARED_SCSI_ID:-4},drive=shared0"
            -drive "file=$(qemu_value "$SHARED_DISK_PATH"),format=raw,if=none,id=shared0"
        )
    fi
    if [[ -n "$CD_ISO_FILE" ]]; then
        QEMU_ARGS+=(
            -device "scsi-cd,scsi-id=${CD_SCSI_ID},drive=cd0"
            -drive "file=$(qemu_value "$CD_ISO_FILE"),format=raw,cache=writeback,aio=${aio_backend},if=none,media=cdrom,id=cd0"
        )
    fi
}

# The display card. By default QEMU's standard VGA, driven by the QEMU NDRV:
# every Mac OS runs it, unaccelerated. DISPLAY_GPU="radeon9700" fits an ATI
# Radeon 9700 PRO instead, which Mac OS X's own ATI drivers accelerate.
add_ppc_display_args() {
    local display_res="$1"

    if [[ "${DISPLAY_GPU:-std}" != "radeon9700" ]]; then
        QEMU_ARGS+=(-vga std -g "$display_res")
        return
    fi

    info "Display card: ATI Radeon 9700 PRO (${RADEON_VRAM_MB} MB)"
    # OpenBIOS builds a display node, and loads the NDRV, only for the PCI IDs
    # in its built-in table; the copy in roms/radeon has that entry patched to
    # the Radeon (1002:4E44). -L puts roms/radeon first on the firmware search
    # path, so it and the hardware-cursor NDRV (qemu_vga.ndrv) replace QEMU's.
    #
    # The card is pinned to PCI slot 0x0E because the boot command below finds
    # its node by path, and find-device fails silently anywhere else. It gives
    # the node what the card's FCode ROM would have: the VRAM size, and the
    # 9700 PRO identity that System Profiler reports.
    local vram_hex boot
    vram_hex=$(printf '%x' $((RADEON_VRAM_MB * 1048576)))
    boot="\" /pci@f2000000/QEMU,VGA@e\" ['] find-device catch 0= if"
    boot+=" h# ${vram_hex} encode-int \" VRAM,totalsize\" property"
    boot+=" \" ATY,R300\" encode-string \" model\" property"
    boot+=" \" 113-A06500-124\" encode-string \" ATY,Rom#\" property"
    boot+=" \" 109-A06501-00\" encode-string \" ATY,Card#\" property"
    boot+=" \" 1.88\" encode-string \" ATY,Fcode\" property"
    boot+=" device-end then init-program go"

    QEMU_ARGS+=(
        -L "$RADEON_FIRMWARE_DIR"
        -vga none
        -device "loader,addr=0x4000000,file=${RADEON_FIRMWARE_DIR}/ppc-ndrvloader"
        -prom-env "boot-command=${boot}"
        -global "uni-north-pci.agp-capable=on"
        -device "${RADEON_DEVICE},addr=0e.0,vgamem_mb=${RADEON_VRAM_MB},romfile="
        -g "$display_res"
    )
}

# DISPLAY_GPU="radeon9700" needs a QEMU built with the Radeon and the firmware
# in roms/radeon. Checked before preflight_checks creates the disk, so a
# missing build cannot leave a VM looking installed.
require_radeon() {
    qemu_has_radeon "$1" || die "DISPLAY_GPU=\"radeon9700\" needs a QEMU with the ${RADEON_DEVICE} device, and '${1}' does not have it.
       Run ./install-deps.sh and choose the Radeon 9700 source build."
    local f
    for f in openbios-ppc ppc-ndrvloader qemu_vga.ndrv; do
        require_file "${RADEON_FIRMWARE_DIR}/${f}" "Radeon firmware is missing"
    done
}

build_ppc_args() {
    info "Building QEMU arguments for ppc (PowerMac G4)..."
    local machine_string="${MACHINE_TYPE},via=pmu"
    local aio_backend="threads"
    info "Performance optimizations: CPU=G4-7400, Storage=writeback+${aio_backend}"

    local hd_i=1 cd_i=2
    [[ "$BOOT_TARGET" == "cd" ]] && hd_i=2 cd_i=1

    local mac="${MAC_ADDRESS:-}"
    local mac_prop=""
    if [[ -n "$mac" ]]; then
        mac_prop=",mac=${mac}"
    fi

    # Initial mode only - the guest can change resolution from the Displays
    # control panel / System Preferences once booted.
    local display_res="${DISPLAY_RES:-1024x768x32}"
    info "Display resolution: ${display_res} (initial)"

    QEMU_ARGS+=(
        -M "$machine_string"
        -cpu 7400_v2.9
        -m "$RAM_SIZE"
    )
    # Before any other PCI device, so nothing is auto-assigned the
    # Radeon's slot first.
    add_ppc_display_args "$display_res"

    # Sound, where the QEMU has a PowerMac sound chip: only the Radeon build
    # does, so it is probed rather than assumed.
    if qemu_has_screamer "$qemu_bin_path"; then
        local audiodev
        audiodev=$(select_audiodev)
        info "Audio backend: ${audiodev} (Screamer)"
        QEMU_ARGS+=(
            -audiodev "${audiodev},id=audio0"
            -global "screamer.audiodev=audio0"
        )
    fi
    # SSH_PORT forwards that host port, on 127.0.0.1 only, to the guest's
    # sshd (Mac OS X: Sharing > Remote Login), for scripting the guest.
    local netdev="user,id=net0"
    if [[ -n "${SSH_PORT:-}" ]]; then
        netdev+=",hostfwd=tcp:127.0.0.1:${SSH_PORT}-:22"
        info "SSH: ssh -p ${SSH_PORT} <user>@127.0.0.1 (turn on Remote Login in the guest)"
    fi
    QEMU_ARGS+=(
        -netdev "$netdev"
        -device "sungem,netdev=net0${mac_prop}"
        -device "pci-ohci,id=ohci"
        -device "usb-mouse,bus=ohci.0"
        -device "usb-kbd,bus=ohci.0"
        -drive "file=$(qemu_value "$HD_IMAGE"),format=qcow2,cache=writeback,aio=${aio_backend},detect-zeroes=on,if=none,id=hd0"
        -device "ide-hd,bus=ide.0,unit=0,drive=hd0,bootindex=${hd_i}"
    )
    if [[ "$SHARED_DISK_AVAILABLE" == true ]]; then
        QEMU_ARGS+=(
            -drive "file=$(qemu_value "$SHARED_DISK_PATH"),format=raw,if=none,id=shared0"
            -device "ide-hd,bus=ide.1,unit=0,drive=shared0"
        )
    fi
    if [[ -n "$CD_ISO_FILE" ]]; then
        QEMU_ARGS+=(
            -drive "file=$(qemu_value "$CD_ISO_FILE"),format=raw,cache=writeback,aio=${aio_backend},if=none,id=cd0,media=cdrom"
            -device "ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=${cd_i}"
        )
    fi
}

# --- Choosing and loading a VM ----------------------------------------------

# Sets CONFIG_FILE from a menu.
choose_vm() {
    if ! find_files_with_names "vms" "*.conf" "parent_dir" "-mindepth 2 -maxdepth 2 -type f"; then
        error "No VM configurations found in 'vms/' directory"
        info "Create one with: ./run-mac.sh --create-config <vm-name>"
        die "No VM configurations found"
    fi

    # Build menu entries with descriptions (if available)
    local entries=() i description choice
    for i in "${!FOUND_FILES[@]}"; do
        # In a subshell, so one config's settings cannot leak into another
        # shellcheck source=/dev/null  # VM configs are user files
        description=$(source "${FOUND_FILES[$i]}" 2>/dev/null && echo "${DESCRIPTION:-}")
        entries+=("${FOUND_NAMES[$i]}${description:+ - $description}")
    done

    choice=$(menu "Choose a VM:" "${entries[@]}")
    [[ "$choice" == "QUIT" ]] && exit 0

    for i in "${!entries[@]}"; do
        if [[ "${entries[$i]}" == "$choice" ]]; then
            CONFIG_FILE="${FOUND_FILES[$i]}"
            return 0
        fi
    done
    die "Selection '${choice}' did not match any VM"
}

# Sets CD_ISO_FILE and BOOT_TARGET from menus. 1 means "Back".
choose_iso() {
    # find -name is case-sensitive on every filesystem, so uppercase variants
    # need their own pattern even on case-insensitive macOS.
    local options=("None (Boot from Hard Drive)") files=() pattern i
    for pattern in "*.iso" "*.ISO" "*.toast" "*.dmg" "*.img" "*.dsk"; do
        if find_files_with_names "iso" "$pattern" "basename" "-maxdepth 1 -type f"; then
            options+=("${FOUND_NAMES[@]}")
            files+=("${FOUND_FILES[@]}")
        fi
    done

    local choice action
    while true; do
        header "Select an ISO file to attach (optional)"
        CD_ISO_FILE="" BOOT_TARGET="hd"
        choice=$(menu "Choose an ISO:" "${options[@]}" "Back")
        case "$choice" in
            "QUIT") exit 0 ;;
            "BACK") return 1 ;;
            "NONE") return 0 ;;
        esac
        for i in "${!files[@]}"; do
            if [[ "$(basename "${files[$i]}")" == "$choice" ]]; then
                CD_ISO_FILE="${files[$i]}"
                break
            fi
        done

        action=$(menu "How should the ISO be used?" \
            "Boot from Hard Drive (mount ISO on desktop)" \
            "Boot from CD/ISO (for OS installation, etc.)" \
            "Back")
        case "$action" in
            "QUIT") exit 0 ;;
            "BACK") continue ;;
            *"CD/ISO"*) BOOT_TARGET="cd" ;;
        esac
        return 0
    done
}

interactive_launch() {
    while true; do
        header "Select a Virtual Machine to launch"
        choose_vm
        load_config "$CONFIG_FILE"
        # A new VM with a default installer needs no ISO menu.
        if [[ ! -f "$HD_IMAGE" && -n "${DEFAULT_INSTALLER:-}" ]]; then
            header "First Run Detected"
            info "This VM will use its default installer: ${C_BLUE}${DEFAULT_INSTALLER}${C_RESET}"
            return 0
        fi
        choose_iso && return 0
    done
}

# Read a VM config, fill in the documented defaults and reject what cannot work.
load_config() {
    local conf="$1"
    require_file "$conf" "Config file not found"

    # Start clean: nothing from the environment or a previously chosen config.
    unset ARCH HD_IMAGE HD_SIZE RAM_SIZE MACHINE_TYPE PRAM_FILE MAC_ADDRESS \
        HD_SCSI_ID CD_SCSI_ID SHARED_SCSI_ID DISPLAY_GPU DEFAULT_INSTALLER \
        DESCRIPTION SSH_PORT
    # shellcheck source=/dev/null  # VM configs are user files
    source "$conf" || die "Could not read ${conf}"

    case "${ARCH:-}" in
        m68k)
            : "${MACHINE_TYPE:=q800}" "${RAM_SIZE:=128M}" "${HD_SIZE:=2G}" ;;
        ppc)
            : "${MACHINE_TYPE:=mac99}" "${RAM_SIZE:=512M}" "${HD_SIZE:=10G}" ;;
        "") die "Config '${conf}' does not set ARCH (expected \"m68k\" or \"ppc\")" ;;
        *) die "Config '${conf}' has unsupported ARCH=\"${ARCH}\" (expected \"m68k\" or \"ppc\")" ;;
    esac
    [[ -n "${HD_IMAGE:-}" ]] || die "Config '${conf}' does not set HD_IMAGE (the hard disk file)"

    : "${PRAM_FILE:=$(dirname "$HD_IMAGE")/pram.img}"
    : "${HD_SCSI_ID:=6}" "${CD_SCSI_ID:=3}" "${SHARED_SCSI_ID:=4}"
    local name
    for name in HD_SCSI_ID CD_SCSI_ID SHARED_SCSI_ID; do
        [[ "${!name}" =~ ^[0-6]$ ]] || die "Config '${conf}': ${name} must be 0 to 6, not \"${!name}\""
    done
    [[ "$HD_SCSI_ID" != "$CD_SCSI_ID" && "$HD_SCSI_ID" != "$SHARED_SCSI_ID" \
        && "$CD_SCSI_ID" != "$SHARED_SCSI_ID" ]] \
        || die "Config '${conf}': HD_SCSI_ID, CD_SCSI_ID and SHARED_SCSI_ID must differ"
    [[ "${SSH_PORT:-}" =~ ^[0-9]*$ ]] || die "Config '${conf}': SSH_PORT must be a port number"

    case "${DISPLAY_GPU:-std}" in
        std) ;;
        radeon9700)
            [[ "$ARCH" == "ppc" ]] || die "Config '${conf}' sets DISPLAY_GPU=\"radeon9700\", a PowerMac G4 card, on ARCH=\"${ARCH}\""
            ;;
        *) die "Config '${conf}' has unsupported DISPLAY_GPU=\"${DISPLAY_GPU}\" (expected \"std\" or \"radeon9700\")" ;;
    esac
}

# --- Starting ----------------------------------------------------------------

# Sets qemu_bin_path and qemu_img_path.
find_qemu() {
    # QEMUMAC_QEMU_INSTALL_DIR exists for the test suite, whose stub QEMU on
    # PATH would otherwise lose to a real local build.
    local local_dir="${QEMUMAC_QEMU_INSTALL_DIR:-$LOCAL_QEMU_DIR}"
    local name="qemu-system-${ARCH}"

    if executable_exists "${local_dir}/bin/${name}"; then
        info "Using local QEMU build from './${local_dir}/'"
        qemu_bin_path="${local_dir}/bin/${name}"
        qemu_img_path="${local_dir}/bin/qemu-img"
    elif command_exists "$name"; then
        info "Using system QEMU found in PATH."
        qemu_bin_path="$name"
        qemu_img_path="qemu-img"
    else
        die "QEMU executable '${name}' not found. Run ./install-deps.sh"
    fi
}

# Checked before anything of this VM's is written: a second start would patch
# the PRAM under the running one.
refuse_if_running() {
    disk_in_use "$HD_IMAGE"
    case $? in
        0) die "This VM is already running (something has ${HD_IMAGE} open). Shut it down first." ;;
        2) die "Cannot tell whether this VM is already running. Install lsof, then retry." ;;
    esac
}

start_qemu() {
    local QEMU_ARGS=("$qemu_bin_path")

    # A unix-socket HMP monitor alongside the display, so a live VM can be
    # scripted or screendumped. It is in the VM's own directory so two VMs
    # never share a path.
    local monitor_sock
    monitor_sock="$(dirname "$HD_IMAGE")/monitor.sock"
    rm -f "$monitor_sock"
    QEMU_ARGS+=(-monitor "unix:$(qemu_value "$monitor_sock"),server,nowait")

    build_display_and_input_args
    # if/else, not `test && a || b`: if build_m68k_args ever returned
    # non-zero, the || branch would also run and append PPC devices to an
    # m68k command line.
    if [[ "$ARCH" == "m68k" ]]; then
        build_m68k_args
    else
        build_ppc_args
    fi
    # Last, so that nothing scrolls it away.
    [[ "$FIRST_BOOT" != true ]] || first_boot_help
    info "Starting QEMU..."
    >&2 echo "---"
    exec "${QEMU_ARGS[@]}"
}

usage() {
    cat << EOF
Usage: $0 [options]

With no arguments, launches an interactive VM selector.

Start a VM:
  -c, --config <file>        VM configuration file to use
  -i, --iso <file>           ISO/disk image to attach
      --boot-from-cd         Boot from attached ISO instead of hard drive
  -y, --yes                  Do not ask before downloading

Create a VM:
      --create-config <name> Create a new VM configuration
      --arch <m68k|ppc>      Ask nothing: use this and the options below
      --installer <key>      Default installer from the database, or "none"
      --gpu <std|radeon9700> Display card (ppc)
      --description <text>   Text shown in the VM menu

  -h, --help                 Show this help message
EOF
}

parse_args() {
    while [[ $# -gt 0 ]]; do
        case $1 in
            -h|--help) usage; exit 0 ;;
            --boot-from-cd) BOOT_TARGET="cd"; shift; continue ;;
            -y|--yes) ASSUME_YES=true; shift; continue ;;
            --create-config|-c|--config|-i|--iso|--arch|--installer|--gpu|--description) ;;
            *) die "Unknown option: $1 (see --help)" ;;
        esac
        [[ $# -ge 2 && -n "$2" ]] || die "$1 needs a value (see --help)"
        case $1 in
            --create-config) CREATE_VM_NAME="$2" ;;
            -c|--config) CONFIG_FILE="$2" ;;
            -i|--iso) CD_ISO_FILE="$2" ;;
            --arch) NEW_ARCH="$2" ;;
            --installer) NEW_INSTALLER="$2" ;;
            --gpu) NEW_GPU="$2" ;;
            --description) NEW_DESCRIPTION="$2" ;;
        esac
        shift 2
    done
}

main() {
    local CONFIG_FILE="" BOOT_TARGET="hd" CD_ISO_FILE="" CREATE_VM_NAME=""
    local NEW_ARCH="" NEW_INSTALLER="" NEW_GPU="" NEW_DESCRIPTION=""
    local qemu_bin_path="" qemu_img_path="" FIRST_BOOT=false

    parse_args "$@"

    if [[ -n "$CREATE_VM_NAME" ]]; then
        [[ -z "${CONFIG_FILE}${CD_ISO_FILE}" ]] || die "--create-config takes no --config or --iso"
        generate_config "$CREATE_VM_NAME"
        exit 0
    fi
    [[ -z "${NEW_ARCH}${NEW_INSTALLER}${NEW_GPU}${NEW_DESCRIPTION}" ]] \
        || die "--arch, --installer, --gpu and --description go with --create-config"

    # Nothing, or only --yes, means the menus.
    if [[ -z "$CONFIG_FILE" && -z "$CD_ISO_FILE" && "$BOOT_TARGET" == "hd" ]]; then
        interactive_launch
    else
        [[ -n "$CONFIG_FILE" ]] || die "No configuration specified: use --config <file>"
        load_config "$CONFIG_FILE"
    fi

    find_qemu
    require_qemu_version "$qemu_bin_path"
    [[ "${DISPLAY_GPU:-std}" == "radeon9700" ]] && require_radeon "$qemu_bin_path"

    refuse_if_running
    preflight_checks
    start_qemu
}

main "$@"
