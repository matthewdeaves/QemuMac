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
# This can be changed to any path you prefer (e.g., "~/qemu-shared").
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
    echo "  -y, --yes      With --put: replace a different file of the same name"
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
        echo "  hcopy file :     - Copy file to disk"
        echo "  hcopy :file .    - Copy file from disk"
        echo "  humount          - Release the disk"
    else
        echo "Mounts the shared disk used by all QemuMac VMs at: $MOUNT_POINT"
    fi
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -y|--yes) ASSUME_YES=true; shift; continue ;;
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
    die "Shut down any running VM (or run ./mount-shared.sh -u) first."
}

# Why a mount failed: a new disk has no file system on it yet.
mount_failure() {
    if [[ -z "$(head -c 4096 "$SHARED_DISK" | tr -d '\0')" ]]; then
        die "The shared disk is not formatted yet. Start a VM and initialise it there as Mac OS Standard."
    fi
    error "$1"
    die "Failed to mount the shared disk. $2"
}

# ============================================================================
# Linux mount/unmount functions (uses loop mount)
# ============================================================================

mount_shared_linux() {
    require_file "$SHARED_DISK" "Shared disk not found. Run a VM first to create it."
    if mountpoint -q "$MOUNT_POINT" 2>/dev/null; then
        error "Shared disk already mounted at: $MOUNT_POINT"
        die "To unmount, run: ${C_BLUE}./mount-shared.sh -u${C_RESET}"
    fi
    assert_disk_free

    ensure_directory "$MOUNT_POINT"

    info "Mounting shared disk: $SHARED_DISK"
    local uid gid
    uid=$(id -u)
    gid=$(id -g)
    local errors
    if errors=$(sudo mount -t hfsplus -o "loop,rw,uid=${uid},gid=${gid}" "$SHARED_DISK" "$MOUNT_POINT" 2>&1); then
        info "Mounted as HFS+ (read-write)"
    elif errors=$(sudo mount -t hfs -o "loop,rw,uid=${uid},gid=${gid}" "$SHARED_DISK" "$MOUNT_POINT" 2>&1); then
        info "Mounted as HFS (read-write)"
    else
        rmdir "$MOUNT_POINT" 2>/dev/null || true
        mount_failure "$errors" "HFS support may be missing: sudo apt install hfsprogs"
    fi

    success "Shared disk mounted at: $MOUNT_POINT"
    info "This disk is accessible from all your Mac VMs"
}

unmount_shared_linux() {
    if ! mountpoint -q "$MOUNT_POINT" 2>/dev/null; then
        info "Shared disk not currently mounted"
        exit 0
    fi

    info "Unmounting shared disk"
    sudo umount "$MOUNT_POINT" || die "Failed to unmount shared disk"
    rmdir "$MOUNT_POINT" 2>/dev/null || true

    success "Shared disk unmounted"
}

list_shared_linux() {
    if ! mountpoint -q "$MOUNT_POINT" 2>/dev/null; then
        die "Shared disk not mounted. Run ./mount-shared.sh first."
    fi

    ls -la "$MOUNT_POINT"
}

# ============================================================================
# macOS mount/unmount functions (uses hfsutils)
# ============================================================================

mount_shared_macos() {
    require_file "$SHARED_DISK" "Shared disk not found. Run a VM first to create it."
    require_commands hmount
    # hpwd succeeds when hfsutils has a volume, even an empty one.
    require_commands hpwd
    if hpwd >/dev/null 2>&1; then
        error "An HFS volume is already mounted via hfsutils"
        die "To release it, run: ${C_BLUE}./mount-shared.sh -u${C_RESET}"
    fi
    assert_disk_free

    info "Mounting shared disk with hfsutils: $SHARED_DISK"
    local errors
    if errors=$(hmount "$SHARED_DISK" 2>&1); then
        success "Shared disk mounted via hfsutils"
        echo ""
        info "Use hfsutils commands to access files:"
        echo "  ${C_BLUE}hls${C_RESET}              - List files on the disk"
        echo "  ${C_BLUE}hcopy file :${C_RESET}     - Copy file TO the disk"
        echo "  ${C_BLUE}hcopy :file .${C_RESET}    - Copy file FROM the disk"
        echo "  ${C_BLUE}humount${C_RESET}          - Release the disk when done"
    else
        mount_failure "$errors" "Check hfsutils: brew install hfsutils"
    fi
}

unmount_shared_macos() {
    require_commands humount hpwd

    if ! hpwd >/dev/null 2>&1; then
        info "No HFS volume currently mounted via hfsutils"
        exit 0
    fi

    info "Releasing shared disk"
    humount || die "Failed to release shared disk"

    success "Shared disk released"
}

list_shared_macos() {
    require_commands hls hpwd

    if ! hpwd >/dev/null 2>&1; then
        die "No HFS volume mounted. Run ./mount-shared.sh first."
    fi

    hls -la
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
