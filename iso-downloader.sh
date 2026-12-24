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


select_item() {
    local software_db="$1"
    local category="$2"

    header "Select an item to download"

    local software_options=()
    local line list
    list=$(db_items "$software_db" "$category" | sort) || die "Could not read the software database"
    while IFS= read -r line; do
        software_options+=("$line")
    done <<< "$list"

    # Extract display names for menu (tab-delimited: key\tname\tdescription\ttype)
    local display_options=()
    for item in "${software_options[@]}"; do
        local tab_name
        tab_name=$(printf '%s' "$item" | cut -f2)
        display_options+=("$tab_name")
    done

    local options=("${display_options[@]}" "Back")

    local choice
    choice=$(menu "Select the software you want to download:" "${options[@]}") || return 1

    case "$choice" in
        "QUIT") echo "quit" ;;
        "BACK") echo "back" ;;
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

    find_software "$selected_key" "$item_type" || die "'${selected_key}' is not in the software database"
    [[ -n "$ITEM_URL" && "$ITEM_URL" != "null" ]] || die "Database entry '${selected_key}' has no download URL"

    [[ -z "$ITEM_SERIAL" ]] || info "Serial number: ${C_GREEN}${ITEM_SERIAL}${C_RESET}"

    local dest_path=""
    [[ "$ITEM_DELIVERY" == "shared" ]] \
        || dest_path=$(resolve_download_path "$item_type" "$selected_key" "$ITEM_FILENAME" "$ITEM_NICE")

    if [[ "$item_type" == "cd" && ! -f "$dest_path" ]]; then
        info "CD images range from a few hundred MB to several GB."
        confirm "Download '${selected_name}' now?" yes || die "Nothing downloaded."
    fi

    if [[ "$ITEM_DELIVERY" == "shared" ]]; then
        make_temp "${TMPDIR:-/tmp}"
        local temp_file=$TEMP_PATH
        download_to "$ITEM_URL" "$ITEM_MD5" "$temp_file"
        put_on_shared_disk "$temp_file" "$ITEM_FILENAME"
        rm -f "$temp_file"
    else
        download_and_place_file "$ITEM_URL" "$ITEM_MD5" "$dest_path" "$ITEM_FILENAME"
        success "Downloaded:"
        echo "  ${C_BLUE}${dest_path}${C_RESET}"
    fi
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
      --replace    Replace a different file of the same name on the shared disk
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
            download_file "$software_db" "$choice" ;;
        browse) browse "$software_db" ;;
    esac
}

main "$@"
