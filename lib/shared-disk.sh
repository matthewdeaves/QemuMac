#!/usr/bin/env bash
#
# Copying one file to or from the shared disk, from the host. The disk is
# mounted only when it is known to be free, and released however the script
# ends. Needs lib/common.sh and the scripts' folder as the working folder.
# The bytes are copied as they are on both systems (hcopy -r), so a file that
# comes back is the file that went in.

SHARED_PARTIAL=""
HFS_PARTIAL=""
HFS_ERRORS=""
HFS_LOCKED=false
# Only --replace lets a copy replace a different file; --yes does not.
REPLACE=false

release_shared_linux() {
    QEMUMAC_LOCK_PARENT=$$ ./mount-shared.sh -u || error "The shared disk is still mounted: run $(mount_command) -u"
}

release_shared_macos() {
    hfs_release "$(shared_disk_path)" >/dev/null 2>&1 \
        || error "The shared disk is still open in hfsutils: run $(mount_command) -u"
}

# A copy that did not finish.
remove_shared_partial() {
    [[ -z "$SHARED_PARTIAL" ]] || rm -f "$SHARED_PARTIAL"
    SHARED_PARTIAL=""
}

remove_hfs_partial() {
    [[ -z "$HFS_PARTIAL" ]] || hdel "$HFS_PARTIAL" >/dev/null 2>&1 || true
    HFS_PARTIAL=""
}

# Why a mount failed: a new disk has no file system on it yet.
# mount_failure <disk> <what the tool said> <advice>
mount_failure() {
    if [[ -z "$(head -c 4096 "$1" | tr -d '\0')" ]]; then
        die "The shared disk is not formatted yet. Start a VM and initialise it there as Mac OS Standard."
    fi
    error "$2"
    die "Failed to mount the shared disk. $3"
}

require_shared_lock() {
    lock_disk "$1" || die "The shared disk is in use. ${LOCK_WHY}"
}

# The one way a disk is opened with hfsutils (macOS). Refuses when the disk is
# busy, and when hfsutils already has a volume open: releasing ours afterwards
# would leave the user's no longer current. Sets HFS_LOCKED for a disk that
# can only be read.
hfs_open() {
    local out
    require_commands hmount hpwd humount hls hcopy hdel hrename
    require_shared_lock "$1"
    shared_disk_is_writable "$1" \
        || die "The shared disk is not free. Shut down the VM using it, or run $(mount_command) -u, and retry."
    if hpwd >/dev/null 2>&1; then
        error "hfsutils already has a volume of yours open, which is left alone."
        die "Release it, then retry: humount"
    fi
    if ! out=$(hmount "$1" 2>&1); then
        HFS_ERRORS=$out
        return 1
    fi
    HFS_LOCKED=false
    [[ "$out" != *'" (locked)'* ]] || HFS_LOCKED=true
}

# Release this image and no other volume.
hfs_release() {
    local status=0
    hfs_listed "$1" || status=$?
    case $status in
        0) humount "$HFS_PATH" ;;
        1) return 0 ;;
        *) return 1 ;;
    esac
}

# A name on the disk as hfsutils has to be given it: it reads * ? [ ] { } and \
# as patterns.
hfs_name() {
    printf ':%s' "$(printf '%s' "$1" | LC_ALL=C sed 's/[]*?{}\\[]/\\&/g')"
}

# hfs_kind <name>: sets HFS_KIND to file, folder or none. hls exits 0 for a
# name that is not there, so only what it prints counts.
hfs_kind() {
    local out
    out=$(hls -1dF "$(hfs_name "$1")" 2>&1) || die "Could not read the shared disk: ${out}"
    case "$out" in
        :*:) HFS_KIND="folder" ;;
        :*) HFS_KIND="file" ;;
        *"no such file or directory"*) HFS_KIND="none" ;;
        *) die "Could not read the shared disk: ${out}" ;;
    esac
}

# "rw", "ro" or "unknown", from the system's table of mounts.
linux_mount_mode() {
    local table="${QEMUMAC_MOUNTS:-/proc/mounts}" point dir options mode=unknown
    point=$(CDPATH='' cd "$1" 2>/dev/null && pwd -P) || point=$1
    if [[ -r "$table" ]]; then
        while read -r _ dir _ options _; do
            [[ "$dir" == "$point" ]] || continue
            case ",${options}," in
                *,ro,*) mode=ro ;;
                *,rw,*) mode=rw ;;
                *) mode=unknown ;;
            esac
        done < "$table"
    fi
    echo "$mode"
}

READ_ONLY_HELP="Linux does this to a volume that was not cleanly unmounted, for example after a VM was stopped without shutting down. To repair it, start a VM, let Mac OS check the disk, and shut down from its menu."

open_shared_disk() {
    local disk
    disk=$(shared_disk_path)
    arm_cleanup
    require_shared_lock "$disk"
    case "$(detect_os)" in
        linux)
            require_file "$disk" "Shared disk not found. Run a VM first to create it."
            # A disk the user has already mounted is used, and left mounted.
            if mountpoint -q "$SHARED_MOUNT_POINT" 2>/dev/null; then
                require_mount_of "$disk"
                info "The shared disk is already mounted at ${SHARED_MOUNT_POINT}"
            else
                QEMUMAC_LOCK_PARENT=$$ ./mount-shared.sh || die "Failed to mount the shared disk"
                CLEANUP_HOOKS+=(release_shared_linux)
            fi ;;
        macos)
            require_file "$disk" "Shared disk not found. Run a VM first to create it."
            hfs_open "$disk" || mount_failure "$disk" "$HFS_ERRORS" "Is it a Mac OS Standard disk?"
            CLEANUP_HOOKS+=(release_shared_macos) ;;
        *) die "Unsupported OS" ;;
    esac
}

# 0 when the mount at SHARED_MOUNT_POINT is this disk, 1 when it is something
# else, 2 when that cannot be told.
mount_holds() {
    local table="${QEMUMAC_MOUNTS:-/proc/mounts}" sys="${QEMUMAC_SYSFS_BLOCK:-/sys/block}"
    local point source dir _rest mounted="" backing=""
    point=$(CDPATH='' cd "$SHARED_MOUNT_POINT" 2>/dev/null && pwd -P) || return 2
    [[ -r "$table" ]] || return 2
    while read -r source dir _rest; do
        [[ "$dir" != "$point" ]] || mounted=$source
    done < "$table"
    case "$mounted" in
        "") return 2 ;;
        /dev/loop*) ;;
        *) return 1 ;;
    esac
    { IFS= read -r backing < "${sys}/${mounted#/dev/}/loop/backing_file"; } 2>/dev/null \
        || [[ -n "$backing" ]] || return 2
    [[ "$backing" -ef "$1" ]]
}

# Stops unless what is mounted there is this disk.
require_mount_of() {
    local status=0
    mount_holds "$1" || status=$?
    case $status in
        0) return 0 ;;
        1) die "What is mounted at ${SHARED_MOUNT_POINT} is not ${1}, so it was left alone. Unmount it with: sudo umount $(shell_word "$SHARED_MOUNT_POINT")" ;;
        *) die "Cannot tell whether what is mounted at ${SHARED_MOUNT_POINT} is ${1}, so it was left alone. If it is, unmount it with: sudo umount $(shell_word "$SHARED_MOUNT_POINT")" ;;
    esac
}

# Release the disk if open_shared_disk mounted it.
close_shared_disk() {
    local hook release=""
    for hook in ${CLEANUP_HOOKS[@]+"${CLEANUP_HOOKS[@]}"}; do
        case "$hook" in release_shared_*) release=$hook ;; esac
    done
    CLEANUP_HOOKS=()
    case "$release" in
        release_shared_linux)
            QEMUMAC_LOCK_PARENT=$$ ./mount-shared.sh -u \
                || die "The file was copied, but the shared disk is still mounted: run $(mount_command) -u" ;;
        release_shared_macos)
            hfs_release "$(shared_disk_path)" >/dev/null \
                || die "The file was copied, but the shared disk is still open: run $(mount_command) -u" ;;
    esac
}

# A classic HFS name: no folders, at most 31 characters.
check_shared_name() {
    case "$1" in
        ""|.|..|*/*|*:*|*[[:cntrl:]]*) die "'${1}' is not a file name on the shared disk" ;;
    esac
    [[ ${#1} -le 31 ]] || die "'${1}' is longer than the 31 characters Mac OS Standard allows. Rename it."
}

confirm_replace() {
    [[ "$REPLACE" != true ]] || return 0
    [[ "$ASSUME_YES" != true ]] \
        && confirm "'${1}' is already on the shared disk and is different. Replace it?" no \
        || die "Left '${1}' on the shared disk as it was. Pass --replace to replace it."
}

refuse_folder() {
    die "'${1}' on the shared disk is a folder. Rename your file, or move the folder away inside a VM."
}

# Everything about the shared disk that can be known before a long download.
check_shared_disk_ready() {
    local disk
    disk=$(shared_disk_path)
    require_file "$disk" "Shared disk not found. Run a VM first to create it."
    [[ -n "$(head -c 4096 "$disk" | tr -d '\0')" ]] \
        || die "The shared disk is not formatted yet. Start a VM and initialise it there as Mac OS Standard."
    case "$(detect_os)" in
        linux)
            if mountpoint -q "$SHARED_MOUNT_POINT" 2>/dev/null; then
                require_mount_of "$disk"
                return 0
            fi ;;
        macos)
            require_commands hmount hpwd humount hls hcopy hdel hrename ;;
    esac
    shared_disk_is_writable "$disk" \
        || die "The shared disk is not free. Shut down the VM using it, or run $(mount_command) -u, and retry."
}

# put_on_shared_disk <file> <name>. The file is only read. The copy is made
# under another name and renamed, so that a full disk cannot leave half a file
# under the real name, or lose the one that was there.
put_on_shared_disk() {
    local file="$1" name="$2" same=false
    check_shared_name "$name"
    [[ ! -d "$file" ]] \
        || die "'${file}' is a folder, and only single files can be copied. Pack it into one first, for example: zip -r folder.zip $(shell_word "$name")"
    require_file "$file" "No such file"
    open_shared_disk

    if [[ "$(detect_os)" == "linux" ]]; then
        put_on_mounted_disk "$file" "$name"
    else
        put_with_hfsutils "$file" "$name"
    fi

    close_shared_disk
    if [[ "$same" == true ]]; then
        success "'${name}' is already on the shared disk"
    else
        success "Copied to the shared disk: ${name}"
    fi
}

# The two below set put_on_shared_disk's "same" when there is nothing to copy.
put_on_mounted_disk() {
    local file="$1" name="$2" dest="${SHARED_MOUNT_POINT}/${2}"
    [[ "$(linux_mount_mode "$SHARED_MOUNT_POINT")" != ro ]] \
        || die "The shared disk is mounted read-only, so nothing was copied. ${READ_ONLY_HELP}"
    [[ ! -d "$dest" ]] || refuse_folder "$name"
    if [[ -e "$dest" ]]; then
        if cmp -s "$file" "$dest"; then
            same=true
            return 0
        fi
        confirm_replace "$name"
    fi
    SHARED_PARTIAL="${SHARED_MOUNT_POINT}/.partial-$$"
    CLEANUP_HOOKS+=(remove_shared_partial)
    cp "$file" "$SHARED_PARTIAL" || die "Could not copy the file to the shared disk (is it full?)"
    mv -f "$SHARED_PARTIAL" "$dest" || die "Could not copy the file to the shared disk"
    SHARED_PARTIAL=""
}

put_with_hfsutils() {
    local file="$1" name="$2"
    [[ "$HFS_LOCKED" != true ]] \
        || die "The shared disk can only be read (is the file write-protected?), so nothing was copied."
    hfs_kind "$name"
    [[ "$HFS_KIND" != folder ]] || refuse_folder "$name"
    if [[ "$HFS_KIND" == file ]]; then
        make_temp "${TMPDIR:-/tmp}" -d
        hcopy -r "$(hfs_name "$name")" "${TEMP_PATH}/old" \
            || die "Could not read '${name}' on the shared disk, so it was left alone"
        if cmp -s "$file" "${TEMP_PATH}/old"; then
            same=true
            return 0
        fi
        confirm_replace "$name"
    fi
    HFS_PARTIAL=":.partial-$$"
    CLEANUP_HOOKS+=(remove_hfs_partial)
    hcopy -r "$file" "$HFS_PARTIAL" || die "Could not copy the file to the shared disk (is it full?)"
    # From here the new copy is kept whatever happens.
    local partial=$HFS_PARTIAL
    HFS_PARTIAL=""
    [[ "$HFS_KIND" == none ]] || hdel "$(hfs_name "$name")" \
        || die "Could not replace '${name}'. The new copy is on the shared disk as ${partial#:}"
    hrename "$partial" ":${name}" \
        || die "Could not rename the new copy: it is on the shared disk as ${partial#:}"
}

refuse_get_folder() {
    die "'${1}' on the shared disk is a folder, and --get copies one file. Start a VM, pack the folder into one file there, then --get that."
}

not_on_shared_disk() {
    die "Not on the shared disk: ${1}. See what is there with: $(mount_command) --list"
}

# get_from_shared_disk <name> <folder>. An existing file is never replaced.
get_from_shared_disk() {
    local name="$1" dest="${2}/${1}"
    check_shared_name "$name"
    open_shared_disk
    make_temp "$2" -d

    if [[ "$(detect_os)" == "linux" ]]; then
        [[ ! -d "${SHARED_MOUNT_POINT}/${name}" ]] || refuse_get_folder "$name"
        [[ -f "${SHARED_MOUNT_POINT}/${name}" ]] || not_on_shared_disk "$name"
        cp "${SHARED_MOUNT_POINT}/${name}" "${TEMP_PATH}/file" || die "Could not copy the file from the shared disk"
    else
        hfs_kind "$name"
        [[ "$HFS_KIND" != none ]] || not_on_shared_disk "$name"
        [[ "$HFS_KIND" != folder ]] || refuse_get_folder "$name"
        hcopy -r "$(hfs_name "$name")" "${TEMP_PATH}/file" || die "Could not copy '${name}' from the shared disk"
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
