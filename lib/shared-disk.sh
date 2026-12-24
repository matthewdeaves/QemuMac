#!/usr/bin/env bash
#
# Copying one file to or from the shared disk, from the host. The disk is
# mounted only when it is known to be free, and released however the script
# ends. Needs lib/common.sh and the scripts' folder as the working folder.
# The bytes are copied as they are on both systems (hcopy -r), so a file that
# comes back is the file that went in.

SHARED_PARTIAL=""

release_shared_linux() {
    ./mount-shared.sh -u || error "The shared disk is still mounted: run ./mount-shared.sh -u"
}

release_shared_macos() {
    humount >/dev/null 2>&1 || error "The shared disk is still mounted: run humount"
}

# A copy that did not finish.
remove_shared_partial() {
    [[ -z "$SHARED_PARTIAL" ]] || rm -f "$SHARED_PARTIAL"
    SHARED_PARTIAL=""
}

open_shared_disk() {
    local disk
    disk=$(shared_disk_path)
    arm_cleanup
    case "$(detect_os)" in
        linux)
            require_file "$disk" "Shared disk not found. Run a VM first to create it."
            # A disk the user has already mounted is used, and left mounted.
            if mountpoint -q "$SHARED_MOUNT_POINT" 2>/dev/null; then
                disk_loop_attached "$disk" \
                    || die "Something other than ${disk} is mounted at ${SHARED_MOUNT_POINT}. Run ./mount-shared.sh -u and retry."
                info "The shared disk is already mounted at ${SHARED_MOUNT_POINT}"
            else
                ./mount-shared.sh || die "Failed to mount the shared disk"
                CLEANUP_HOOKS+=(release_shared_linux)
            fi ;;
        macos)
            require_commands hmount hcopy hls humount
            require_file "$disk" "Shared disk not found. Run a VM first to create it."
            shared_disk_is_writable "$disk" \
                || die "The shared disk is not free. Shut down the VM using it, or run ./mount-shared.sh -u, and retry."
            hmount "$disk" >/dev/null 2>&1 \
                || die "Failed to mount the shared disk. Has it been erased as Mac OS Standard inside a VM?"
            CLEANUP_HOOKS+=(release_shared_macos) ;;
        *) die "Unsupported OS" ;;
    esac
}

# Release the disk if open_shared_disk mounted it.
close_shared_disk() {
    local hook
    for hook in ${CLEANUP_HOOKS[@]+"${CLEANUP_HOOKS[@]}"}; do
        case "$hook" in
            release_shared_linux)
                CLEANUP_HOOKS=()
                ./mount-shared.sh -u \
                    || die "The file was copied, but the shared disk is still mounted: run ./mount-shared.sh -u" ;;
            release_shared_macos)
                CLEANUP_HOOKS=()
                humount >/dev/null \
                    || die "The file was copied, but the shared disk is still mounted: run humount" ;;
        esac
    done
    CLEANUP_HOOKS=()
}

# A classic HFS name: no folders, at most 31 characters.
check_shared_name() {
    case "$1" in
        ""|.|..|*/*|*:*) die "'${1}' is not a file name on the shared disk" ;;
    esac
    [[ ${#1} -le 31 ]] || die "'${1}' is longer than the 31 characters Mac OS Standard allows. Rename it."
}

confirm_replace() {
    confirm "'${1}' is already on the shared disk and is different. Replace it?" no \
        || die "Left '${1}' on the shared disk as it was. Pass --yes to replace it."
}

# put_on_shared_disk <file> <name>. The file is only read.
put_on_shared_disk() {
    local file="$1" name="$2" same=false
    check_shared_name "$name"
    require_file "$file" "No such file"
    open_shared_disk

    if [[ "$(detect_os)" == "linux" ]]; then
        local dest="${SHARED_MOUNT_POINT}/${name}"
        if [[ -e "$dest" ]]; then
            if cmp -s "$file" "$dest"; then same=true; else confirm_replace "$name"; fi
        fi
        if [[ "$same" == false ]]; then
            # Copy under a short name, then rename, so that a full disk cannot
            # leave half a file under the real name.
            SHARED_PARTIAL="${SHARED_MOUNT_POINT}/.partial-$$"
            CLEANUP_HOOKS+=(remove_shared_partial)
            cp "$file" "$SHARED_PARTIAL" || die "Could not copy the file to the shared disk (is it full?)"
            mv -f "$SHARED_PARTIAL" "$dest" || die "Could not copy the file to the shared disk"
            SHARED_PARTIAL=""
        fi
    else
        if hls ":${name}" >/dev/null 2>&1; then
            make_temp "${TMPDIR:-/tmp}" -d
            if hcopy -r ":${name}" "${TEMP_PATH}/old" 2>/dev/null && cmp -s "$file" "${TEMP_PATH}/old"; then
                same=true
            else
                confirm_replace "$name"
            fi
        fi
        [[ "$same" == true ]] || hcopy -r "$file" ":${name}" || die "Failed to copy the file to the shared disk"
    fi

    close_shared_disk
    if [[ "$same" == true ]]; then
        success "'${name}' is already on the shared disk"
    else
        success "Copied to the shared disk: ${name}"
    fi
}

# get_from_shared_disk <name> <folder>. An existing file is never replaced.
get_from_shared_disk() {
    local name="$1" dest="${2}/${1}"
    check_shared_name "$name"
    open_shared_disk
    make_temp "$2" -d

    if [[ "$(detect_os)" == "linux" ]]; then
        require_file "${SHARED_MOUNT_POINT}/${name}" "Not on the shared disk"
        cp "${SHARED_MOUNT_POINT}/${name}" "${TEMP_PATH}/file" || die "Could not copy the file from the shared disk"
    else
        hcopy -r ":${name}" "${TEMP_PATH}/file" || die "Could not copy '${name}' from the shared disk"
    fi
    close_shared_disk

    if [[ -e "$dest" || -L "$dest" ]]; then
        cmp -s "${TEMP_PATH}/file" "$dest" \
            || die "${dest} already exists and is different, so it was left alone"
    else
        place_new_file "${TEMP_PATH}/file" "$dest" || die "Could not write ${dest}"
    fi
    success "Copied from the shared disk: ${dest}"
}
