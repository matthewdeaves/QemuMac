#!/usr/bin/env bash
#
# QemuMac Asset Downloader - A simple script to download software and ROMs.
#

set -euo pipefail

# Load common library
source "$(dirname "$0")/lib/common.sh"

check_dependencies() {
    require_commands jq curl unzip
}

select_category() {
    local software_db="$1"
    
    header "Select a Category"
    
    local categories=()
    local line
    while IFS= read -r line; do
        categories+=("$line")
    done < <(db_categories "$software_db")
    
    menu "Choose a category:" "${categories[@]}"
}


select_item() {
    local software_db="$1"
    local category="$2"

    header "Select an item to download"

    local software_options=()
    local line
    while IFS= read -r line; do
        software_options+=("$line")
    done < <(db_items "$software_db" "$category" | sort)

    # Extract display names for menu (tab-delimited: key\tname\tdescription\ttype)
    local display_options=()
    for item in "${software_options[@]}"; do
        local tab_name
        tab_name=$(printf '%s' "$item" | cut -f2)
        display_options+=("$tab_name")
    done

    local options=("${display_options[@]}" "Back to Categories")

    local choice
    choice=$(menu "Select the software you want to download:" "${options[@]}")

    case "$choice" in
        "QUIT") echo "quit" ;;
        "BACK"|"Back"*) echo "back" ;;
        *)
            # Find matching original item by comparing the name part
            for item in "${software_options[@]}"; do
                local item_name
                item_name=$(printf '%s' "$item" | cut -f2)
                if [[ "$item_name" == "$choice" ]]; then
                    echo "$item"
                    return
                fi
            done
            ;;
    esac
}

# Set while this script has the shared disk mounted, so that a failure or
# Ctrl-C releases it.
release_shared_linux() {
    "$(dirname "$0")/mount-shared.sh" -u || error "The shared disk is still mounted: run ./mount-shared.sh -u"
}

release_shared_macos() {
    humount >/dev/null 2>&1 || error "The shared disk is still mounted: run humount"
}

delivered_message() {
    success "Successfully delivered to shared drive:"
    echo "  ${C_BLUE}${1}${C_RESET}"
}

# Handle delivery to the shared disk (Linux - uses loop mount)
_handle_shared_delivery_linux() {
    local temp_file="$1"
    local filename="$2"
    arm_cleanup
    CLEANUP_PATHS+=("$temp_file")
    local mounted_here=false

    # A disk the user has already mounted is used, and left mounted.
    if mountpoint -q "$SHARED_MOUNT_POINT" 2>/dev/null; then
        info "The shared drive is already mounted at ${SHARED_MOUNT_POINT}"
    else
        info "Mounting shared drive..."
        "$(dirname "$0")/mount-shared.sh" || die "Failed to mount shared drive"
        mounted_here=true
        CLEANUP_HOOKS+=(release_shared_linux)
    fi

    local dest_path="${SHARED_MOUNT_POINT}/${filename}"
    # Copy under a short name (classic HFS allows 31 characters), then rename,
    # so a full disk cannot leave half a file under the real name.
    local partial="${SHARED_MOUNT_POINT}/.partial-$$"

    if file_exists "$dest_path"; then
        info "File already exists, replacing..."
    else
        info "Copying file to shared drive..."
    fi

    CLEANUP_PATHS+=("$partial")
    cp "$temp_file" "$partial" || die "Could not copy the file to the shared drive (is it full?)"
    mv -f "$partial" "$dest_path" || die "Could not copy the file to the shared drive"

    if [[ "$mounted_here" == true ]]; then
        info "Unmounting shared drive..."
        CLEANUP_HOOKS=()
        "$(dirname "$0")/mount-shared.sh" -u \
            || die "The file was copied, but the shared disk is still mounted: run ./mount-shared.sh -u"
    fi

    delivered_message "$filename"
}

# Handle delivery to the shared disk (macOS - uses hfsutils)
_handle_shared_delivery_macos() {
    local temp_file="$1"
    local filename="$2"
    arm_cleanup
    CLEANUP_PATHS+=("$temp_file")
    local shared_disk
    shared_disk=$(shared_disk_path)

    require_commands hmount hcopy humount
    require_file "$shared_disk" "Shared disk not found. Run a VM first to create it."

    shared_disk_is_writable "$shared_disk" \
        || die "The shared disk is not free. Shut down the VM using it, or run ./mount-shared.sh -u, and retry."

    info "Mounting shared disk with hfsutils..."
    hmount "$shared_disk" >/dev/null 2>&1 \
        || die "Failed to mount the shared disk. Is it formatted? Is hfsutils installed (brew install hfsutils)?"
    CLEANUP_HOOKS+=(release_shared_macos)

    info "Copying file to shared drive..."
    # hcopy uses : prefix for destination on HFS volume
    hcopy "$temp_file" ":${filename}" || die "Failed to copy file to shared disk"

    info "Releasing shared disk..."
    CLEANUP_HOOKS=()
    humount >/dev/null || die "The file was copied, but the shared disk is still mounted: run humount"

    delivered_message "$filename"
}

# Handle delivery to the shared disk (dispatcher)
_handle_shared_delivery() {
    local temp_file="$1"
    local filename="$2"
    local host_os
    host_os=$(detect_os)

    case "$host_os" in
        macos) _handle_shared_delivery_macos "$temp_file" "$filename" ;;
        linux) _handle_shared_delivery_linux "$temp_file" "$filename" ;;
        *) die "Unsupported OS for shared delivery: $host_os" ;;
    esac
}

download_file() {
    local software_db="$1"
    local choice="$2"

    # A selection that matched nothing arrives here empty. Without this guard
    # every lookup below yields the literal string "null" and the failure
    # surfaces as a baffling `curl: Could not resolve host: null`.
    [[ -n "$choice" ]] || die "No item selected"

    # Parse choice (tab-delimited: key\tname\tdescription\ttype)
    IFS=$'\t' read -r selected_key selected_name selected_description item_type <<< "$choice"

    info "Preparing to download '${C_BLUE}${selected_name}${C_RESET}'"

    # Get all item details
    local item
    item=$(db_item "$software_db" "$selected_key" "$item_type")
    [[ "$item" != "null" ]] || die "'${selected_key}' is not in the software database"

    local url filename nice_filename md5 delivery serial
    url=$(echo "$item" | jq -r '.url')
    [[ -n "$url" && "$url" != "null" ]] || die "Database entry '${selected_key}' has no download URL"
    filename=$(echo "$item" | jq -r '.filename')
    nice_filename=$(echo "$item" | jq -r '.nice_filename // .filename')
    md5=$(echo "$item" | jq -r '.md5')
    delivery=$(echo "$item" | jq -r '.delivery // "iso"')
    serial=$(echo "$item" | jq -r '.serial // null')

    # Display serial number if available
    if [[ "$serial" != "null" && -n "$serial" ]]; then
        info "Serial number: ${C_GREEN}${serial}${C_RESET}"
    fi

    if [[ "$item_type" == "cd" ]]; then
        info "CD images range from a few hundred MB to several GB."
        confirm "Download '${selected_name}' now?" yes || die "Nothing downloaded."
    fi

    # Handle delivery
    if [[ "$delivery" == "shared" ]]; then
        make_temp "${TMPDIR:-/tmp}"
        local temp_file=$TEMP_PATH
        download_to "$url" "$md5" "$temp_file"
        _handle_shared_delivery "$temp_file" "$filename"
        rm -f "$temp_file"
        about_item "$selected_name" "$selected_description"
        return
    fi

    # Resolve destination path and download file
    local dest_path
    dest_path=$(resolve_download_path "$item_type" "$selected_key" "$filename" "$nice_filename")
    file_exists "$dest_path" && die "File already exists at '${dest_path}'"
    download_and_place_file "$url" "$md5" "$dest_path" "$filename"

    success "Successfully downloaded and installed:"
    echo "  ${C_BLUE}${dest_path}${C_RESET}"
    about_item "$selected_name" "$selected_description"
}

about_item() {
    [[ -n "${2// /}" ]] || return 0
    echo "" >&2
    echo -e "${C_BLUE}About ${1}:${C_RESET}" >&2
    echo "  ${2}" >&2
}

usage() {
    cat << EOF
Usage: $0 [options]

Interactive downloader for operating systems, games, and utilities
from the QemuMac software database.

Options:
  -l, --list       List every item: key, category, name
  -g, --get <key>  Download one item without the menus
  -y, --yes        Do not ask before downloading
  -h, --help       Show this help message
EOF
}

list_items() {
    echo "$1" | jq -r '(.cds, .roms) | to_entries[]
        | [.key, .value.category // "Miscellaneous", .value.name] | @tsv'
}

# The same "key<tab>name<tab>description<tab>type" line the menus produce.
item_for_key() {
    echo "$1" | jq -r --arg key "$2" '
        (.cds[$key] // empty | [$key, .name, .description // " ", "cd"]),
        (.roms[$key] // empty | [$key, .name, .description // " ", "rom"])
        | join("\t")' | head -n1
}

browse() {
    local software_db="$1" category choice
    while true; do
        category=$(select_category "$software_db")
        [[ "$category" == "QUIT" ]] && exit 0

        choice=$(select_item "$software_db" "$category")
        case "$choice" in
            "back") continue ;;
            "quit") exit 0 ;;
        esac
        download_file "$software_db" "$choice"
        return
    done
}

main() {
    local action="browse" key=""
    while [[ $# -gt 0 ]]; do
        case "$1" in
            -h|--help) usage; exit 0 ;;
            -l|--list) action="list"; shift ;;
            -g|--get)
                [[ $# -ge 2 && -n "$2" ]] || die "$1 needs an item key (see --list)"
                action="get"; key="$2"; shift 2 ;;
            -y|--yes) ASSUME_YES=true; shift ;;
            *) die "Unknown option: $1 (see --help)" ;;
        esac
    done

    check_dependencies

    local software_db choice
    software_db=$(load_software_db) || die "Could not read the software database"

    case "$action" in
        list) list_items "$software_db" ;;
        get)
            choice=$(item_for_key "$software_db" "$key")
            [[ -n "$choice" ]] || die "No item '${key}' in the database (see --list)"
            download_file "$software_db" "$choice" ;;
        browse) browse "$software_db" ;;
    esac
}

main "$@"
