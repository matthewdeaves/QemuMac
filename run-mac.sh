#!/usr/bin/env bash
set -Euo pipefail
source "$(dirname "$0")/lib/common.sh"
source "$(dirname "$0")/lib/vm-config.sh"

# --- Creating a VM -----------------------------------------------------------

# Each choose_* sets its NEW_* value from a menu; 1 means "Back".
choose_arch() {
    local choice
    choice=$(menu "Choose an architecture for '${1}':" \
        "m68k (Macintosh Quadra)" \
        "ppc (PowerMac G4)") || exit 1
    case "$choice" in
        "QUIT") exit 0 ;;
        "m68k (Macintosh Quadra)") NEW_ARCH="m68k" ;;
        "ppc (PowerMac G4)") NEW_ARCH="ppc" ;;
        *) die "Unrecognised architecture selection: ${choice}" ;;
    esac
}

# "key<tab>name" for every operating system in the database that runs on $1.
installers_for() {
    local db
    db=$(load_software_db) || die "Could not read the software database"
    printf '%s' "$db" | jq -r --arg arch "$1" \
        '.cds | to_entries[] | select(.value.category == "Operating Systems"
             and (.value.architectures // [] | index($arch)))
         | "\(.key)\t\(.value.name)"'
}

choose_installer() {
    local names=("$MENU_NO_INSTALLER") keys=("") key name choice i list
    # Not read from a process substitution: a failure there would be lost.
    list=$(installers_for "$NEW_ARCH") || exit 1
    while IFS=$'\t' read -r key name; do
        [[ -n "$key" ]] || continue
        keys+=("$key")
        names+=("$name")
    done <<< "$list"

    header "Select Default Installer (Optional)"
    info "An installer chosen here is downloaded and used on the first run."
    choice=$(menu "Choose a default installer:" "${names[@]}" "Back") || exit 1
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
        "Back") || exit 1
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
        local list
        list=$(installers_for "$NEW_ARCH") || exit 1
        cut -f1 <<< "$list" | grep -xF -- "$NEW_INSTALLER" >/dev/null \
            || die "No ${NEW_ARCH} installer called '${NEW_INSTALLER}' in the software database"
    fi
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
    [[ "$NEW_DESCRIPTION" != *[[:cntrl:]]* ]] || die "--description must be one line"
    # A broken custom list is reported before anything is asked or made.
    load_software_db >/dev/null || exit 1

    choose_vm_settings "$vm_name"
    check_vm_settings
    info "Creating new VM: ${vm_name} (${NEW_ARCH})"

    # Created last, so abandoning any prompt above leaves no empty directory.
    # Plain mkdir fails if it appeared meanwhile, so no config is overwritten.
    ensure_directory "vms"
    mkdir "$vm_dir" || die "Could not create ${vm_dir}"
    write_config "$vm_name" "$vm_dir" > "$conf_file" || die "Could not write ${conf_file}"

    success "Config created at: ${C_BLUE}${conf_file}${C_RESET}"
    info "Start it with:"
    >&2 echo "  ./run-mac.sh --config $(shell_word "$conf_file")"
}

# --- Before starting ---------------------------------------------------------

setup_first_run_installer() {
    local installer_key="$1" iso_path

    header "Setting up first-run installer"
    info "VM appears to be new - setting up installer media automatically"

    # Stop here, before any disk exists.
    find_software "$installer_key" "cd" \
        || die "DEFAULT_INSTALLER=\"${installer_key}\" in ${CONFIG_FILE} is not in the software database. Fix or remove that line, or pass --iso."

    require_download_fields
    iso_path=$(resolve_download_path "cd" "$installer_key" "$ITEM_FILENAME" "$ITEM_NICE")
    if ! file_exists "$iso_path"; then
        info "'${ITEM_NAME}' will be downloaded to ${iso_path}."
        info "CD images range from a few hundred MB to several GB."
        confirm "Download it now?" yes \
            || die "Nothing downloaded. Use --iso to supply your own installer."
    fi
    download_and_place_file "$ITEM_URL" "$ITEM_MD5" "$iso_path" "$ITEM_FILENAME"

    CD_ISO_FILE="$iso_path"
    BOOT_TARGET="cd"
    info "Configured to boot from installer media"
}

setup_rom_if_missing() {
    local rom_path="$1"

    if file_exists "$rom_path"; then
        return 0
    fi

    header "Setting up m68k ROM"
    info "ROM file not found - downloading automatically"
    find_software "quadra800" "rom" \
        || die "The software database has no Quadra 800 ROM. Put it at '${rom_path}' yourself."
    require_download_fields
    download_and_place_file "$ITEM_URL" "$ITEM_MD5" "$rom_path" "$ITEM_FILENAME"
}

# True when nothing is installed: there is no hard disk yet, or nothing was
# ever written to it (QEMU did not start, or no installer was run). A disk
# qemu-img will not report on counts as used.
disk_needs_install() {
    local map
    [[ -e "$HD_IMAGE" ]] || return 0
    map=$("$qemu_img_path" map --output=json "$HD_IMAGE" 2>/dev/null) || return 1
    grep -q '"data": false' <<<"$map" && ! grep -q '"data": true' <<<"$map"
}

preflight_checks() {
    local create=false new_vm=false
    if [[ ! -e "$HD_IMAGE" && ! -L "$HD_IMAGE" ]]; then
        create=true
    else
        require_file "$HD_IMAGE" "HD_IMAGE is not a disk image file"
    fi
    disk_needs_install && new_vm=true

    # The disk is created last: anything that fails here leaves nothing behind.
    prepare_media "$new_vm"

    # Prompts and downloads take a long time: look again.
    refuse_if_running
    check_disk_unchanged "$create" "$new_vm"

    [[ "$ARCH" == "m68k" ]] && prepare_pram
    setup_shared_disk

    if [[ "$create" == true ]]; then
        info "Hard disk not found. Creating '${HD_IMAGE}' (${HD_SIZE})."
        create_image qcow2 "$HD_IMAGE" "$HD_SIZE"
    fi
    [[ "$new_vm" != true ]] || FIRST_BOOT=true
}

# The CD and ROM this start needs, downloading what is missing. $1 = whether
# the hard disk has nothing installed.
prepare_media() {
    # An explicit --iso wins over DEFAULT_INSTALLER.
    if [[ "$1" == true && -n "$DEFAULT_INSTALLER" && -z "$CD_ISO_FILE" ]]; then
        setup_first_run_installer "$DEFAULT_INSTALLER"
    elif [[ "$1" == true && -n "$DEFAULT_INSTALLER" ]]; then
        info "Using the ISO given on the command line instead of the default installer"
    fi
    [[ "$BOOT_TARGET" != "cd" || -n "$CD_ISO_FILE" ]] \
        || die "--boot-from-cd needs a CD: pass --iso <file> too."

    [[ "$ARCH" == "m68k" ]] && setup_rom_if_missing "$M68K_ROM"

    [[ -z "$CD_ISO_FILE" ]] \
        || require_file "$CD_ISO_FILE" "ISO file '${CD_ISO_FILE}' is specified but not found."
}

# $1 = the hard disk was missing, $2 = it had nothing installed. Neither may
# have changed while this script was waiting.
check_disk_unchanged() {
    if [[ "$1" == true ]]; then
        [[ ! -e "$HD_IMAGE" ]] \
            || die "'${HD_IMAGE}' appeared while this script was waiting. Run it again."
    elif [[ "$2" == true ]]; then
        disk_needs_install \
            || die "'${HD_IMAGE}' was written to while this script was waiting. Run it again."
    fi
}

# Create a disk image where there is none. QEMU writes it in a temporary folder
# beside it, and only that folder is ever removed; the finished disk is then
# put in place by a step that cannot overwrite.
create_image() {
    local format="$1" path="$2" size="$3" dir
    dir=$(dirname "$path")
    ensure_directory "$dir"
    make_temp "$dir" -d
    "$qemu_img_path" create -f "$format" "${TEMP_PATH}/disk" "$size" > /dev/null \
        || die "Failed to create disk image '${path}'"
    place_new_file "${TEMP_PATH}/disk" "$path" \
        || die "Could not put the new disk at '${path}'. If something else made that file meanwhile, it was left alone. Run again."
    rmdir "$TEMP_PATH" 2>/dev/null || true
}

# The database key of the attached CD, if it is this VM's default installer.
attached_installer() {
    local path
    [[ -n "$DEFAULT_INSTALLER" && -n "$CD_ISO_FILE" ]] || return 0
    find_software "$DEFAULT_INSTALLER" "cd" || return 0
    path=$(resolve_download_path "cd" "$DEFAULT_INSTALLER" "$ITEM_FILENAME" "$ITEM_NICE")
    [[ "$(basename "$CD_ISO_FILE")" != "$(basename "$path")" ]] || echo "$DEFAULT_INSTALLER"
}

# An installer shows two blank disks, and only their sizes tell them apart.
describe_disks() {
    [[ "$SHARED_DISK_AVAILABLE" == true ]] || return 0
    local shared=$(($(wc -c < "$SHARED_DISK") / 1048576))
    info "Two disks are offered: the hard disk is the ${HD_SIZE} one, the ${shared}M one is the shared disk."
    info "Do not install onto the shared disk. Erase it only while it is blank, as Mac OS Standard."
}

first_boot_help() {
    header "First boot"
    if [[ -z "$CD_ISO_FILE" ]]; then
        info "The hard disk is empty and no installer is attached. Shut down, then run this,"
        info "with the path of your CD image in place of CD.iso:"
        >&2 echo "  ./run-mac.sh --config $(shell_word "$CONFIG_FILE") --iso CD.iso --boot-from-cd"
        return
    fi
    info "The hard disk is empty."
    describe_disks
    info "In the window that opens:"
    case "$(attached_installer)" in
        macos_x_leopard)
            info "  1. In the installer, open Disk Utility and erase the hard disk"
            info "  2. Install. It ends by saying the installation failed: that is expected"
            info "  3. Choose the hard disk as the startup disk and let it restart from the CD"
            info "  4. At the language screen, close the window"
            info "  5. Run again and choose '${MENU_NO_ISO}'" ;;
        macos_x_tiger)
            info "  1. In the installer, open Disk Utility and erase the hard disk"
            info "  2. Install onto it"
            info "  3. When it restarts into the installer again, close the window"
            info "  4. Run again and choose '${MENU_NO_ISO}'" ;;
        apple_legacy_recovery)
            info "  1. Initialise the hard disk with Drive Setup"
            info "  2. Install Mac OS 7.6.1 from the CD onto it"
            info "  3. Shut down from the Special menu"
            info "  4. Run again and choose '${MENU_NO_ISO}'"
            info "Mac OS 7 makes only one kind of volume, the one later called Mac OS Standard." ;;
        *)
            info "  1. Initialise the hard disk (Drive Setup; Disk Utility on Mac OS X)"
            info "  2. Run the installer onto it"
            info "  3. Shut down, run again and choose '${MENU_NO_ISO}'" ;;
    esac
    if [[ -n "$(attached_installer)" ]]; then
        info "If you stop before erasing the hard disk, run again: the installer starts by itself."
        info "After that, pick it in the ISO list and boot from it."
    else
        info "If you stop before installing, run again, pick the ISO and boot from it."
    fi
}

prepare_pram() {
    local size
    if [[ -e "$PRAM_FILE" ]]; then
        # Never patch something that is not a PRAM file.
        size=$(($(wc -c < "$PRAM_FILE")))
        [[ $size -eq 256 ]] \
            || die "PRAM_FILE '${PRAM_FILE}' is not a PRAM file (it should be 256 bytes). Move it away and run again."
    else
        info "PRAM file not found. Creating '${PRAM_FILE}'."
        ensure_directory "$(dirname "$PRAM_FILE")"
        make_temp "$(dirname "$PRAM_FILE")"
        dd if=/dev/zero of="$TEMP_PATH" bs=256 count=1 2>/dev/null \
            || die "Failed to create PRAM file '${PRAM_FILE}'"
        place_new_file "$TEMP_PATH" "$PRAM_FILE" \
            || die "Could not put the new PRAM file at '${PRAM_FILE}'"
    fi
    set_boot_m68k "$PRAM_FILE" "$BOOT_TARGET"
}

# Attach the shared disk only when it is known to be free. Nothing arbitrates
# access to the image, so two writers corrupt the HFS volume.
setup_shared_disk() {
    SHARED_DISK_AVAILABLE=false

    # Held by QEMU when the disk is attached, and given back when it is not.
    if ! lock_disk "$SHARED_DISK"; then
        SHARED_DISK_WARNING="The shared disk ${SHARED_DISK} is NOT attached: something else is opening or using it. ${LOCK_WHY}"
        return 0
    fi
    disk_in_use "$SHARED_DISK"
    case $? in
        0)
            unlock_disk "$SHARED_DISK"
            SHARED_DISK_WARNING="The shared disk ${SHARED_DISK} is NOT attached: another VM or the host is using it. Close that (or run $(mount_command) -u) and restart this VM."
            return 0
            ;;
        2)
            unlock_disk "$SHARED_DISK"
            SHARED_DISK_WARNING="The shared disk ${SHARED_DISK} is NOT attached: cannot tell whether it is in use. ${DISK_UNKNOWN_WHY}"
            return 0
            ;;
    esac

    SHARED_DISK_AVAILABLE=true

    if ! file_exists "$SHARED_DISK"; then
        info "Creating the shared disk '${SHARED_DISK}' (${SHARED_DISK_SIZE})."
        create_image raw "$SHARED_DISK" "$SHARED_DISK_SIZE"
        info "Erase it as Mac OS Standard inside a VM before using it."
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
        info "Patching PRAM to boot from the hard disk (SCSI ID ${scsi_id})..."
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
        die "QEMU ${version} is too old - QemuMac needs ${QEMU_MIN_VERSION} or later. Build a current one with:
  ./install-deps.sh --method stable --location local"
    fi
}

build_display_and_input_args() {
    local host_os
    host_os=$(detect_os)

    if [[ "$host_os" == "macos" ]]; then
        # zoom-to-fit makes the window freely resizable and scales the guest
        # framebuffer to match. Without it the window is locked to the guest
        # resolution, which looks tiny on a Retina display.
        # Command reaches the guest as Command, which is right for an Apple
        # keyboard. KEYBOARD_SWAP_OPT_CMD=true is for PC keyboards, whose Alt
        # key sits where Command does.
        local cocoa_opts="cocoa"
        [[ "$KEYBOARD_SWAP_OPT_CMD" == true ]] && cocoa_opts+=",swap-opt-cmd=on"
        if [[ "$DISPLAY_ZOOM" == true ]]; then
            # zoom-to-fit is QEMU 8.2, which require_qemu_version has already
            # guaranteed, so it needs no probe.
            cocoa_opts+=",zoom-to-fit=on"
            # Smooth scaling; off (nearest-neighbour) keeps classic Mac OS
            # pixel art crisp at integer scale factors. This one is 9.0, above
            # the floor, so it is still probed.
            if [[ "$DISPLAY_SMOOTH" == true ]] && cocoa_supports "zoom-interpolation=on"; then
                cocoa_opts+=",zoom-interpolation=on"
            fi
        fi
        [[ "$DISPLAY_FULLSCREEN" == true ]] && cocoa_opts+=",full-screen=on"

        QEMU_ARGS+=(-display "$cocoa_opts")
    else
        # SDL windows are already freely resizable and scale the guest display,
        # so DISPLAY_ZOOM is a no-op here - it exists for the Cocoa backend,
        # which locks the window to the guest resolution without it.
        local sdl_opts="sdl,grab-mod=rctrl"
        [[ "$DISPLAY_FULLSCREEN" == true ]] && sdl_opts+=",full-screen=on"

        info "Right-Ctrl + G releases the mouse."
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
    local aio_backend="threads"

    # The q800 audiodev property is QEMU 8.2, guaranteed by
    # require_qemu_version, so it is passed unconditionally.
    local audiodev
    audiodev=$(select_audiodev)

    QEMU_ARGS+=(
        -M "${MACHINE_TYPE},audiodev=audio0"
        -audiodev "${audiodev},id=audio0"
        -cpu m68040
        -m "$RAM_SIZE"
        -bios "$M68K_ROM"
        -g "$DISPLAY_RES"
        -nic "user,model=dp83932,mac=${MAC_ADDRESS}"
        -drive "file=$(qemu_value "$PRAM_FILE"),format=raw,if=mtd"
        -device "scsi-hd,scsi-id=${HD_SCSI_ID},drive=hd0"
        -drive "file=$(qemu_value "$HD_IMAGE"),format=qcow2,cache=writeback,aio=${aio_backend},detect-zeroes=on,if=none,id=hd0"
    )
    if [[ "$SHARED_DISK_AVAILABLE" == true ]]; then
        QEMU_ARGS+=(
            -device "scsi-hd,scsi-id=${SHARED_SCSI_ID},drive=shared0"
            -drive "file=$(qemu_value "$SHARED_DISK"),format=raw,if=none,id=shared0"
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

    if [[ "$DISPLAY_GPU" != "radeon9700" ]]; then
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

# A backend this QEMU was not built with stops it after the disks are made.
require_audiodev() {
    [[ -n "$AUDIO_BACKEND" ]] || return 0
    # A PowerMac without the sound chip is given no audio backend at all.
    [[ "$ARCH" == "m68k" ]] || qemu_has_screamer "$1" || return 0
    local has
    qemu_has_audiodev "$1" "$AUDIO_BACKEND" && return 0
    has=$("$1" -audiodev help 2>&1 | sed 1d | tr '\n' ' ')
    die "${CONFIG_FILE} sets AUDIO_BACKEND=\"${AUDIO_BACKEND}\", which this QEMU does not have. It has: ${has}
       Use one of those, or remove the line."
}

# DISPLAY_GPU="radeon9700" needs a QEMU built with the Radeon and the firmware
# in roms/radeon. Checked before preflight_checks creates the disk, so a
# missing build cannot leave a VM looking installed.
require_radeon() {
    local how="Build one with:
  ./install-deps.sh --method radeon --location local"
    [[ "$(detect_os)" == "macos" ]] || how="That build is for macOS: set DISPLAY_GPU=\"std\" in ${CONFIG_FILE}."
    qemu_has_radeon "$1" || die "DISPLAY_GPU=\"radeon9700\" needs a QEMU with the ${RADEON_DEVICE} device, and '${1}' does not have it.
       ${how}"
    local f
    for f in openbios-ppc ppc-ndrvloader qemu_vga.ndrv; do
        require_file "${RADEON_FIRMWARE_DIR}/${f}" "Radeon firmware is missing"
    done
}

build_ppc_args() {
    local machine_string="${MACHINE_TYPE},via=pmu"
    local aio_backend="threads"

    local hd_i=1 cd_i=2
    [[ "$BOOT_TARGET" == "cd" ]] && hd_i=2 cd_i=1

    local mac_prop=""
    [[ -z "$MAC_ADDRESS" ]] || mac_prop=",mac=${MAC_ADDRESS}"

    QEMU_ARGS+=(
        -M "$machine_string"
        -cpu 7400_v2.9
        -m "$RAM_SIZE"
    )
    # Before any other PCI device, so nothing is auto-assigned the
    # Radeon's slot first.
    add_ppc_display_args "$DISPLAY_RES"

    # Sound, where the QEMU has a PowerMac sound chip: only the Radeon build
    # does, so it is probed rather than assumed.
    if qemu_has_screamer "$qemu_bin_path"; then
        local audiodev
        audiodev=$(select_audiodev)
        QEMU_ARGS+=(
            -audiodev "${audiodev},id=audio0"
            -global "screamer.audiodev=audio0"
        )
    fi
    # SSH_PORT forwards that host port, on 127.0.0.1 only, to the guest's
    # sshd (Mac OS X: Sharing > Remote Login), for scripting the guest.
    local netdev="user,id=net0"
    if [[ -n "$SSH_PORT" ]]; then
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
            -drive "file=$(qemu_value "$SHARED_DISK"),format=raw,if=none,id=shared0"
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
        info "Create one with: ./run-mac.sh --create-config my_mac"
        die "No VM configurations found"
    fi

    # Build menu entries with descriptions (if available)
    local entries=() i description choice
    for i in "${!FOUND_FILES[@]}"; do
        # In a subshell, so one config's settings cannot leak into another
        # shellcheck source=/dev/null  # VM configs are user files
        description=$(unset DESCRIPTION; source "${FOUND_FILES[$i]}" 2>/dev/null && echo "${DESCRIPTION:-}")
        entries+=("${FOUND_NAMES[$i]}${description:+ - $description}")
    done

    choice=$(menu "Choose a VM:" "${entries[@]}") || exit 1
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
    local options=("$MENU_NO_ISO") files=() pattern i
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
        choice=$(menu "Choose an ISO:" "${options[@]}" "Back") || exit 1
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

        # An empty disk has nothing to boot, so there is nothing to ask.
        if disk_needs_install; then
            info "The hard disk is empty, so this Mac boots from the CD."
            BOOT_TARGET="cd"
            return 0
        fi

        action=$(menu "How should the ISO be used?" \
            "Boot from hard disk (the CD appears on the desktop)" \
            "Boot from CD/ISO (for OS installation, etc.)" \
            "Back") || exit 1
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
        find_qemu_img
        if [[ -n "$DEFAULT_INSTALLER" ]] && disk_needs_install; then
            header "First Run Detected"
            info "This VM will use its default installer: ${C_BLUE}${DEFAULT_INSTALLER}${C_RESET}"
            return 0
        fi
        choose_iso && return 0
    done
}

# --- Starting ----------------------------------------------------------------

# The local source build if there is one. QEMUMAC_QEMU_INSTALL_DIR exists for
# the test suite, whose stub QEMU on PATH would otherwise lose to a real build.
local_qemu_dir() {
    echo "${QEMUMAC_QEMU_INSTALL_DIR:-$LOCAL_QEMU_DIR}"
}

# Sets qemu_img_path.
find_qemu_img() {
    qemu_img_path="$(local_qemu_dir)/bin/qemu-img"
    executable_exists "$qemu_img_path" || qemu_img_path="qemu-img"
}

# Sets qemu_bin_path and qemu_img_path.
find_qemu() {
    local local_dir name="qemu-system-${ARCH}"
    local_dir=$(local_qemu_dir)

    if executable_exists "${local_dir}/bin/${name}"; then
        info "Using the local QEMU build in ${local_dir}"
        qemu_bin_path="${local_dir}/bin/${name}"
        find_qemu_img
    elif command_exists "$name"; then
        qemu_bin_path="$name"
        qemu_img_path="qemu-img"
    else
        die "QEMU executable '${name}' not found. Run ./install-deps.sh"
    fi
}

# Checked before anything of this VM's is written: a second start would patch
# the PRAM under the running one.
refuse_if_running() {
    # Held until this script, and then the QEMU it becomes, ends.
    lock_disk "$HD_IMAGE" || die "This VM is being started or is running already. ${LOCK_WHY}"
    disk_in_use "$HD_IMAGE"
    case $? in
        0) die "This VM is already running (something has ${HD_IMAGE} open). Shut it down first." ;;
        2) die "Cannot tell whether this VM is already running. ${DISK_UNKNOWN_WHY}" ;;
    esac
}

start_qemu() {
    local QEMU_ARGS=("$qemu_bin_path")

    # A unix-socket HMP monitor alongside the display, so a live VM can be
    # scripted or screendumped. It is in the VM's own directory so two VMs
    # never share a path.
    local monitor_sock
    monitor_sock="$(dirname "$HD_IMAGE")/monitor.sock"
    [[ ! -S "$monitor_sock" ]] || rm -f "$monitor_sock"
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
    [[ -z "$SHARED_DISK_WARNING" ]] || error "$SHARED_DISK_WARNING"
    info "Starting QEMU..."
    >&2 echo "---"
    exec "${QEMU_ARGS[@]}"
}

usage() {
    cat << EOF
Usage: $0 [options]

With no arguments, launches an interactive VM selector.

Start a VM:
  -c, --config <name|file>   VM to start: its name, or its config file
  -i, --iso <file>           ISO/disk image to attach
      --boot-from-cd         Boot from the attached ISO, not the hard disk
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
            -c|--config)
                CONFIG_FILE=$(absolute_path "$2")
                # A bare VM name means that VM in vms/.
                [[ -f "$2" || "$2" == */* || "$2" == *.conf ]] \
                    || CONFIG_FILE="$(CDPATH='' cd "$(dirname "$0")" && pwd)/vms/$2/$2.conf" ;;
            -i|--iso) CD_ISO_FILE=$(absolute_path "$2") ;;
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
    local qemu_bin_path="" qemu_img_path="" FIRST_BOOT=false SHARED_DISK_WARNING=""

    parse_args "$@"
    enter_script_dir
    require_commands jq curl unzip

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
    [[ "$DISPLAY_GPU" == "radeon9700" ]] && require_radeon "$qemu_bin_path"
    require_audiodev "$qemu_bin_path"

    refuse_if_running
    preflight_checks
    start_qemu
}

main "$@"
