#!/usr/bin/env bash
#
# QemuMac Shared Disk Mounter - Simple script to mount the shared disk
#

set -euo pipefail

# Load common library
source "$(dirname "$0")/lib/common.sh"
source "$(dirname "$0")/lib/shared-disk.sh"

# Where --put and --get paths are relative to.
CALLER_DIR=$PWD
FILE_ARG=""

enter_script_dir

# SHARED_DISK can be overridden to match a VM config that sets its own
# per-VM shared disk, e.g. SHARED_DISK=vms/foo/shared.img ./mount-shared.sh
SHARED_DISK=$(shared_disk_path)

# The directory on the host system where the shared disk will be mounted.
# Set QEMUMAC_MOUNT_POINT to use another.
MOUNT_POINT="$SHARED_MOUNT_POINT"
OPERATION="mount"
HOST_OS=""

# Detect OS once
HOST_OS=$(detect_os)

usage() {
    echo "Usage: $0 [option]"
    echo "  (no option)    Mount the shared disk"
    echo "  --put <file>   Copy a file of yours onto the shared disk, then release it"
    echo "  --get <name>   Copy a file from the shared disk into the current folder"
    echo "  -u, --unmount  Unmount/release the shared disk"
    echo "  -l, --list     List files on the shared disk"
    echo "  --replace      With --put: replace a different file of the same name"
    echo "  -y, --yes      Answer yes to prompts (never replaces a file)"
    echo "  -h, --help     Show this help message"
    echo ""
    echo "Set SHARED_DISK to target a per-VM shared disk instead of the default:"
    echo "  SHARED_DISK=vms/my-vm/shared.img $0"
    echo ""
    echo "Mounting is refused while a VM has the disk open - concurrent writes"
    echo "from the host and the guest would corrupt the HFS volume."
    echo ""
    if [[ "$HOST_OS" == "macos" ]]; then
        echo "On macOS, uses hfsutils (hmount/humount) to access the HFS disk."
        echo "Files are accessed via hfsutils commands, not a mount point."
        echo ""
        echo "After mounting, use hfsutils commands to interact with the disk:"
        echo "  hls              - List files"
        echo "  hcopy -r file :  - Copy file to disk"
        echo "  hcopy -r :file . - Copy file from disk"
        echo "  $0 -u - Release the disk"
    else
        echo "Mounts the shared disk used by all QemuMac VMs at: $MOUNT_POINT"
    fi
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -y|--yes) ASSUME_YES=true; shift; continue ;;
        --replace) REPLACE=true; shift; continue ;;
        -h|--help) usage; exit 0 ;;
        -u|--unmount|-l|--list|--put|--get) ;;
        *) die "Unknown option: $1 (see --help)" ;;
    esac
    [[ "$OPERATION" == "mount" ]] || die "Give one option at most (see --help)"
    case "$1" in
        -u|--unmount) OPERATION="unmount"; shift ;;
        -l|--list) OPERATION="list"; shift ;;
        *)
            [[ $# -ge 2 && -n "$2" ]] || die "$1 needs a value (see --help)"
            OPERATION="${1#--}"; FILE_ARG="$2"; shift 2 ;;
    esac
done

# ============================================================================
# Concurrency guard
# ============================================================================

# Refuse to mount a disk a VM already has open. HFS has no shared-write
# support: the guest caches volume metadata and the host writing underneath
# it corrupts the catalog. run-mac.sh applies the same check in reverse.
assert_disk_free() {
    shared_disk_is_writable "$SHARED_DISK" && return 0

    error "The shared disk is in use, or cannot be checked: ${C_BLUE}${SHARED_DISK}${C_RESET}"
    error "Mounting it now could corrupt the HFS volume."
    die "Shut down any running VM first. If you mounted it yourself: $(mount_command) -u"
}

# ============================================================================
# Linux mount/unmount functions (uses loop mount)
# ============================================================================

mount_shared_linux() {
    require_file "$SHARED_DISK" "Shared disk not found. Run a VM first to create it."
    if mountpoint -q "$MOUNT_POINT" 2>/dev/null; then
        error "Shared disk already mounted at: $MOUNT_POINT"
        die "To unmount, run: $(mount_command) -u"
    fi
    # Refuse a busy disk before asking for a password, and look again after
    # it: the prompt may have waited a long time.
    require_shared_lock "$SHARED_DISK"
    assert_disk_free
    sudo -v || die "Mounting needs sudo"
    ensure_directory "$MOUNT_POINT"
    assert_disk_free

    info "Mounting shared disk: $SHARED_DISK"
    local uid gid
    uid=$(id -u)
    gid=$(id -g)
    local errors type
    if errors=$(sudo mount -t hfsplus -o "loop,rw,uid=${uid},gid=${gid}" "$SHARED_DISK" "$MOUNT_POINT" 2>&1); then
        type="HFS+"
    elif errors=$(sudo mount -t hfs -o "loop,rw,uid=${uid},gid=${gid}" "$SHARED_DISK" "$MOUNT_POINT" 2>&1); then
        type="HFS"
    else
        rmdir "$MOUNT_POINT" 2>/dev/null || true
        [[ "$errors" != *"unknown filesystem type"* ]] \
            || errors+=$'\n'"This kernel has no HFS support. On Ubuntu, add it with:"$'\n'"  sudo apt install linux-modules-extra-$(uname -r)"
        mount_failure "$SHARED_DISK" "$errors" "The message above says why."
    fi

    # Linux mounts an unclean volume read-only however it was asked.
    case "$(linux_mount_mode "$MOUNT_POINT")" in
        rw) info "Mounted as ${type} (read-write)" ;;
        ro) error "Mounted as ${type}, READ-ONLY. ${READ_ONLY_HELP}" ;;
        *) info "Mounted as ${type} (could not check whether it can be written to)" ;;
    esac
    success "Shared disk mounted at: $MOUNT_POINT"
    info "Release it before starting a VM, or the VM runs without it: $(mount_command) -u"
}

unmount_shared_linux() {
    if ! mountpoint -q "$MOUNT_POINT" 2>/dev/null; then
        info "Shared disk not currently mounted"
        exit 0
    fi
    require_mount_of "$SHARED_DISK"

    # Not while another script is copying to or from it.
    require_shared_lock "$SHARED_DISK"
    info "Unmounting shared disk"
    sudo umount "$MOUNT_POINT" \
        || die "The shared disk is still mounted. Close any window, terminal or program using ${MOUNT_POINT} (cd out of it), then run again: $(mount_command) -u"
    rmdir "$MOUNT_POINT" 2>/dev/null || true

    success "Shared disk unmounted"
}

# A disk that is not mounted is opened for the listing and released again.
list_shared_linux() {
    open_shared_disk
    ls -la "$MOUNT_POINT"
    close_shared_disk
}

# ============================================================================
# macOS mount/unmount functions (uses hfsutils)
# ============================================================================

mount_shared_macos() {
    require_file "$SHARED_DISK" "Shared disk not found. Run a VM first to create it."
    info "Opening shared disk with hfsutils: $SHARED_DISK"
    hfs_open "$SHARED_DISK" || mount_failure "$SHARED_DISK" "$HFS_ERRORS" "Is it a Mac OS Standard disk?"

    success "Shared disk mounted via hfsutils"
    [[ "$HFS_LOCKED" != true ]] \
        || error "It can only be read (is the file write-protected?)."
    echo ""
    info "Use hfsutils commands to access files:"
    echo "  ${C_BLUE}hls${C_RESET}              - List files on the disk"
    echo "  ${C_BLUE}hcopy -r file :${C_RESET}  - Copy file TO the disk"
    echo "  ${C_BLUE}hcopy -r :file .${C_RESET} - Copy file FROM the disk"
    echo "  ${C_BLUE}$(mount_command) -u${C_RESET} - Release the disk when done"
}

unmount_shared_macos() {
    require_commands humount

    if ! hfs_listed "$SHARED_DISK"; then
        [[ ! -e "${HOME}/.hcwd" ]] || info "Other hfsutils volumes are left as they are."
        info "The shared disk is not open in hfsutils"
        exit 0
    fi

    require_shared_lock "$SHARED_DISK"
    info "Releasing shared disk"
    humount "$HFS_PATH" \
        || die "Could not release the shared disk. Try again, or run humount yourself."

    success "Shared disk released"
}

list_shared_macos() {
    require_commands hls

    if hfs_listed "$SHARED_DISK" && [[ "$HFS_IS_CURRENT" == true ]]; then
        hls -la
        return
    fi
    open_shared_disk
    hls -la
    close_shared_disk
}

# ============================================================================
# Main mount/unmount dispatcher
# ============================================================================

mount_shared() {
    case "$HOST_OS" in
        macos) mount_shared_macos ;;
        linux) mount_shared_linux ;;
        *) die "Unsupported OS: $HOST_OS" ;;
    esac
}

unmount_shared() {
    case "$HOST_OS" in
        macos) unmount_shared_macos ;;
        linux) unmount_shared_linux ;;
        *) die "Unsupported OS: $HOST_OS" ;;
    esac
}

list_shared() {
    case "$HOST_OS" in
        macos) list_shared_macos ;;
        linux) list_shared_linux ;;
        *) die "Unsupported OS: $HOST_OS" ;;
    esac
}

# Main execution
case "$OPERATION" in
    mount) mount_shared ;;
    unmount) unmount_shared ;;
    list) list_shared ;;
    put)
        [[ "$FILE_ARG" == /* ]] || FILE_ARG="${CALLER_DIR}/${FILE_ARG}"
        put_on_shared_disk "$FILE_ARG" "$(basename "$FILE_ARG")" ;;
    get) get_from_shared_disk "$FILE_ARG" "$CALLER_DIR" ;;
esac
