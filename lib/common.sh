#!/usr/bin/env bash
#
# QemuMac Common Library - Shared utilities for all QemuMac scripts
#

# Configuration constants. Consumed by the scripts that source this library,
# which shellcheck analyses separately - hence the directive.
# shellcheck disable=SC2034
SHARED_MOUNT_POINT="${QEMUMAC_MOUNT_POINT:-/tmp/qemu-shared}"
# shellcheck disable=SC2034
DEFAULT_SHARED_DISK="shared/shared-disk.img"
SOFTWARE_DATABASE="iso/software-database.json"
CUSTOM_SOFTWARE_DATABASE="iso/custom-software.json"
M68K_ROM="roms/800.ROM"
LOCAL_QEMU_DIR="qemu-install"     # install-deps.sh "local" source builds

# shellcheck source=lib/disk-lock.sh
source "$(dirname "${BASH_SOURCE[0]}")/disk-lock.sh"

# Color constants for consistent output (gracefully handle missing terminal)
# No colour codes in a redirected stdout or stderr.
if [[ -t 1 && -t 2 && -n "${TERM:-}" ]]; then
    C_RED=$(tput setaf 1 2>/dev/null || echo "")
    C_GREEN=$(tput setaf 2 2>/dev/null || echo "")
    C_YELLOW=$(tput setaf 3 2>/dev/null || echo "")
    C_BLUE=$(tput setaf 4 2>/dev/null || echo "")
    C_RESET=$(tput sgr0 2>/dev/null || echo "")
else
    C_RED=""
    C_GREEN=""
    C_YELLOW=""
    C_BLUE=""
    C_RESET=""
fi

# Helper functions for colored output
info() { echo -e "${C_YELLOW}Info: ${1}${C_RESET}" >&2; }
success() { echo -e "${C_GREEN}Success: ${1}${C_RESET}" >&2; }
error() { echo -e "${C_RED}Error: ${1}${C_RESET}" >&2; }
header() { echo -e "\n${C_BLUE}--- ${1} ---${C_RESET}" >&2; }

# Utility function for consistent error handling
die() {
    error "$1"
    exit "${2:-1}"
}

# Compute an MD5 digest. Linux/coreutils has md5sum, BSD/macOS has md5.
# Recent macOS ships both; older macOS ships only md5.
compute_md5() {
    if command_exists md5sum; then
        md5sum "$1" | awk '{print $1}'
    elif command_exists md5; then
        md5 -q "$1"
    else
        return 1
    fi
}

# Temporary files and mounts are removed however the script ends.
CLEANUP_PATHS=()
CLEANUP_HOOKS=()

run_cleanup() {
    local item
    # Hooks first: an unmount has to happen before anything is removed. Newest
    # first, so a half-copied file goes before its disk is released.
    local i
    for ((i = ${#CLEANUP_HOOKS[@]} - 1; i >= 0; i--)); do "${CLEANUP_HOOKS[$i]}"; done
    CLEANUP_HOOKS=()
    for item in ${CLEANUP_PATHS[@]+"${CLEANUP_PATHS[@]}"}; do rm -rf "$item"; done
    CLEANUP_PATHS=()
}

arm_cleanup() {
    trap run_cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    trap 'exit 129' HUP
}

# make_temp <dir> [-d]: sets TEMP_PATH. Not for use in $( ), which would
# lose the registration.
make_temp() {
    arm_cleanup
    TEMP_PATH=$(mktemp ${2:-} "${1}/.qemumac.XXXXXX") \
        || die "Could not create a temporary file in ${1}"
    CLEANUP_PATHS+=("$TEMP_PATH")
}

# Move $1 to $2 only if nothing is there, so nothing is ever overwritten. Both
# must be on one filesystem. Not every filesystem has hard links.
place_new_file() {
    [[ ! -e "$2" && ! -L "$2" ]] || return 1
    if ln "$1" "$2" 2>/dev/null; then
        rm -f "$1"
        return 0
    fi
    [[ ! -e "$2" && ! -L "$2" ]] || return 1
    mv -n "$1" "$2" 2>/dev/null
    [[ ! -e "$1" ]]
}

absolute_path() {
    case "$1" in
        /*) printf '%s\n' "$1" ;;
        *) printf '%s\n' "$PWD/$1" ;;
    esac
}

# Work from the scripts' own folder, so that the relative paths in configs mean
# the same wherever a script is run from. Paths the user gave in the
# environment are made absolute first.
enter_script_dir() {
    [[ -z "${SHARED_DISK:-}" ]] || SHARED_DISK=$(absolute_path "$SHARED_DISK")
    [[ -z "${QEMUMAC_QEMU_INSTALL_DIR:-}" ]] \
        || QEMUMAC_QEMU_INSTALL_DIR=$(absolute_path "$QEMUMAC_QEMU_INSTALL_DIR")
    CDPATH='' cd "$(dirname "$0")" || die "Cannot open the folder of $0"
}

# download_to <url> <md5> <file>: download and verify, or die.
download_to() {
    local url="$1" md5="$2" file="$3" actual=""
    [[ "$md5" == "null" ]] && md5=""

    if [[ -n "$md5" ]] && ! compute_md5 /dev/null >/dev/null; then
        die "Cannot verify the download: neither md5sum nor md5 is installed"
    fi

    info "Downloading from: ${url}"
    # --retry covers transient failures (timeouts and 5xx). archive.org
    # intermittently answers 500 under load.
    curl --fail -L --progress-bar --retry 3 --retry-delay 2 -o "$file" "$url" \
        || die "Download failed: ${url}"

    if [[ -n "$md5" ]]; then
        info "Verifying checksum..."
        actual=$(compute_md5 "$file") || die "Could not compute the checksum of the download"
        [[ "$actual" == "$md5" ]] || die "Checksum mismatch! Expected ${md5}, got ${actual}"
        success "Checksum verified."
    else
        # Say so rather than skipping quietly. Printing the digest lets the
        # user contribute one back.
        error "No checksum in the database for this item - integrity NOT verified"
        if actual=$(compute_md5 "$file"); then
            info "Computed md5: ${actual}"
        fi
    fi
}

# Download a file to its final place, unpacking a zip. The destination only
# ever appears complete: the work happens beside it and ends with a rename.
download_and_place_file() {
    local url="$1" md5="$2" dest_path="$3" filename="$4"
    local dest_dir download extract

    dest_dir=$(dirname "$dest_path")
    ensure_directory "$dest_dir"

    if file_exists "$dest_path"; then
        check_existing_file "$url" "$md5" "$dest_path"
        return 0
    fi

    make_temp "$dest_dir"
    download=$TEMP_PATH

    download_to "$url" "$md5" "$download"

    if [[ "$url" == *.zip ]]; then
        info "Extracting zip archive..."
        require_commands unzip
        make_temp "$dest_dir" -d
        extract=$TEMP_PATH
        unzip -q "$download" -d "$extract" || die "Failed to extract zip file"

        # The archive must actually contain the file the database names.
        # Otherwise the caller would be told a file that does not exist was
        # delivered.
        if [[ ! -f "${extract}/${filename}" ]]; then
            error "Archive does not contain '${filename}'. It holds:"
            (cd "$extract" && find . -type f | sed 's|^\./|  |') >&2
            die "Cannot install $(basename "$dest_path") - fix 'filename' in the software database"
        fi
        place_new_file "${extract}/${filename}" "$dest_path" || die "Failed to install $(basename "$dest_path")"
        rm -rf "$extract"
    else
        place_new_file "$download" "$dest_path" || die "Failed to install $(basename "$dest_path")"
    fi
    rm -f "$download"

    success "File ready: $dest_path"
}

# A file that is already there is checked when the database's checksum is of
# the file itself (not of a zip around it). It is never deleted here.
check_existing_file() {
    local url="$1" md5="$2" path="$3" actual
    if [[ -z "$md5" || "$md5" == "null" || "$url" == *.zip ]]; then
        info "${path} is already there (not verified: the database has no checksum of this file)"
        return 0
    fi
    info "Checking the existing ${path}..."
    actual=$(compute_md5 "$path") \
        || die "Cannot verify ${path}: neither md5sum nor md5 is installed"
    [[ "$actual" == "$md5" ]] \
        || die "${path} does not match the database checksum. Delete it to download it again."
    success "${path} is already there and its checksum matches"
}

# Resolve final download path based on item type and metadata
resolve_download_path() {
    local item_type="$1" selected_key="$2" filename="$3" nice_filename="$4"
    
    local dest_path
    case "$item_type" in
        "rom")
            # Special case for main Quadra 800 ROM
            if [[ "$selected_key" == "quadra800" ]]; then
                dest_path="$M68K_ROM"
            else
                dest_path="roms/${filename}"
            fi
            ;;
        "cd"|*)
            dest_path="iso/${nice_filename}"
            ;;
    esac
    
    echo "$dest_path"
}

# File validation functions
require_file() {
    local file="$1"
    local msg="${2:-File not found}"
    [[ -f "$file" ]] || die "${msg} (${file})"
}

file_exists() {
    [[ -f "$1" ]]
}

dir_exists() {
    [[ -d "$1" ]]
}

# Additional utility functions

command_exists() {
    command -v "$1" &>/dev/null
}

executable_exists() {
    [[ -x "$1" ]]
}

require_commands() {
    local cmd missing=""
    for cmd in "$@"; do
        command_exists "$cmd" || missing+=" ${cmd}"
    done
    [[ -z "$missing" ]] || die "Not installed:${missing}. Run ./install-deps.sh"
}

# QEMU version handling
#
# The floor below is what every feature QemuMac passes on the command line is
# guaranteed by: q800 audiodev and Cocoa zoom-to-fit both landed in QEMU 8.2.
# Ubuntu 24.04 LTS ships 8.2.2, which is the oldest QEMU anyone is likely to
# have without building one, so nothing is gained by supporting less.
QEMU_MIN_VERSION="8.2"

# ATI Radeon 9700 PRO (DISPLAY_GPU="radeon9700")
#
# Not in upstream QEMU: it lives on one branch of a QEMU fork, kept rebased
# onto QEMU releases, which install-deps.sh can build. Mac OS X's own ATI
# drivers run it, giving Quartz Extreme, Core Image and OpenGL. Its 3D engine
# is translated to Metal, so 3D needs a macOS host; elsewhere it only scans out.
RADEON_QEMU_GIT_URL="https://github.com/matthewdeaves/qemu.git"
# The commit of the fork that is built. Change this line to move on.
RADEON_QEMU_PIN="d02ad6fcd318218202e9e833d566d95665abcee5"
# Set RADEON_QEMU_BRANCH (radeon-9700) to build the tip of a branch instead.
RADEON_QEMU_BRANCH="${RADEON_QEMU_BRANCH:-}"
RADEON_DEVICE="ati-radeon-9700"
RADEON_FIRMWARE_DIR="roms/radeon"
RADEON_VRAM_MB=128

# True when this QEMU can use the audio backend. If it will not say, assume so.
qemu_has_audiodev() {
    local list
    list=$("$1" -audiodev help 2>&1 || true)
    case "$list" in
        *"Available audio"*) grep -qx "$2" <<<"$list" ;;
        *) return 0 ;;
    esac
}

# True when version $1 is at least version $2.
version_at_least() {
    [[ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" == "$2" ]]
}

# Version number of a QEMU binary, e.g. "8.2.2". Empty if it cannot be read.
# `sed -n ...p` rather than a bare substitution: an unrecognised version banner
# must yield nothing, not the whole unmatched line, or callers would compare a
# sentence against a version number.
qemu_version() {
    "$1" --version 2>/dev/null | head -n1 | sed -nE 's/.*version ([0-9][0-9.]*).*/\1/p'
}

# True when this QEMU binary has the Radeon device. The probe output is
# captured before grepping, so pipefail cannot turn its exit status into
# the answer.
qemu_has_radeon() {
    local devices
    devices=$("$1" -device help 2>&1 || true)
    grep -qF "\"${RADEON_DEVICE}\"" <<<"$devices"
}

# True when this QEMU has the Screamer, the PowerMac sound chip. Upstream QEMU
# has no PowerMac sound; the Radeon build carries it. `-device screamer,help`
# lists its properties even though it cannot be added by hand.
qemu_has_screamer() {
    local props
    props=$("$1" -device screamer,help 2>&1 || true)
    grep -q "audiodev=" <<<"$props"
}

detect_os() {
    if [[ "$OSTYPE" == "darwin"* ]]; then
        echo "macos"
    elif [[ "$(uname -s)" == "Linux" ]]; then
        echo "linux"
    else
        echo "unsupported"
    fi
}

ensure_directory() {
    local dir="$1"
    local msg="${2:-Creating directory: $dir}"
    
    if ! dir_exists "$dir"; then
        info "$msg"
        mkdir -p "$dir" || die "Failed to create directory: $dir"
    fi
}

# Shared disk helpers
#
# The shared disk is a single raw HFS image that every VM mounts. Nothing
# arbitrates access, so two writers - two VMs, or a VM and the host - will
# corrupt the volume. Every entry point checks disk_in_use() first.

# Path to the shared disk: SHARED_DISK if set.
shared_disk_path() {
    echo "${SHARED_DISK:-$DEFAULT_SHARED_DISK}"
}

# A word as it has to be typed, for the commands the scripts print.
shell_word() {
    case "$1" in
        ""|*[!A-Za-z0-9_./-]*) printf "'%s'" "$(printf '%s' "$1" | LC_ALL=C sed "s/'/'\\\\''/g")" ;;
        *) printf '%s' "$1" ;;
    esac
}

# mount-shared.sh, for the shared disk in use now.
mount_command() {
    local disk
    disk=$(shared_disk_path)
    [[ "$disk" == "$DEFAULT_SHARED_DISK" ]] || printf 'SHARED_DISK=%s ' "$(shell_word "$disk")"
    printf './mount-shared.sh'
}

# Is a disk image in use: open in a process (usually a VM), or attached or
# mounted on the host?
#   0 - in use
#   1 - free
#   2 - cannot tell
# 2 must never be treated as free; DISK_UNKNOWN_WHY then says what to do.
DISK_UNKNOWN_WHY=""
disk_in_use() {
    local disk="$1" open host
    DISK_UNKNOWN_WHY="Install lsof, then retry."

    file_exists "$disk" || return 1

    disk_open_by_process "$disk"
    open=$?
    disk_held_by_host "$disk"
    host=$?

    [[ $open -eq 0 || $host -eq 0 ]] && return 0
    [[ $open -eq 2 || $host -eq 2 ]] && return 2
    return 1
}

# lsof ships with macOS; on Linux either tool may be absent. Both exit 1 for
# "nobody has it" and for errors, so an error message means "cannot tell".
# Without root they only see your own processes.
disk_open_by_process() {
    local errors status
    if command_exists lsof; then
        errors=$(lsof -w -- "$1" 2>&1 >/dev/null)
        status=$?
    elif command_exists fuser; then
        errors=$(fuser "$1" 2>&1 >/dev/null)
        status=$?
        [[ $status -eq 0 ]] && return 0
    else
        return 2
    fi
    [[ $status -eq 0 ]] && return 0
    [[ $status -eq 1 && -z "$errors" ]] && return 1
    return 2
}

# A host mount does not show up in lsof: the kernel (Linux loop device) or
# the disk image service (macOS) holds the file.
disk_held_by_host() {
    case "$(detect_os)" in
        linux) disk_loop_attached "$1" ;;
        macos) disk_attached_macos "$1" ;;
        *) return 2 ;;
    esac
}

disk_loop_attached() {
    local sys="${QEMUMAC_SYSFS_BLOCK:-/sys/block}" entry backing
    [[ -d "$sys" ]] || return 2
    for entry in "$sys"/loop*/loop/backing_file; do
        [[ -e "$entry" ]] || continue
        backing=""
        IFS= read -r backing < "$entry" || [[ -n "$backing" ]] || return 2
        [[ "$backing" -ef "$1" ]] && return 0
    done
    return 1
}

# hfsutils (hmount) keeps no file open. It lists the volumes it has open in
# ~/.hcwd: the number of the current one, then a line for each, with
# "name<tab>date<tab>path<tab>partition<tab>folder".
# Returns 0 when the image is listed (HFS_PATH is the path as listed, and
# HFS_IS_CURRENT says whether hfsutils commands act on it now), 1 when it is
# not, and 2 when the file is not in that form.
HFS_PATH=""
HFS_IS_CURRENT=false
hfs_listed() {
    local list="${HOME}/.hcwd" tab=$'\t' line volume current="" i=0 status=1
    HFS_PATH="" HFS_IS_CURRENT=false
    [[ -e "$list" ]] || return 1
    [[ -f "$list" && -r "$list" ]] || return 2
    volume="^[^${tab}]*${tab}-?[0-9]+${tab}([^${tab}]+)${tab}[0-9]+${tab}[^${tab}]*\$"
    while IFS= read -r line || [[ -n "$line" ]]; do
        if [[ -z "$current" ]]; then
            [[ "$line" =~ ^-?[0-9]+$ ]] || return 2
            current=$line
            continue
        fi
        [[ "$line" =~ $volume ]] || return 2
        if [[ "${BASH_REMATCH[1]}" -ef "$1" ]]; then
            HFS_PATH=${BASH_REMATCH[1]}
            [[ "$i" != "$current" ]] || HFS_IS_CURRENT=true
            status=0
        fi
        i=$((i + 1))
    done < "$list"
    return $status
}

disk_attached_macos() {
    local info line listed=0
    hfs_listed "$1" || listed=$?
    [[ $listed -ne 0 ]] || return 0
    command_exists hdiutil || return 2
    info=$(hdiutil info 2>/dev/null) || return 2
    while IFS= read -r line; do
        case "$line" in
            image-path*) [[ "${line#*: }" -ef "$1" ]] && return 0 ;;
        esac
    done <<< "$info"
    if [[ $listed -eq 2 ]]; then
        DISK_UNKNOWN_WHY="${HOME}/.hcwd is not as hfsutils writes it. Move it away with: mv ~/.hcwd ~/.hcwd.old"
        return 2
    fi
    return 1
}

# May the host write to the shared disk now? Yes only when it is known to be
# free.
shared_disk_is_writable() {
    disk_in_use "$1"
    case $? in
        1) return 0 ;;
        2) error "Cannot tell whether ${1} is in use. ${DISK_UNKNOWN_WHY}" ;;
    esac
    return 1
}

# find_software <key> <cd|rom>: sets ITEM_NAME, ITEM_FILENAME, ITEM_NICE,
# ITEM_URL, ITEM_MD5, ITEM_DELIVERY, ITEM_SERIAL and ITEM_DESCRIPTION. Returns 1 when the database has no such item.
find_software() {
    local db item
    db=$(load_software_db) || die "Could not read the software database"
    item=$(db_item "$db" "$1" "$2")
    [[ -n "$item" && "$item" != "null" ]] || return 1
    ITEM_KEY=$1
    ITEM_NAME=$(jq -r '.name // ""' <<<"$item")
    ITEM_NAME=${ITEM_NAME:-$1}
    ITEM_FILENAME=$(jq -r '.filename // ""' <<<"$item")
    ITEM_NICE=$(jq -r '.nice_filename // ""' <<<"$item")
    ITEM_NICE=${ITEM_NICE:-$ITEM_FILENAME}
    ITEM_URL=$(jq -r '.url // ""' <<<"$item")
    ITEM_MD5=$(jq -r '.md5 // ""' <<<"$item")
    ITEM_DELIVERY=$(jq -r '.delivery // "iso"' <<<"$item")
    ITEM_SERIAL=$(jq -r '.serial // ""' <<<"$item")
    ITEM_DESCRIPTION=$(jq -r '.description // ""' <<<"$item")
}

# The item found must say where it comes from and what the file is called.
require_download_fields() {
    local name
    [[ -n "$ITEM_URL" ]] || die "Database entry '${ITEM_KEY}' has no download URL (\"url\")."
    for name in "$ITEM_FILENAME" "$ITEM_NICE"; do
        case "$name" in
            ""|.|..|*/*) die "Database entry '${ITEM_KEY}' needs a \"filename\" (and any \"nice_filename\") that is a plain file name." ;;
        esac
    done
}

# Menu utility functions for consistent user interaction

# Menu entries that other code and the help texts name.
MENU_NO_ISO="None (Boot from hard disk)"
MENU_NO_INSTALLER="None (manual setup)"

# Simple universal menu - handles all cases
# Usage: result=$(menu "prompt" options...) || exit 1
# Prints the selection, or QUIT, BACK or NONE. Returns 1 at end of input.
menu() {
    local prompt="$1"
    shift
    local options=("$@")

    # Always add Quit if not present
    [[ ! " ${options[*]} " =~ " Quit " ]] && options+=("Quit")

    # Set COLUMNS to 1 to force one option per line in select menu
    local COLUMNS=1
    PS3="${C_YELLOW}${prompt} ${C_RESET}"
    local choice result="" status=0

    # `select` writes a stray newline to stdout when it reaches EOF, which
    # would end up in whatever the caller captured with $(menu ...). Running
    # the loop with stdout on stderr keeps the captured value to just the
    # selection, echoed below.
    {
        select choice in "${options[@]}"; do
            case "$choice" in
                "Quit")  result="QUIT"; break ;;
                "Back")  result="BACK"; break ;;
                "$MENU_NO_ISO"|"$MENU_NO_INSTALLER")
                         result="NONE"; break ;;
                "")      error "Invalid selection" ;;
                *)       result="$choice"; break ;;
            esac
        done
    } >&2

    # Empty means end of input (Ctrl-D): quit, and say it was not a choice.
    [[ -n "$result" ]] || { result="QUIT"; status=1; }
    [[ "$result" == "QUIT" ]] && info "Exiting"
    echo "$result"
    return $status
}

# File discovery utility functions

# Find files and extract display names for menus
# Sets global arrays FOUND_FILES and FOUND_NAMES
find_files_with_names() {
    local find_path="$1" pattern="$2" name_extractor="$3" 
    local extra_args="$4"
    
    local files=()
    local line
    # extra_args is deliberately unquoted: it carries several find flags
    # that must word-split into separate arguments.
    # shellcheck disable=SC2086
    while IFS= read -r line; do
        files+=("$line")
    done < <(find "$find_path" $extra_args -name "$pattern" | sort)
    
    [[ ${#files[@]} -eq 0 ]] && return 1
    
    local names=()
    case "$name_extractor" in
        "parent_dir") 
            for f in "${files[@]}"; do names+=("$(basename "$(dirname "$f")")"); done ;;
        "basename"|*)
            for f in "${files[@]}"; do names+=("$(basename "$f")"); done ;;
    esac
    
    # Return both arrays via global variables (bash 3.2 has no namerefs).
    # Read by the sourcing script, so shellcheck cannot see the use.
    # shellcheck disable=SC2034
    FOUND_FILES=("${files[@]}")
    # shellcheck disable=SC2034
    FOUND_NAMES=("${names[@]}")
    return 0
}

# Free-text prompt with a default. Echoes the answer.
ask_text() {
    local prompt="$1" default="${2:-}"
    local answer

    echo >&2
    read -rp "$(echo -e "${C_YELLOW}${prompt}${C_RESET} [${default}]: ")" answer
    echo "${answer:-$default}"
}

# Ask before something big or destructive. --yes answers for you. Without a
# terminal the default applies: $2 is "yes" or "no".
ASSUME_YES=false
confirm() {
    local prompt="$1" default="$2" answer="" hint="[y/N]"
    [[ "$ASSUME_YES" == true ]] && return 0
    if [[ ! -t 0 ]]; then
        [[ "$default" == "yes" ]]
        return
    fi
    [[ "$default" == "yes" ]] && hint="[Y/n]"
    read -rp "${prompt} ${hint} " answer || return 1
    case "${answer:-$default}" in
        [Yy]|[Yy][Ee][Ss]) return 0 ;;
    esac
    return 1
}

# A value for a QEMU option string, where a comma separates settings.
qemu_value() {
    printf '%s' "${1//,/,,}"
}

# Database utility functions for JSON handling

# The shipped database merged with the user's own entries.
load_software_db() {
    db_load "$SOFTWARE_DATABASE" "$CUSTOM_SOFTWARE_DATABASE"
}

# Load database once, cache in variable  
db_load() {
    local default_file="$1"
    local custom_file="$2"
    
    require_file "$default_file"
    
    if file_exists "$custom_file"; then
        jq -e 'def table: type == "object" and all(.[]; type == "object");
               type == "object" and ((.cds // {}) | table) and ((.roms // {}) | table)' \
            "$custom_file" >/dev/null 2>&1 \
            || die "${custom_file} is not a usable software list: it must be JSON of the form {\"cds\": {\"my_key\": {...}}, \"roms\": {}}. Find the fault with 'jq . ${custom_file}', or move it away with 'mv ${custom_file} ${custom_file}.bad'."
        jq -s '.[0] * .[1]' "$default_file" "$custom_file"
    else
        cat "$default_file"
    fi
}

# Get all categories (merged, sorted, unique)
db_categories() {
    local db="$1"
    echo "$db" | jq -r '[(.cds, .roms) | .[] | .category // "Miscellaneous"] | unique | sort[]'
}

# The items of a category, one "type<tab>key<tab>name" line each, by name. No
# field is empty: read would otherwise close the gap and shift the rest.
db_items() {
    local db="$1"
    local category="$2"

    echo "$db" | jq -r --arg cat "$category" '
        [("cd", "rom") as $type
         | .[$type + "s"] | to_entries[]
         | select((.value.category // "" | if . == "" then "Miscellaneous" else . end) == $cat)
         | {type: $type, key: .key,
            name: (.value.name // "" | if . == "" then null else . end)}]
        | sort_by(.name // .key)[]
        | [.type, .key, .name // .key] | @tsv'
}

# Get item details (single call gets everything)
db_item() {
    local db="$1" 
    local key="$2"
    local type="$3"
    
    local path
    [[ "$type" == "cd" ]] && path=".cds" || path=".roms"
    
    echo "$db" | jq -r --arg key "$key" "${path}[\$key]"
}
