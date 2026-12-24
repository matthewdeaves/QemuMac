#!/usr/bin/env bash
#
# VM config files: what may be set in one, how one is read and how one is
# written. Needs lib/common.sh.

# One line per setting: name, m68k default, ppc default, and the pattern a
# value must match. "-" is no default.
settings_table() {
    cat << 'EOL'
ARCH                  -                  -            ^(m68k|ppc)$
MACHINE_TYPE          q800               mac99        ^(q800|mac99)$
RAM_SIZE              128M               512M         ^[1-9][0-9]*[MGmg]$
HD_IMAGE              -                  -            .
HD_SIZE               2G                 10G          ^(0*[1-9][0-9]*(\.[0-9]+)?|0+\.[0-9]*[1-9][0-9]*)[KMGTkmgt]$
PRAM_FILE             -                  -            .
SHARED_DISK           -                  -            .
SHARED_DISK_SIZE      512M               512M         ^[1-9][0-9]*[KMGkmg]$
MAC_ADDRESS           08:00:07:12:34:56  -            ^[0-9A-Fa-f][02468ACEace](:[0-9A-Fa-f]{2}){5}$
HD_SCSI_ID            6                  6            ^[0-6]$
CD_SCSI_ID            3                  3            ^[0-6]$
SHARED_SCSI_ID        4                  4            ^[0-6]$
DISPLAY_RES           1152x870x8         1024x768x32  ^[1-9][0-9]*x[1-9][0-9]*x[1-9][0-9]*$
DISPLAY_ZOOM          true               true         ^(true|false)$
DISPLAY_SMOOTH        false              false        ^(true|false)$
DISPLAY_FULLSCREEN    false              false        ^(true|false)$
DISPLAY_GPU           std                std          ^(std|radeon9700)$
KEYBOARD_SWAP_OPT_CMD false              false        ^(true|false)$
AUDIO_BACKEND         -                  -            ^[a-z][a-z0-9-]*$
SSH_PORT              -                  -            ^[1-9][0-9]{0,4}$
DEFAULT_INSTALLER     -                  -            .
DESCRIPTION           -                  -            .
EOL
}

# The modes the Quadra's frame buffer accepts. QEMU exits on any other.
M68K_DISPLAY_MODES='^((640x480|800x600)x(1|2|4|8|24)|1152x870x(1|2|4|8))$'

# setting_default <name> <arch>
setting_default() {
    local name m68k ppc pattern value
    while read -r name m68k ppc pattern; do
        [[ "$name" == "$1" ]] || continue
        if [[ "$2" == "m68k" ]]; then value=$m68k; else value=$ppc; fi
        [[ "$value" == "-" ]] || echo "$value"
    done < <(settings_table)
}

# A config is read by bash, which runs what it cannot take as a setting and
# goes on. So every line must be blank, a comment or one NAME=value of a known
# name, before any of it is read.
check_config_lines() {
    local conf="$1" line n=0 known name m68k ppc pattern
    # A value: quoted strings, escapes and words with no spaces or operators.
    local value="(\"([^\"\\\\]|\\\\.)*\"|'[^']*'|\\\\.|[^]\"'\\\\[:space:];&|<>()[])*"
    local setting="^[[:space:]]*(export[[:space:]]+)?([A-Za-z_][A-Za-z0-9_]*)=${value}[[:space:]]*(;[[:space:]]*)?([[:space:]]#.*)?\$"
    local nothing='^[[:space:]]*(#.*)?$' cr=$'\r'

    known=" "
    while read -r name m68k ppc pattern; do
        known+="${name} "
    done < <(settings_table)

    while IFS= read -r line || [[ -n "$line" ]]; do
        n=$((n + 1))
        [[ "$line" != *"$cr" ]] \
            || die "Config '${conf}' line ${n} ends as Windows lines do. Save the file with Unix line endings."
        [[ ! "$line" =~ $nothing ]] || continue
        [[ "$line" =~ $setting ]] \
            || die "Config '${conf}' line ${n} is not NAME=\"value\": ${line}"
        name=${BASH_REMATCH[2]}
        [[ "$known" == *" ${name} "* ]] \
            || die "Config '${conf}' line ${n}: unknown setting ${name} (the settings are listed in docs/CONFIG.md)"
    done < "$conf"
}

# Nothing comes from the environment or from a previously chosen config.
read_config() {
    local name m68k ppc pattern
    while read -r name m68k ppc pattern; do
        unset "$name"
    done < <(settings_table)
    # shellcheck source=/dev/null  # VM configs are user files
    source "$1" || die "Could not read ${1}"
}

# Give each setting left out its default, and check the form of the others.
apply_settings_table() {
    local conf="$1" name m68k ppc pattern value
    while read -r name m68k ppc pattern; do
        if [[ -z "${!name:-}" ]]; then
            if [[ "$ARCH" == "m68k" ]]; then value=$m68k; else value=$ppc; fi
            [[ "$value" != "-" ]] || value=""
            printf -v "$name" '%s' "$value"
        elif ! [[ "${!name}" =~ $pattern ]]; then
            die "Config '${conf}': ${name}=\"${!name}\" is not a valid value (see docs/CONFIG.md)"
        fi
    done < <(settings_table)
}

# The settings that depend on one another.
check_settings_agree() {
    local conf="$1"
    if [[ "$ARCH" == "m68k" ]] && ! [[ "$DISPLAY_RES" =~ $M68K_DISPLAY_MODES ]]; then
        die "Config '${conf}': DISPLAY_RES=\"${DISPLAY_RES}\" is not a mode the Quadra has (see docs/CONFIG.md)"
    fi
    if [[ -n "$SSH_PORT" && "$SSH_PORT" -gt 65535 ]]; then
        die "Config '${conf}': SSH_PORT=\"${SSH_PORT}\" is not a valid value (1 to 65535)"
    fi
    [[ "$HD_SCSI_ID" != "$CD_SCSI_ID" && "$HD_SCSI_ID" != "$SHARED_SCSI_ID" \
        && "$CD_SCSI_ID" != "$SHARED_SCSI_ID" ]] \
        || die "Config '${conf}': HD_SCSI_ID, CD_SCSI_ID and SHARED_SCSI_ID must differ"
    [[ "$DISPLAY_GPU" != "radeon9700" || "$ARCH" == "ppc" ]] \
        || die "Config '${conf}' sets DISPLAY_GPU=\"radeon9700\", a PowerMac G4 card, on ARCH=\"${ARCH}\""
}

# The PRAM file is written to and two disks cannot be one file.
check_files_differ() {
    local conf="$1"
    ! same_file "$HD_IMAGE" "$SHARED_DISK" \
        || die "Config '${conf}': HD_IMAGE and SHARED_DISK are the same file"
    ! same_file "$PRAM_FILE" "$HD_IMAGE" \
        || die "Config '${conf}': PRAM_FILE and HD_IMAGE are the same file"
    ! same_file "$PRAM_FILE" "$SHARED_DISK" \
        || die "Config '${conf}': PRAM_FILE and SHARED_DISK are the same file"
}

# Read a VM config, fill in the defaults and reject what cannot work.
load_config() {
    local conf="$1"
    require_file "$conf" "Config file not found"
    check_config_lines "$conf"
    read_config "$conf"

    case "${ARCH:-}" in
        m68k|ppc) ;;
        "") die "Config '${conf}' does not set ARCH (expected \"m68k\" or \"ppc\")" ;;
        *) die "Config '${conf}' has unsupported ARCH=\"${ARCH}\" (expected \"m68k\" or \"ppc\")" ;;
    esac
    [[ -n "${HD_IMAGE:-}" ]] || die "Config '${conf}' does not set HD_IMAGE (the hard disk file)"
    apply_settings_table "$conf"
    [[ -n "$PRAM_FILE" ]] || PRAM_FILE="$(dirname "$HD_IMAGE")/pram.img"
    SHARED_DISK=$(shared_disk_path)

    check_machine_limits "$conf"
    check_settings_agree "$conf"
    check_files_differ "$conf"
}

# What QEMU would refuse, by which time the disks have been made.
check_machine_limits() {
    local machine=mac99 max=2048 mib
    [[ "$ARCH" != "m68k" ]] || { machine=q800; max=1024; }
    [[ "$MACHINE_TYPE" == "$machine" ]] \
        || die "Config '${1}': MACHINE_TYPE=\"${MACHINE_TYPE}\" does not fit ARCH=\"${ARCH}\", which needs \"${machine}\""
    mib=${RAM_SIZE%[MGmg]}
    [[ ${#mib} -le 6 ]] || mib=999999
    [[ "$RAM_SIZE" != *[Gg] ]] || mib=$((mib * 1024))
    [[ $mib -le $max ]] \
        || die "Config '${1}': RAM_SIZE=\"${RAM_SIZE}\" is more than this Mac can have (at most ${max}M)"
    [[ "$ARCH" != "ppc" || "${DISPLAY_RES##*x}" =~ ^(1|2|4|8|15|16|24|32)$ ]] \
        || die "Config '${1}': DISPLAY_RES=\"${DISPLAY_RES}\" has a colour depth QEMU does not have (use 8, 16 or 32)"
}

same_file() {
    [[ "$1" == "$2" || "$1" -ef "$2" ]]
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

# default_line <name>: the setting at its default for NEW_ARCH.
default_line() {
    conf_line "$1" "$(setting_default "$1" "$NEW_ARCH")"
}

# A new VM's config on stdout, from the NEW_* values.
write_config() {
    local vm_name="$1" vm_dir="$2" mac_addr
    # Apple's OUI (08:00:07) and random bytes
    mac_addr=$(printf '08:00:07:%02x:%02x:%02x' \
        $((RANDOM % 256)) $((RANDOM % 256)) $((RANDOM % 256)))

    echo "# VM Configuration for ${vm_name} (${NEW_ARCH})"
    conf_line ARCH "$NEW_ARCH"
    default_line MACHINE_TYPE
    default_line RAM_SIZE
    default_line HD_SIZE
    [[ "$NEW_ARCH" != "m68k" ]] || conf_line PRAM_FILE "${vm_dir}/pram.img"
    conf_line HD_IMAGE "${vm_dir}/hdd.qcow2"
    conf_line DESCRIPTION "$NEW_DESCRIPTION"
    conf_line MAC_ADDRESS "$mac_addr"
    echo
    if [[ "$NEW_ARCH" == "m68k" ]]; then
        echo "# SCSI IDs. 7 is the host adapter; these three must not collide."
        default_line HD_SCSI_ID
        default_line CD_SCSI_ID
        default_line SHARED_SCSI_ID
        echo
        echo "# Display. The modes the Quadra accepts are listed in docs/CONFIG.md."
    else
        echo "# Initial display mode - the guest can change it once booted."
    fi
    default_line DISPLAY_RES
    echo "# Resizable window that scales the guest display (macOS only)."
    default_line DISPLAY_ZOOM
    if [[ "$NEW_ARCH" == "ppc" ]]; then
        echo '# Display card: "std" or "radeon9700" (see docs/CONFIG.md).'
        conf_line DISPLAY_GPU "$NEW_GPU"
    fi
    [[ "$NEW_INSTALLER" == "none" ]] || conf_line DEFAULT_INSTALLER "$NEW_INSTALLER"
}
