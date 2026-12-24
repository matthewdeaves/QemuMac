#!/usr/bin/env bash
#
# QemuMac Asset Downloader - A simple script to download software and ROMs.
#

set -euo pipefail

# Load common library
source "$(dirname "$0")/lib/common.sh"
source "$(dirname "$0")/lib/shared-disk.sh"

check_dependencies() {
    require_commands jq curl unzip
}

select_category() {
    local software_db="$1"
    
    header "Select a Category"
    
    local categories=()
    local line list
    list=$(db_categories "$software_db") || die "Could not read the software database"
    while IFS= read -r line; do
        categories+=("$line")
    done <<< "$list"
    
    menu "Choose a category:" "${categories[@]}"
}


# Echoes "type<tab>key" for the item chosen, or "back" or "quit".
select_item() {
    local software_db="$1"
    local category="$2"

    header "Select an item to download"

    local ids=() names=() type key name list
    list=$(db_items "$software_db" "$category") || die "Could not read the software database"
    while IFS=$'\t' read -r type key name; do
        ids+=("${type}"$'\t'"${key}")
        names+=("$name")
    done <<< "$list"

    local choice i
    choice=$(menu "Select the software you want to download:" "${names[@]}" "Back") || return 1

    case "$choice" in
        "QUIT") echo "quit" ;;
        "BACK") echo "back" ;;
        *)
            for i in "${!names[@]}"; do
                if [[ "${names[$i]}" == "$choice" ]]; then
                    echo "${ids[$i]}"
                    return
                fi
            done
            ;;
    esac
}

# download_file <cd|rom> <key>
download_file() {
    local item_type="$1" key="$2"

    # A selection that matched nothing arrives here empty.
    [[ -n "$key" ]] || die "No item selected"
    find_software "$key" "$item_type" || die "'${key}' is not in the software database"
    require_download_fields

    info "Preparing to download '${C_BLUE}${ITEM_NAME}${C_RESET}'"
    [[ -z "$ITEM_SERIAL" ]] || info "Serial number: ${C_GREEN}${ITEM_SERIAL}${C_RESET}"

    if [[ "$ITEM_DELIVERY" == "shared" ]]; then
        download_to_shared_disk
    else
        download_to_folder "$item_type" "$key"
    fi
    about_item "$ITEM_NAME" "$ITEM_DESCRIPTION"
}

download_to_shared_disk() {
    # Before the download: a disk that cannot take the file is known now.
    check_shared_disk_ready
    make_temp "${TMPDIR:-/tmp}"
    local temp_file=$TEMP_PATH
    download_to "$ITEM_URL" "$ITEM_MD5" "$temp_file"
    put_on_shared_disk "$temp_file" "$ITEM_FILENAME"
    rm -f "$temp_file"
}

# download_to_folder <cd|rom> <key>
download_to_folder() {
    local dest_path
    dest_path=$(resolve_download_path "$1" "$2" "$ITEM_FILENAME" "$ITEM_NICE")

    if [[ "$1" == "cd" && ! -f "$dest_path" ]]; then
        info "CD images range from a few hundred MB to several GB."
        confirm "Download '${ITEM_NAME}' now?" yes || die "Nothing downloaded."
    fi

    download_and_place_file "$ITEM_URL" "$ITEM_MD5" "$dest_path" "$ITEM_FILENAME"
    [[ "$1" != "cd" ]] || info "Next: run ./run-mac.sh and pick it in the ISO list."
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
      --replace    Replace a different file of the same name on the shared disk
  -h, --help       Show this help message
EOF
}

list_items() {
    echo "$1" | jq -r '(.cds, .roms) | to_entries[]
        | [.key, .value.category // "Miscellaneous", .value.name] | @tsv'
}

# The "type<tab>key" of a key, as the menus produce it.
item_for_key() {
    echo "$1" | jq -r --arg key "$2" '
        (.cds[$key] // empty | "cd\t" + $key),
        (.roms[$key] // empty | "rom\t" + $key)' | head -n1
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
        download_file "${choice%%$'\t'*}" "${choice#*$'\t'}"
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
            --replace) REPLACE=true; shift ;;
            *) die "Unknown option: $1 (see --help)" ;;
        esac
    done

    enter_script_dir
    check_dependencies

    local software_db choice
    software_db=$(load_software_db) || die "Could not read the software database"

    case "$action" in
        list) list_items "$software_db" ;;
        get)
            choice=$(item_for_key "$software_db" "$key")
            [[ -n "$choice" ]] || die "No item '${key}' in the database (see --list)"
            download_file "${choice%%$'\t'*}" "${choice#*$'\t'}" ;;
        browse) browse "$software_db" ;;
    esac
}

main "$@"
