#!/usr/bin/env bash
#
# QemuMac test suite.
#
# These tests assert on *behaviour*, not on the text of the scripts. The core
# trick is a stub qemu-system-* on PATH that prints its own argv, so a test can
# run the real run-mac.sh end to end and assert on the command line it builds.
# Grepping the source for expected strings instead would break whenever a line is
# reworded and pass whenever a bug keeps the wording.
#
# Runs on macOS and Ubuntu. Usage: ./tests/run-tests.sh [name-filter]

set -uo pipefail

# shellcheck source=tests/sandbox.sh
source "$(dirname "${BASH_SOURCE[0]}")/sandbox.sh"

FILTER="${1:-}"
TESTS_RUN=0
TESTS_FAILED=0
STUB_DIR=""
SANDBOX=""
REPO_ROOT=""

if [[ -t 1 ]]; then
    R=$'\033[31m'; G=$'\033[32m'; Y=$'\033[33m'; N=$'\033[0m'
else
    R=""; G=""; Y=""; N=""
fi

# ---------------------------------------------------------------------------
# Harness
# ---------------------------------------------------------------------------

# Invoked via the EXIT trap below.
# shellcheck disable=SC2329
cleanup() {
    cd / || return 0
    [[ -n "$STUB_DIR" && -d "$STUB_DIR" ]] && rm -rf "$STUB_DIR"
    [[ -n "$SANDBOX" && -d "$SANDBOX" ]] && rm -rf "$SANDBOX"
    [[ -n "$REPO_ROOT" && -d "$REPO_ROOT" ]] && rm -rf "$REPO_ROOT"
    return 0
}
trap cleanup EXIT

# Everything below runs in a copy of the repo (tests/sandbox.sh).
enter_sandbox() {
    REPO_ROOT=$(mktemp -d) || exit 1
    copy_repo_to "$REPO_ROOT" || { echo "could not copy the repo" >&2; exit 1; }
    cd "$REPO_ROOT" || exit 1
}

# The suite must not touch the network. Without a ROM present, run-mac.sh
# downloads one on the first m68k test. Nothing here reads the ROM's contents;
# it only has to exist.
make_placeholder_rom() {
    dd if=/dev/zero of="$REPO_ROOT/roms/800.ROM" bs=1024 count=1024 2>/dev/null
}

# Stub binaries that record how they were called. qemu-system-* prints its
# argv one item per line; qemu-img creates a real (tiny) file so existence
# checks behave, without allocating the configured size.
make_stubs() {
    STUB_DIR=$(mktemp -d)

    local arch
    for arch in m68k ppc; do
        cat > "$STUB_DIR/qemu-system-$arch" <<'STUB'
#!/bin/sh
# Emulate `--version`. run-mac.sh enforces a version floor before launching,
# so every stub invocation goes through this first. QEMU_STUB_VERSION lets a
# test pose as an older build; the default is comfortably above the floor.
for a in "$@"; do
    case "$a" in
        --version)
            echo "QEMU emulator version ${QEMU_STUB_VERSION-11.0.3}"
            exit 0 ;;
    esac
done
# Emulate `-device screamer,help`: only the Radeon build has the PowerMac
# sound chip, so QEMU_STUB_NO_RADEON removes it too.
prev=""
for a in "$@"; do
    if [ "$prev" = "-device" ] && [ "$a" = "screamer,help" ]; then
        [ -z "${QEMU_STUB_NO_RADEON:-}" ] || { echo "'screamer' is not a valid device model name" >&2; exit 1; }
        echo "screamer options:"
        echo "  audiodev=<str>         - ID of an audiodev to use as a backend"
        exit 0
    fi
    prev="$a"
done
# Emulate `-M <machine>,help`, which lists machine properties and exits.
for a in "$@"; do
    case "$a" in
        *,help)
            echo "  audiodev=<string>      - Audiodev to use for default machine devices"
            exit 0 ;;
    esac
done
# Emulate `-device help`. QEMU_STUB_NO_RADEON poses as a build without the
# ATI Radeon 9700, which is every QEMU but the Radeon source build.
prev=""
for a in "$@"; do
    if [ "$prev" = "-device" ] && [ "$a" = "help" ]; then
        echo 'name "VGA", bus PCI'
        [ -z "${QEMU_STUB_NO_RADEON:-}" ] && echo 'name "ati-radeon-9700", bus PCI'
        exit 0
    fi
    prev="$a"
done
# Reject display suboptions listed in QEMU_STUB_REJECT so tests can simulate
# an older QEMU that lacks them.
for a in "$@"; do
    for bad in ${QEMU_STUB_REJECT:-}; do
        case "$a" in *"$bad"*)
            echo "qemu-system: -display $a: Parameter '$bad' is unexpected" >&2
            exit 1 ;;
        esac
    done
done
printf '%s\n' "$@"
STUB
        chmod +x "$STUB_DIR/qemu-system-$arch"
    done

    cat > "$STUB_DIR/qemu-img" <<'STUB'
#!/bin/sh
# usage: qemu-img create -f FMT PATH SIZE | qemu-img map --output=json PATH
if [ "${1:-}" = "map" ]; then
    if [ -s "$3" ]; then echo '[{ "start": 0, "data": true}]'; else echo '[{ "start": 0, "data": false}]'; fi
    exit 0
fi
if [ "${1:-}" = "create" ]; then
    shift
    while [ $# -gt 0 ]; do
        case "$1" in
            -f) shift 2 ;;
            *) : > "$1"; exit 0 ;;
        esac
    done
fi
exit 0
STUB
    chmod +x "$STUB_DIR/qemu-img"
}

# curl for the whole suite: file:// and this machine only. Anything else fails
# the run, so a test cannot quietly depend on the network.
forbid_network() {
    local real
    real=$(command -v curl) || return 0
    NETWORK_LOG="$STUB_DIR/network.log"
    mkdir -p "$STUB_DIR/net"
    cat > "$STUB_DIR/net/curl" <<STUB
#!/bin/sh
for a in "\$@"; do
    case "\$a" in
        http://127.0.0.1[:/]*|http://localhost[:/]*) ;;
        http:*|https:*|ftp:*)
            echo "\$a" >> "$NETWORK_LOG"
            echo "curl: the tests do not use the network" >&2
            exit 7 ;;
    esac
done
exec "$real" "\$@"
STUB
    chmod +x "$STUB_DIR/net/curl"
    PATH="$STUB_DIR/net:$PATH"
    export PATH
}

# Run run-mac.sh with the stubs in front of PATH; echo the QEMU argv.
# run-mac.sh prefers a local ./qemu-install build over PATH, so that is pointed
# somewhere empty, or the suite could launch real VMs.
run_mac() {
    PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" \
        ./run-mac.sh "$@" 2>/dev/null
}

# Run run-mac.sh and echo only its diagnostics (stderr).
# The redirection order is deliberate: 2>&1 first points stderr at the
# caller's capture, then >/dev/null discards stdout. Reversing it would
# capture stdout instead.
# shellcheck disable=SC2069
run_mac_stderr() {
    PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" \
        ./run-mac.sh "$@" 2>&1 >/dev/null
}

pass() { printf '  %s✓%s %s\n' "$G" "$N" "$1"; }
fail() {
    printf '  %s✗%s %s\n' "$R" "$N" "$1"
    [[ $# -gt 1 ]] && printf '      %s\n' "$2"
    TESTS_FAILED=$((TESTS_FAILED + 1))
}

assert_contains() {
    local haystack="$1" needle="$2" desc="$3"
    TESTS_RUN=$((TESTS_RUN + 1))
    # Not through a pipe: grep -q leaves early and pipefail then sees SIGPIPE.
    if grep -qF -- "$needle" <<<"$haystack"; then
        pass "$desc"
    else
        fail "$desc" "expected to find: ${needle}"
    fi
}

assert_not_contains() {
    local haystack="$1" needle="$2" desc="$3"
    TESTS_RUN=$((TESTS_RUN + 1))
    if grep -qF -- "$needle" <<<"$haystack"; then
        fail "$desc" "did not expect: ${needle}"
    else
        pass "$desc"
    fi
}

assert_eq() {
    local actual="$1" expected="$2" desc="$3"
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ "$actual" == "$expected" ]]; then
        pass "$desc"
    else
        fail "$desc" "expected '${expected}', got '${actual}'"
    fi
}

assert_file_missing() {
    local path="$1" desc="$2"
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -e "$path" ]]; then
        fail "$desc" "${path} exists but should not"
    else
        pass "$desc"
    fi
}

suite() {
    [[ -n "$FILTER" && "$1" != *"$FILTER"* ]] && return 1
    printf '\n%s%s%s\n' "$Y" "$1" "$N"
    return 0
}

# A database entry for an installer served from a file in the sandbox.
local_installer() {
    printf 'installer' > src.iso
    printf '{"cds":{"%s":{"name":"Test installer","url":"file://%s/src.iso","filename":"%s.iso","md5":null,"architectures":["m68k","ppc"],"category":"Operating Systems"}}}\n' \
        "$1" "$REPO_ROOT" "$1" > iso/custom-software.json
}

# Write a throwaway VM config and echo its path.
make_vm() {
    local name="$1"; shift
    local dir="vms/_test_${name}"
    mkdir -p "$dir"
    printf '%s\n' "$@" > "${dir}/${name}.conf"
    echo "${dir}/${name}.conf"
}

# ---------------------------------------------------------------------------
# Tests
# ---------------------------------------------------------------------------

test_m68k_args() {
    suite "m68k command line" || return 0

    local conf out
    conf=$(make_vm m68k \
        'ARCH="m68k"' 'MACHINE_TYPE="q800"' 'RAM_SIZE="128M"' 'HD_SIZE="2G"' \
        'PRAM_FILE="vms/_test_m68k/pram.img"' 'HD_IMAGE="vms/_test_m68k/hdd.qcow2"' \
        'HD_SCSI_ID=6' 'CD_SCSI_ID=3' 'SHARED_SCSI_ID=4' \
        'MAC_ADDRESS="08:00:07:aa:bb:cc"')
    out=$(run_mac --config "$conf")

    assert_contains "$out" "q800"          "uses the q800 machine type"
    assert_contains "$out" "m68040"        "uses the authentic m68040 CPU"
    assert_contains "$out" "roms/800.ROM"  "passes the Quadra ROM"
    assert_contains "$out" "1152x870x8"    "defaults to 1152x870x8"
    assert_contains "$out" "mac=08:00:07:aa:bb:cc" "uses the configured MAC address"
    assert_contains "$out" "scsi-hd,scsi-id=6,drive=hd0" "puts the hard disk on its configured SCSI ID"
    assert_not_contains "$out" "ide-hd"    "does not emit PPC IDE devices"
    assert_not_contains "$out" "7400_v2.9" "does not emit the PPC CPU"
}

test_ppc_args() {
    suite "ppc command line" || return 0

    local conf out
    conf=$(make_vm ppc \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_ppc/hdd.qcow2"' 'MAC_ADDRESS="08:00:07:dd:ee:ff"')
    out=$(run_mac --config "$conf")

    assert_contains "$out" "mac99,via=pmu" "uses mac99 with the PMU"
    assert_contains "$out" "7400_v2.9"     "uses the authentic G4 CPU"
    assert_contains "$out" "1024x768x32"   "defaults to 1024x768x32"
    assert_contains "$out" "usb-kbd"       "attaches a USB keyboard"
    assert_contains "$out" "bootindex=1"   "boots the hard disk first by default"
    assert_not_contains "$out" "scsi-hd"   "does not emit m68k SCSI devices"
    assert_not_contains "$out" "800.ROM"   "does not require a ROM file"

    assert_not_contains "$out" "hostfwd" "forwards no ports by default"
    conf=$(make_vm ppc_ssh 'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' \
        'HD_SIZE="10G"' 'HD_IMAGE="vms/_test_ppc_ssh/hdd.qcow2"' 'SSH_PORT="2222"')
    assert_contains "$(run_mac --config "$conf")" "user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22" \
        "SSH_PORT forwards that port, on localhost only, to the guest's sshd"
    conf=$(make_vm ppc 'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_ppc/hdd.qcow2"' 'MAC_ADDRESS="08:00:07:dd:ee:ff"')

    out=$(run_mac --config "$conf" --iso "iso/software-database.json" --boot-from-cd)
    assert_contains "$out" "bootindex=1" "boot-from-cd reorders the boot index"
    assert_contains "$out" "ide-cd"      "attaches the ISO as an IDE CD"
}

test_display_options() {
    suite "display configuration" || return 0

    local conf out
    conf=$(make_vm disp \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_disp/hdd.qcow2"' 'DISPLAY_RES="800x600x24"')

    out=$(run_mac --config "$conf")
    assert_contains "$out" "800x600x24" "DISPLAY_RES overrides the default resolution"

    # Both window backends are run on either host: OSTYPE picks one.
    local host=$OSTYPE box path=$PATH
    box=$(tool_dir)
    stub "$box/hdiutil" 'exit 0'
    export OSTYPE=darwin PATH="$box:$PATH"
    out=$(run_mac --config "$conf")
    assert_contains "$out" "zoom-to-fit=on" "zoom-to-fit is on by default on macOS"
    # Command must reach the guest as Command on an Apple keyboard.
    assert_not_contains "$out" "swap-opt-cmd" "Command is not swapped with Option by default"
    out=$(run_mac --config "$(make_vm disp_pc 'ARCH="ppc"' 'MACHINE_TYPE="mac99"' \
        'RAM_SIZE="512M"' 'HD_SIZE="10G"' 'HD_IMAGE="vms/_test_disp_pc/hdd.qcow2"' \
        'KEYBOARD_SWAP_OPT_CMD=true')")
    assert_contains "$out" "swap-opt-cmd=on" "KEYBOARD_SWAP_OPT_CMD swaps them for a PC keyboard"
    out=$(run_mac --config "$conf")

    echo 'DISPLAY_ZOOM=false' >> "$conf"
    out=$(run_mac --config "$conf")
    assert_not_contains "$out" "zoom-to-fit" "DISPLAY_ZOOM=false disables zoom-to-fit"

    # zoom-interpolation is QEMU 9.0, above the floor, so it is still
    # probed - a build that rejects it must lose only the smoothing.
    sed -i.bak 's/DISPLAY_ZOOM=false/DISPLAY_ZOOM=true/' "$conf" && rm -f "${conf}.bak"
    echo 'DISPLAY_SMOOTH=true' >> "$conf"
    out=$(run_mac --config "$conf")
    assert_contains "$out" "zoom-interpolation=on" "DISPLAY_SMOOTH adds interpolation when supported"

    out=$(QEMU_STUB_REJECT="zoom-interpolation" run_mac --config "$conf")
    assert_contains "$out" "zoom-to-fit=on" "keeps zoom-to-fit when only interpolation is rejected"
    assert_not_contains "$out" "zoom-interpolation" "drops interpolation on a QEMU that lacks it"

    export OSTYPE=linux-gnu
    out=$(run_mac --config "$conf")
    assert_contains "$out" "sdl" "uses the SDL display on Linux"
    echo 'DISPLAY_FULLSCREEN=true' >> "$conf"
    out=$(run_mac --config "$conf")
    assert_contains "$out" "full-screen=on" "DISPLAY_FULLSCREEN works on SDL"
    export OSTYPE=$host PATH=$path
    rm -rf "$box"
}

# zoom-to-fit and the q800 audiodev are both passed unconditionally now, on the
# strength of the 8.2 floor. That is only honest if the floor is enforced: an
# older QEMU has to be turned away with a message that names the problem,
# rather than dying on an unknown machine property halfway through launch.
test_qemu_version_floor() {
    suite "QEMU version floor" || return 0

    local conf out status
    conf=$(make_vm ver \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_ver/hdd.qcow2"')

    out=$(QEMU_STUB_VERSION="6.2.0" run_mac_stderr --config "$conf") && status=0 || status=$?
    assert_eq "$status" "1"                         "refuses to launch on a QEMU below the floor"
    assert_contains "$out" "6.2.0"                  "names the version it found"
    assert_contains "$out" "install-deps.sh"        "points at the installer as the fix"

    out=$(QEMU_STUB_VERSION="6.2.0" run_mac --config "$conf" || true)
    assert_not_contains "$out" "-display"           "exits before building a command line"

    # 8.2 exactly is supported, not merely "later than".
    out=$(QEMU_STUB_VERSION="8.2.0" run_mac --config "$conf")
    assert_contains "$out" "mac99" "the floor version itself is accepted"

    # A build with an unparseable version string is far more likely to be an
    # odd distro build than a decade-old QEMU, so it warns and continues.
    out=$(QEMU_STUB_VERSION="" run_mac --config "$conf" 2>&1)
    assert_contains "$out" "mac99" "an unreadable version does not block launch"
}

test_first_run_is_retryable() {
    suite "first-run installer is retryable" || return 0

    # An installer key that is not in the database: stop, and leave no disk, or
    # the VM would never be treated as a first run again.
    local conf out
    conf=$(make_vm retry \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_retry/hdd.qcow2"' 'DEFAULT_INSTALLER="no_such_installer"')

    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "is not in the software database" "reports the unusable installer key"
    assert_file_missing "vms/_test_retry/hdd.qcow2" "a bad installer key leaves no disk"


    # A download failure must leave nothing behind. Point at an unroutable
    # host so curl fails fast without touching the network.
    rm -rf vms/_test_dl
    conf=$(make_vm dl \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_dl/hdd.qcow2"' 'DEFAULT_INSTALLER="_test_unreachable"')
    cat > iso/custom-software.json <<'JSON'
{"cds":{"_test_unreachable":{"name":"Unreachable","url":"http://127.0.0.1:1/x.iso",
"filename":"x.iso","md5":null,"architectures":["ppc"],"category":"Test"}}}
JSON
    out=$(run_mac_stderr --config "$conf")
    rm -f iso/custom-software.json

    assert_contains "$out" "Download failed" "aborts on a failed download"
    assert_file_missing "vms/_test_dl/hdd.qcow2" \
        "leaves no disk image behind, so the next run retries the installer"
}

# The m68k boot device is selected by writing a SCSI RefNum into the PRAM
# image at offset 120: RefNum = ~(id + 32), big-endian, preceded by 0xffff.
# Nothing else verifies these bytes, and the value is built with printf escape
# sequences, so a formatting slip here silently boots the wrong device.
test_pram_boot_patch() {
    suite "m68k PRAM boot patch" || return 0

    local conf out pram
    conf=$(make_vm pram \
        'ARCH="m68k"' 'MACHINE_TYPE="q800"' 'RAM_SIZE="128M"' 'HD_SIZE="2G"' \
        'PRAM_FILE="vms/_test_pram/pram.img"' 'HD_IMAGE="vms/_test_pram/hdd.qcow2"' \
        'HD_SCSI_ID=6' 'CD_SCSI_ID=3' 'SHARED_SCSI_ID=4')
    pram="vms/_test_pram/pram.img"

    # Boot from hard disk (ID 6): ~(6+32) = 0xffd9
    run_mac --config "$conf" >/dev/null
    out=$(dd if="$pram" bs=1 skip=120 count=4 2>/dev/null | od -An -tx1 | tr -s ' ' | sed 's/^ //;s/ $//')
    assert_eq "$out" "ff ff ff d9" "hard-disk boot writes the RefNum for SCSI ID 6"

    # Boot from CD (ID 3): ~(3+32) = 0xffdc
    run_mac --config "$conf" --iso "iso/software-database.json" --boot-from-cd >/dev/null
    out=$(dd if="$pram" bs=1 skip=120 count=4 2>/dev/null | od -An -tx1 | tr -s ' ' | sed 's/^ //;s/ $//')
    assert_eq "$out" "ff ff ff dc" "CD boot writes the RefNum for SCSI ID 3"

    # Byte 0 must be untouched - the patch is a 4-byte splice, not a rewrite.
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ "$(wc -c < "$pram" | tr -d ' ')" == "256" ]]; then
        pass "PRAM image stays 256 bytes after patching"
    else
        fail "PRAM image stays 256 bytes after patching" "$(wc -c < "$pram") bytes"
    fi
}

# QEMU device strings contain commas and interpolate config values. If they
# are not quoted, a config value with whitespace splits them into separate
# arguments and QEMU rejects the command line.
test_device_args_are_single_words() {
    suite "device arguments survive word splitting" || return 0

    local conf out
    conf=$(make_vm split \
        'ARCH="m68k"' 'MACHINE_TYPE="q800"' 'RAM_SIZE="128M"' 'HD_SIZE="2G"' \
        'PRAM_FILE="vms/_test_split/pram.img"' 'HD_IMAGE="vms/_test_split/hdd.qcow2"' \
        'HD_SCSI_ID=6' 'CD_SCSI_ID=3' 'SHARED_SCSI_ID=4')

    # The stub prints one argv element per line, so a whole device string
    # appearing on its own line proves it was passed as a single argument.
    out=$(run_mac --config "$conf")
    TESTS_RUN=$((TESTS_RUN + 1))
    if grep -qx 'scsi-hd,scsi-id=6,drive=hd0' <<<"$out"; then
        pass "m68k device string is one argv element"
    else
        fail "m68k device string is one argv element" \
            "$(printf '%s\n' "$out" | grep -n 'scsi-hd' | head -2)"
    fi

    conf=$(make_vm split2 \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_split2/hdd.qcow2"')
    out=$(run_mac --config "$conf")
    TESTS_RUN=$((TESTS_RUN + 1))
    if grep -qx 'ide-hd,bus=ide.0,unit=0,drive=hd0,bootindex=1' <<<"$out"; then
        pass "ppc device string is one argv element"
    else
        fail "ppc device string is one argv element" \
            "$(printf '%s\n' "$out" | grep -n 'ide-hd' | head -2)"
    fi
}

# ShellCheck is part of the contract, not just CI decoration. Run it here when
# available so a local run catches what CI would.
test_shellcheck() {
    suite "shellcheck" || return 0

    if ! command -v shellcheck >/dev/null 2>&1; then
        printf '  %s-%s skipped (shellcheck not installed)\n' "$Y" "$N"
        return 0
    fi

    local out
    TESTS_RUN=$((TESTS_RUN + 1))
    # No excludes: intentional patterns carry inline directives instead.
    # shellcheck disable=SC2046  # the file list is meant to split
    if out=$(shellcheck -S warning $(./tests/ci/shell-files.sh) 2>&1); then
        pass "clean at severity=warning with no blanket excludes"
    else
        fail "clean at severity=warning with no blanket excludes" "$(echo "$out" | head -12)"
    fi
}

test_arch_validation() {
    suite "config validation" || return 0

    local conf out
    conf=$(make_vm badarch 'ARCH="sparc"' 'HD_IMAGE="vms/_test_badarch/hdd.qcow2"')
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "unsupported ARCH" "rejects an unknown ARCH instead of falling through to PPC"

    conf=$(make_vm noarch 'HD_IMAGE="vms/_test_noarch/hdd.qcow2"')
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "does not set ARCH" "rejects a config with no ARCH"

    out=$(run_mac_stderr --config "vms/_test_nope/nope.conf")
    assert_contains "$out" "Config file not found" "reports a missing config file"
}

test_shared_disk_locking() {
    suite "shared disk locking" || return 0

    SANDBOX=$(mktemp -d)
    local disk="$SANDBOX/shared.img"
    : > "$disk"

    local conf out
    conf=$(make_vm lock \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_lock/hdd.qcow2"' "SHARED_DISK=\"$disk\"")

    out=$(run_mac --config "$conf")
    assert_contains "$out" "$disk" "attaches a free shared disk"

    # Hold the image open to stand in for a running VM.
    if command -v lsof >/dev/null 2>&1 || command -v fuser >/dev/null 2>&1; then
        exec 9<>"$disk"
        out=$(run_mac --config "$conf")
        assert_not_contains "$out" "$disk" "omits the shared disk while another process holds it"

        # On macOS mount-shared.sh needs hfsutils; without it the script dies
        # on the missing command before reaching its own in-use check, so the
        # assertion would be testing the wrong thing. Skip rather than
        # pretend, and let CI install hfsutils so this really does run there.
        if [[ "$(uname -s)" != "Darwin" ]] || command -v hmount >/dev/null 2>&1; then
            out=$(SHARED_DISK="$disk" ./mount-shared.sh 2>&1 || true)
            assert_contains "$out" "in use" "mount-shared.sh refuses to mount a disk that is in use"
        else
            printf '  %s-%s mount-shared.sh in-use check skipped (no hfsutils)\n' "$Y" "$N"
        fi
        exec 9>&-
    else
        printf '  %s-%s skipped (no lsof or fuser)\n' "$Y" "$N"
    fi
}

test_shared_disk_override() {
    suite "per-VM shared disk override" || return 0

    local out
    out=$(SHARED_DISK="vms/_test_nonexistent/shared.img" ./mount-shared.sh 2>&1 || true)
    assert_contains "$out" "vms/_test_nonexistent/shared.img" \
        "mount-shared.sh honours the SHARED_DISK override"
}

# The whole mount toolchain is stubbed, so this runs without root on any host.
# It asserts on argv: the options and the device must be separate arguments.
test_mount_shared_commands() {
    suite "mount-shared.sh command construction" || return 0

    SANDBOX=$(mktemp -d)
    local disk="$SANDBOX/shared.img"
    local log="$SANDBOX/mount.argv"
    : > "$disk"

    # Linux path: uname + OSTYPE together decide detect_os.
    cat > "$STUB_DIR/uname" <<'STUB'
#!/bin/sh
[ "$1" = "-s" ] && echo Linux || /usr/bin/uname "$@"
STUB
    cat > "$STUB_DIR/mountpoint" <<'STUB'
#!/bin/sh
exit 1
STUB
    cat > "$STUB_DIR/sudo" <<'STUB'
#!/bin/sh
[ "$1" = "-v" ] && exit 0
exec "$@"
STUB
    cat > "$STUB_DIR/mount" <<STUB
#!/bin/sh
printf '%s\n' "\$@" > "$log"
exit 0
STUB
    chmod +x "$STUB_DIR/uname" "$STUB_DIR/mountpoint" "$STUB_DIR/sudo" "$STUB_DIR/mount"

    PATH="$STUB_DIR:$PATH" OSTYPE=linux-gnu SHARED_DISK="$disk" QEMUMAC_MOUNT_POINT="$SANDBOX/mnt" \
        ./mount-shared.sh >/dev/null 2>&1

    local argv=""
    [[ -f "$log" ]] && argv=$(cat "$log")

    # The device must arrive as its own argument, not glued to -o options.
    TESTS_RUN=$((TESTS_RUN + 1))
    if grep -qx -- "$disk" <<<"$argv"; then
        pass "mount receives the disk image as a standalone argument"
    else
        fail "mount receives the disk image as a standalone argument" \
             "argv was: $(printf '%s' "$argv" | tr '\n' '|')"
    fi

    TESTS_RUN=$((TESTS_RUN + 1))
    if grep -q "gid=[0-9]*${disk}" <<<"$argv"; then
        fail "mount options are not concatenated with the device path" \
             "argv was: $(printf '%s' "$argv" | tr '\n' '|')"
    else
        pass "mount options are not concatenated with the device path"
    fi

    assert_contains "$argv" "hfsplus" "mount tries HFS+ first"

    # uid/gid must be a single -o value, still one argument.
    TESTS_RUN=$((TESTS_RUN + 1))
    if grep -qxE "loop,rw,uid=[0-9]+,gid=[0-9]+" <<<"$argv"; then
        pass "mount options form one well-shaped -o argument"
    else
        fail "mount options form one well-shaped -o argument" \
             "argv was: $(printf '%s' "$argv" | tr '\n' '|')"
    fi

    rm -f "$STUB_DIR/uname" "$STUB_DIR/mountpoint" "$STUB_DIR/sudo" "$STUB_DIR/mount"
    return 0
}

# A fake /sys/block in which loop0 is attached to $1.
fake_loop_attach() {
    local sys
    sys=$(mktemp -d)
    mkdir -p "$sys/loop0/loop"
    printf '%s\n' "$1" > "$sys/loop0/loop/backing_file"
    echo "$sys"
}

test_host_mounted_shared_disk() {
    suite "a host-mounted shared disk is never shared" || return 0

    local conf out argv sys disk sandbox
    sandbox=$(mktemp -d)
    disk="$sandbox/shared.img"
    printf 'BD' > "$disk"
    conf=$(make_vm hostmount 'ARCH="ppc"' 'HD_IMAGE="vms/_test_hostmount/hdd.qcow2"')
    sys=$(fake_loop_attach "$disk")

    echo "SHARED_DISK=\"$disk\"" >> "$conf"
    argv=$(QEMUMAC_SYSFS_BLOCK="$sys" run_mac --config "$conf")
    assert_contains "$argv" "mac99" "the VM still starts"
    assert_not_contains "$argv" "$disk" "a loop-mounted shared disk is not attached"

    out=$(QEMUMAC_SYSFS_BLOCK="$sys" SHARED_DISK="$disk" QEMUMAC_MOUNT_POINT="$sandbox/mnt" \
        ./mount-shared.sh 2>&1)
    assert_contains "$out" "in use" "mount-shared.sh refuses a disk a loop device holds"

    out=$(QEMUMAC_SYSFS_BLOCK="$sys/none" bash -c "source lib/common.sh; disk_in_use '$disk'; echo \$?")
    assert_eq "$out" "2" "without /sys/block the state is unknown, not free"

    # macOS: an image attached with hdiutil, or mounted with hfsutils.
    printf '#!/bin/sh\necho "image-path      : %s"\n' "$disk" > "$sandbox/hdiutil"
    chmod +x "$sandbox/hdiutil"
    out=$(PATH="$sandbox:$PATH" HOME="$sandbox" OSTYPE=darwin bash -c \
        "source lib/common.sh; disk_in_use '$disk'; echo \$?")
    assert_eq "$out" "0" "an hdiutil-attached image is in use"
    printf '#!/bin/sh\nexit 0\n' > "$sandbox/hdiutil"
    out=$(PATH="$sandbox:$PATH" HOME="$sandbox" OSTYPE=darwin bash -c \
        "source lib/common.sh; disk_in_use '$disk'; echo \$?")
    assert_eq "$out" "1" "an image nothing has attached is free on macOS"
    # ~/.hcwd as hfsutils 3.2.6 writes it: the current volume's number, then
    # name, date, path, partition and folder, separated by tabs.
    local held="source lib/common.sh; disk_in_use '$disk'; echo \$?"
    printf '0\nShared\t1798093893\t%s\t0\t:\n' "$disk" > "$sandbox/.hcwd"
    out=$(PATH="$sandbox:$PATH" HOME="$sandbox" OSTYPE=darwin bash -c "$held")
    assert_eq "$out" "0" "an hmount-ed image is in use"
    printf -- '-1\nOther\t1798093893\t%s\t0\t:\n' "$sandbox/other.img" > "$sandbox/.hcwd"
    out=$(PATH="$sandbox:$PATH" HOME="$sandbox" OSTYPE=darwin bash -c "$held")
    assert_eq "$out" "1" "another hfsutils volume does not make it busy"
    printf '%s\n' "$disk" > "$sandbox/.hcwd"
    out=$(PATH="$sandbox:$PATH" HOME="$sandbox" OSTYPE=darwin bash -c "$held")
    assert_eq "$out" "2" "a list in an unknown form is unknown, not free"
    printf -- '-1\n%s\n' "$disk" > "$sandbox/.hcwd"
    out=$(PATH="$sandbox:$PATH" HOME="$sandbox" OSTYPE=darwin bash -c "$held")
    assert_eq "$out" "2" "so is a volume line in an unknown form"

    # An lsof that fails says nothing about the disk.
    printf '#!/bin/sh\necho "lsof: cannot read the process table" >&2\nexit 1\n' > "$sandbox/lsof"
    chmod +x "$sandbox/lsof"
    out=$(PATH="$sandbox:$PATH" bash -c "source lib/common.sh; disk_in_use '$disk'; echo \$?")
    assert_eq "$out" "2" "an lsof error is unknown, not free"

    rm -rf "$sandbox" "$sys"
}

test_already_running() {
    suite "a running VM is not started again" || return 0

    local dir="vms/_test_running" conf out before after holder
    conf=$(make_vm running 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"")
    : > "$dir/hdd.qcow2"
    printf 'untouched-pram' > "$dir/pram.img"
    : > "$dir/monitor.sock"

    # Stands in for the running QEMU: a process holding the disk open.
    sleep 30 9<"$dir/hdd.qcow2" &
    holder=$!

    before=$(cksum < "$dir/pram.img")
    out=$(run_mac_stderr --config "$conf" --boot-from-cd)
    after=$(cksum < "$dir/pram.img")
    kill "$holder" 2>/dev/null
    wait "$holder" 2>/dev/null

    assert_contains "$out" "already running" "a second start is refused"
    assert_eq "$after" "$before" "the running VM's PRAM is not touched"
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -e "$dir/monitor.sock" ]]; then pass "the running VM's monitor socket stays"
    else fail "the running VM's monitor socket stays"; fi
}

test_nothing_left_after_failure() {
    suite "a failed first run leaves no disk" || return 0

    local conf dir="vms/_test_fail" broken
    conf=$(make_vm fail 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"" \
        "PRAM_FILE=\"$dir/no-dir-here/pram.img\"")
    : > "$dir/no-dir-here"          # so the PRAM cannot be created
    run_mac --config "$conf" >/dev/null
    assert_file_missing "$dir/hdd.qcow2" "no disk after the PRAM step fails"

    broken=$(mktemp -d)
    conf=$(make_vm fail 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"" \
        "SHARED_DISK=\"$broken/shared.img\"")
    cp "$STUB_DIR"/qemu-system-* "$broken/"
    printf '#!/bin/sh\nfor a in "$@"; do case "$a" in *hdd.qcow2) : > "$a" ;; esac; done\nexit 1\n' \
        > "$broken/qemu-img"
    chmod +x "$broken/qemu-img"
    printf 'BD' > "$broken/shared.img"   # so the hard disk is what fails
    PATH="$broken:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$broken/none" \
        ./run-mac.sh --config "$conf" >/dev/null 2>&1
    assert_file_missing "$dir/hdd.qcow2" "a half-made disk is removed when qemu-img fails"
    rm -rf "$broken"
}

test_first_boot_help() {
    suite "first-boot instructions" || return 0

    local conf out
    conf=$(make_vm first 'ARCH="ppc"' 'HD_IMAGE="vms/_test_first/hdd.qcow2"')
    out=$(run_mac_stderr --config "$conf" --iso iso/software-database.json --boot-from-cd)
    assert_contains "$(tail -n 8 <<<"$out")" "Initialise the hard disk" \
        "they are printed just before QEMU starts"
    printf 'system' > vms/_test_first/hdd.qcow2
    out=$(run_mac_stderr --config "$conf")
    assert_not_contains "$out" "hard disk is empty" "and only on the first boot"

    # Two blank disks look alike in an installer: their sizes are given.
    printf 'installer' > iso/_test_cd.iso
    truncate_disk=$(mktemp -d)/shared.img
    dd if=/dev/zero of="$truncate_disk" bs=1048576 count=3 2>/dev/null
    conf=$(make_vm sizes 'ARCH="ppc"' 'HD_IMAGE="vms/_test_sizes/hdd.qcow2"' 'HD_SIZE="7G"' \
        "SHARED_DISK=\"$truncate_disk\"")
    out=$(run_mac_stderr --config "$conf" --iso iso/_test_cd.iso --boot-from-cd)
    assert_contains "$out" "the hard disk is the 7G one, the 3M one is the shared disk" \
        "the two disks are told apart by size"
    rm -rf iso/_test_cd.iso "$(dirname "$truncate_disk")"
}

# printed <text>: the first command in it, exactly as it was printed.
printed() {
    grep -o "$1.*\$" | head -n1
}

# Every command the scripts advise is run here just as printed.
test_printed_commands() {
    suite "printed commands work as printed" || return 0

    local out cmd conf box dir="vms/_test printed"
    out=$(run_mac_stderr --create-config "_test printed" --arch ppc)
    cmd=$(printed '\./run-mac\.sh --config' <<<"$out")
    assert_contains "$(run_mac_stderr --config "$dir/_test printed.conf")" "installer" \
        "a VM with no installer says so"
    out=$(PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" bash -c "$cmd" 2>/dev/null)
    assert_contains "$out" "_test printed/hdd.qcow2" "the command after --create-config starts that VM"
    assert_contains "$(run_mac --config "_test printed")" "_test printed/hdd.qcow2" "so does its bare name"

    rm -f "$dir/hdd.qcow2"
    out=$(run_mac_stderr --config "$dir/_test printed.conf")
    cmd=$(printed '\./run-mac\.sh --config' <<<"$out")
    printf 'installer' > CD.iso
    out=$(PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" bash -c "$cmd" 2>/dev/null)
    assert_contains "$out" "CD.iso" "the advice for an empty disk attaches the CD"
    assert_contains "$out" "drive=cd0,bootindex=1" "and boots from it"
    rm -rf CD.iso "$dir"

    box=$(tool_dir)
    cp -R run-mac.sh install-deps.sh iso-downloader.sh lib iso "$box/"
    out=$(cd "$box" && ./run-mac.sh </dev/null 2>&1)
    cmd=$(printed '\./run-mac\.sh --create-config' <<<"$out")
    (cd "$box" && printf '2\n1\n1\n\n' | PATH="$STUB_DIR:$PATH" bash -c "$cmd" >/dev/null 2>&1)
    assert_eq "$(ls "$box/vms")" "my_mac" "the command offered when there is no VM makes one"

    # What the installer is told to do is parsed by the installer itself.
    sed '$d' "$box/install-deps.sh" > "$box/parse.sh"
    printf 'local METHOD= INSTALL_TYPE= 2>/dev/null\nMETHOD= INSTALL_TYPE=\nparse_args "$@"\necho "$METHOD $INSTALL_TYPE"\n' \
        > "$box/call.sh"
    stub "$box/qemu-system-ppc" 'echo "QEMU emulator version 7.2.0"'
    conf=$(make_vm old 'ARCH="ppc"' 'HD_IMAGE="vms/_test_old/hdd.qcow2"')
    out=$(PATH="$box:$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$box/none" ./run-mac.sh --config "$conf" 2>&1)
    cmd=$(printed '\./install-deps\.sh' <<<"$out")
    cmd=${cmd#./install-deps.sh }
    assert_eq "$(cd "$box" && bash -c "set -- $cmd; source ./parse.sh; METHOD= INSTALL_TYPE=; parse_args \"\$@\"; echo \$METHOD \$INSTALL_TYPE" 2>&1)" \
        "stable local" "the advice for an old QEMU is what the installer takes"

    conf=$(make_vm radeon 'ARCH="ppc"' 'HD_IMAGE="vms/_test_radeon/hdd.qcow2"' 'DISPLAY_GPU="radeon9700"')
    stub "$box/uname" 'echo Darwin'
    stub "$box/qemu-system-ppc" 'echo "QEMU emulator version 9.0.0"'
    out=$(PATH="$box:$STUB_DIR:$PATH" OSTYPE=darwin QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" \
        ./run-mac.sh --config "$conf" 2>&1)
    cmd=$(printed '\./install-deps\.sh' <<<"$out")
    cmd=${cmd#./install-deps.sh }
    assert_eq "$(cd "$box" && bash -c "set -- $cmd; source ./parse.sh; METHOD= INSTALL_TYPE=; parse_args \"\$@\"; echo \$METHOD \$INSTALL_TYPE" 2>&1)" \
        "radeon local" "so is the advice for a missing Radeon build"

    # install-deps.sh's next steps.
    cp -R mount-shared.sh "$box/"
    out=$(cd "$box" && bash -c 'source ./parse.sh >/dev/null 2>&1
        install_runtime_dependencies() { :; }; install_qemu_from_packages() { :; }
        verify_installation() { :; }; main --method packages' 2>&1)
    assert_contains "$out" "./run-mac.sh --create-config my-vm" "the next steps are given"
    rm -rf "$box/vms"
    (cd "$box" && printf '2\n1\n1\n\n' | PATH="$STUB_DIR:$PATH" ./run-mac.sh --create-config my-vm >/dev/null 2>&1)
    assert_eq "$(ls "$box/vms")" "my-vm" "the last step makes that VM"
    for cmd in ./run-mac.sh ./iso-downloader.sh; do
        out=$(cd "$box" && PATH="$STUB_DIR:$PATH" $cmd </dev/null 2>&1)
        assert_contains "$out" "Exiting" "$cmd opens its menu"
    done
    rm -rf "$box" vms/_test_old vms/_test_radeon
}

# An installer that leaves a QEMU too old to use has not succeeded.
test_install_old_qemu() {
    suite "installing a QEMU that is too old" || return 0

    local box out status=0
    box=$(tool_dir)
    cp -R install-deps.sh lib "$box/"
    local name
    for name in m68k ppc img; do
        stub "$box/qemu-system-$name" 'case "$1" in --version) echo "QEMU emulator version 7.2.0" ;; esac'
    done
    mv "$box/qemu-system-img" "$box/qemu-img"
    sed '$d' "$box/install-deps.sh" > "$box/lib.sh"
    out=$(cd "$box" && PATH="$box:$PATH" bash -c 'source ./lib.sh
        install_runtime_dependencies() { :; }; install_qemu_from_packages() { :; }
        main --method packages' 2>&1) || status=$?
    assert_eq "$status" "1" "the installer fails"
    assert_contains "$out" "./install-deps.sh --method stable --location local" "and gives the next step"
    assert_not_contains "$out" "Installation Complete" "and does not claim to be done"
    rm -rf "$box"
}

test_config_lines() {
    suite "a config line that cannot be a setting is refused" || return 0

    local conf out line
    for line in 'HD_SIZE = "40G"' 'HD_SIZ="40G"' 'HD_SIZE="40G" RAM_SIZE="1G"' 'DESCRIPTION=Mac OS' \
        'DESCRIPTION="open' 'HD_SIZE="40G"; rm -rf /nowhere' 'echo hello' 'HD_SIZE="20"' 'SHARED_DISK_SIZE="512"' \
        'RAM_SIZE="128"'; do
        conf=$(make_vm line 'ARCH="ppc"' 'HD_IMAGE="vms/_test_line/hdd.qcow2"' "$line")
        out=$(run_mac_stderr --config "$conf")
        case "$line" in
            'HD_SIZE="20"'|SHARED*|'RAM_SIZE="128"') assert_contains "$out" "is not a valid value" "a size needs a unit: $line" ;;
            HD_SIZ=*) assert_contains "$out" "line 3: unknown setting HD_SIZ " "refused with its line: $line" ;;
            *) assert_contains "$out" "line 3 is not NAME" "refused with its line: $line" ;;
        esac
        assert_file_missing vms/_test_line/hdd.qcow2 "and no disk is made"
    done
    printf 'ARCH="ppc"\r\n' > "$conf"
    assert_contains "$(run_mac_stderr --config "$conf")" "line 1 ends as Windows lines do" "Windows line endings are named"

    conf=$(make_vm line '# a comment' '' '  export ARCH=ppc  # trailing' 'HD_IMAGE=vms/_test_line/hdd.qcow2;' \
        "DESCRIPTION='It'\\''s \"here\" \$x'" 'MAC_ADDRESS="08:00:07:00:00:01" # note' 'SSH_PORT=')
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "Starting QEMU" "the ordinary ways of writing a setting are taken"
    rm -rf vms/_test_line

    out=$(run_mac_stderr --create-config two-lines --arch ppc --description $'one\ntwo')
    assert_contains "$out" "must be one line" "a description cannot write a second config line"
    assert_file_missing vms/two-lines "and no VM is made"
}

test_minimal_config() {
    suite "a config with only ARCH and HD_IMAGE" || return 0

    local conf argv out
    conf=$(make_vm min68k 'ARCH="m68k"' 'HD_IMAGE="vms/_test_min68k/hdd.qcow2"')
    argv=$(run_mac --config "$conf")
    assert_contains "$argv" "q800,audiodev=audio0" "m68k gets the default machine"
    assert_contains "$argv" "128M" "m68k gets the default RAM"
    assert_contains "$argv" "file=vms/_test_min68k/pram.img" "the PRAM goes beside the disk"
    assert_contains "$argv" "scsi-hd,scsi-id=6,drive=hd0" "the default SCSI ID is used"

    conf=$(make_vm minppc 'ARCH="ppc"' 'HD_IMAGE="vms/_test_minppc/hdd.qcow2"')
    argv=$(run_mac --config "$conf")
    assert_contains "$argv" "mac99,via=pmu" "ppc gets the default machine"
    assert_contains "$argv" "512M" "ppc gets the default RAM"

    conf=$(make_vm nodisk 'ARCH="ppc"')
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "nodisk.conf' does not set HD_IMAGE" "a missing HD_IMAGE names file and setting"
    assert_not_contains "$out" "unbound variable" "no raw bash error"

    conf=$(make_vm badid 'ARCH="m68k"' 'HD_IMAGE="vms/_test_badid/hdd.qcow2"' 'HD_SCSI_ID="six"')
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" 'HD_SCSI_ID="six" is not a valid value' "a bad SCSI ID is rejected"

    printf 'iso' > "iso/_test_a,b.iso"
    conf=$(make_vm comma 'ARCH="ppc"' 'HD_IMAGE="vms/_test_comma/hdd.qcow2"')
    argv=$(run_mac --config "$conf" --iso "iso/_test_a,b.iso")
    assert_contains "$argv" "/iso/_test_a,,b.iso," "a comma in a path is doubled for QEMU"
    rm -f "iso/_test_a,b.iso"
}

test_create_config() {
    suite "--create-config" || return 0

    local conf="vms/_test_new/_test_new.conf" out argv
    # shellcheck disable=SC2016  # the $(...) must stay literal: it is the test
    local nasty='Matt'\''s "best" $(touch PWNED) `id`'

    out=$(./run-mac.sh --create-config _test_bad/name 2>&1)
    assert_contains "$out" "A VM name may use" "a name with a slash is rejected"

    ./run-mac.sh --create-config _test_new --arch ppc --description "$nasty" </dev/null >/dev/null 2>&1
    out=$(bash -c "source '$conf'; printf '%s' \"\$DESCRIPTION\"")
    assert_eq "$out" "$nasty" "the description comes back exactly, without running anything"
    assert_file_missing "PWNED" "nothing in the description is executed"
    argv=$(run_mac --config "$conf")
    assert_contains "$argv" "mac99,via=pmu" "the created VM starts"

    out=$(./run-mac.sh --create-config _test_x --arch m68k --installer nope </dev/null 2>&1)
    assert_contains "$out" "No m68k installer called 'nope'" "an unknown installer is rejected"
    assert_file_missing "vms/_test_x/_test_x.conf" "and nothing is created"

    # Menus: architecture ppc (2), Back (from the installer list), m68k (1),
    # no installer (1), then the description.
    rm -rf vms/_test_menu
    local back
    back=$(installer_back_number ppc)
    printf '2\n%s\n1\n1\nFrom the menus\n' "$back" \
        | ./run-mac.sh --create-config _test_menu >/dev/null 2>&1
    out=$(cat vms/_test_menu/_test_menu.conf 2>/dev/null)
    assert_contains "$out" 'ARCH="m68k"' "Back returns to the architecture menu"
    assert_contains "$out" 'DESCRIPTION="From the menus"' "the menu route writes the description"
    assert_not_contains "$out" "DEFAULT_INSTALLER" "None means no installer"
}

# The number of "Back" in the installer menu: None, the installers, Back.
installer_back_number() {
    jq -r --arg a "$1" '[.cds[] | select(.category == "Operating Systems"
        and (.architectures // [] | index($a)))] | length + 2' \
        iso/software-database.json
}

test_download_verification() {
    suite "downloads are verified" || return 0

    local box out good
    box=$(mktemp -d)
    mkdir -p "$box/out" "$box/nomd5"
    printf 'payload' > "$box/src"
    good=$(bash -c "source lib/common.sh; compute_md5 '$box/src'")
    local get="source lib/common.sh; download_and_place_file 'file://$box/src'"

    out=$(bash -c "$get 00000000000000000000000000000000 '$box/out/a.iso' a.iso" 2>&1)
    assert_contains "$out" "Checksum mismatch" "a wrong checksum stops the download"
    assert_eq "$(ls -A "$box/out")" "" "nothing, not even a temp file, is left"

    out=$(bash -c "source lib/common.sh; compute_md5() { return 1; }
download_and_place_file 'file://$box/src' $good '$box/out/a.iso' a.iso" 2>&1)
    assert_contains "$out" "Cannot verify" "no checksum tool stops the download"
    assert_eq "$(ls -A "$box/out")" "" "nothing is installed unverified"

    bash -c "$get $good '$box/out/a.iso' a.iso" >/dev/null 2>&1
    assert_eq "$(cat "$box/out/a.iso" 2>/dev/null)" "payload" "a good download is installed"

    printf 'damaged' > "$box/out/a.iso"
    out=$(bash -c "$get $good '$box/out/a.iso' a.iso" 2>&1)
    assert_contains "$out" "does not match" "a damaged existing file is not accepted"
    assert_eq "$(cat "$box/out/a.iso")" "damaged" "and it is not deleted"

    # Interrupted part way: the temp file goes.
    printf '#!/bin/sh\nwhile [ $# -gt 1 ]; do [ "$1" = -o ] && : > "$2"; shift; done\nkill -TERM $PPID\n' \
        > "$box/nomd5/curl"
    chmod +x "$box/nomd5/curl"
    rm -f "$box/out/a.iso"
    PATH="$box/nomd5:$PATH" bash -c "$get $good '$box/out/a.iso' a.iso" >/dev/null 2>&1
    assert_eq "$(ls -A "$box/out")" "" "an interrupted download leaves nothing"

    rm -rf "$box"
}

test_downloader_flags() {
    suite "iso-downloader.sh without menus" || return 0

    local out
    out=$(./iso-downloader.sh --list 2>&1)
    assert_contains "$out" "macos_x_tiger" "--list shows item keys"
    out=$(./iso-downloader.sh --get no_such_item 2>&1)
    assert_contains "$out" "No item 'no_such_item'" "--get rejects an unknown key"

    printf 'data' > roms/_test_src
    cat > iso/custom-software.json <<EOF
{"cds":{},"roms":{"_test_rom":{"name":"Test ROM","filename":"_test_placed.rom",
"url":"file://$REPO_ROOT/roms/_test_src","md5":null}}}
EOF
    ./iso-downloader.sh --get _test_rom >/dev/null 2>&1
    assert_eq "$(cat roms/_test_placed.rom 2>/dev/null)" "data" "--get downloads one item"
    rm -f iso/custom-software.json roms/_test_src roms/_test_placed.rom
}

test_unknown_options() {
    suite "unknown options are rejected" || return 0

    local script out
    for script in run-mac.sh iso-downloader.sh install-deps.sh mount-shared.sh; do
        out=$(./"$script" --no-such-option </dev/null 2>&1)
        assert_contains "$out" "Unknown option: --no-such-option" "$script rejects an unknown option"
    done
    out=$(./mount-shared.sh --umount 2>&1)
    assert_contains "$out" "Unknown option" "a mistyped --unmount does not mount"
    out=$(./run-mac.sh --config 2>&1)
    assert_contains "$out" "--config needs a value" "a missing value is explained"
}

test_unformatted_shared_disk() {
    suite "mounting an unformatted shared disk" || return 0

    local box out
    box=$(mktemp -d)
    dd if=/dev/zero of="$box/shared.img" bs=1024 count=8 2>/dev/null
    printf '#!/bin/sh\n[ "$1" = "-v" ] && exit 0\necho "mount: wrong fs type" >&2\nexit 32\n' > "$box/sudo"
    chmod +x "$box/sudo"
    out=$(PATH="$box:$PATH" OSTYPE=linux-gnu SHARED_DISK="$box/shared.img" \
        QEMUMAC_MOUNT_POINT="$box/mnt" ./mount-shared.sh 2>&1)
    assert_contains "$out" "not formatted yet" "the real cause is given"
    assert_not_contains "$out" "hfsprogs" "and not a missing package"
    rm -rf "$box"
}

# The host-side write guard is shared by mount-shared.sh and iso-downloader.sh.
# iso-downloader.sh used a plain `if disk_in_use ...`, which reads the "cannot
# tell" status 2 as false and would have written underneath a running VM.
test_shared_disk_write_guard() {
    suite "shared disk write guard" || return 0

    local sandbox out
    sandbox=$(mktemp -d)
    : > "$sandbox/disk.img"

    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c "source lib/common.sh
command_exists() { return 1; }
if shared_disk_is_writable '$sandbox/disk.img' 2>/dev/null; then echo proceed; else echo refuse; fi")
    if [[ "$out" == "refuse" ]]; then
        pass "guard refuses when it cannot tell (no lsof or fuser)"
    else
        fail "guard refuses when it cannot tell (no lsof or fuser)" "got '${out}'"
    fi

    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c "source lib/common.sh
disk_in_use() { return 0; }
if shared_disk_is_writable '$sandbox/disk.img' 2>/dev/null; then echo proceed; else echo refuse; fi")
    if [[ "$out" == "refuse" ]]; then
        pass "guard refuses while the disk is held open"
    else
        fail "guard refuses while the disk is held open" "got '${out}'"
    fi

    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c "source lib/common.sh
disk_in_use() { return 1; }
if shared_disk_is_writable '$sandbox/disk.img' 2>/dev/null; then echo proceed; else echo refuse; fi")
    if [[ "$out" == "proceed" ]]; then
        pass "guard proceeds when the disk is free"
    else
        fail "guard proceeds when the disk is free" "got '${out}'"
    fi

    rm -rf "$sandbox"
}

# Anything that can die() must do so before the disk image exists: a failed run
# must leave nothing behind.
test_no_disk_before_validation() {
    suite "nothing is created before validation can fail" || return 0

    local conf out
    conf=$(make_vm badiso \
        'ARCH="m68k"' 'MACHINE_TYPE="q800"' 'RAM_SIZE="128M"' 'HD_SIZE="2G"' \
        'PRAM_FILE="vms/_test_badiso/pram.img"' \
        'HD_IMAGE="vms/_test_badiso/hdd.qcow2"' \
        'HD_SCSI_ID=6' 'CD_SCSI_ID=3')

    out=$(run_mac_stderr --config "$conf" --iso "iso/_test_missing.iso")
    assert_contains "$out" "not found" "a missing --iso is rejected"
    assert_file_missing "vms/_test_badiso/hdd.qcow2" \
        "no disk image is created when the ISO is missing"
    assert_file_missing "vms/_test_badiso/pram.img" \
        "no PRAM file is created when the ISO is missing"

    # Same VM, valid media: the disk must now appear, proving the check moved
    # rather than the whole branch being skipped.
    : > "iso/_test_present.iso"
    run_mac --config "$conf" --iso "iso/_test_present.iso" >/dev/null 2>&1
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -f "vms/_test_badiso/hdd.qcow2" ]]; then
        pass "the disk image is still created when the ISO is valid"
    else
        fail "the disk image is still created when the ISO is valid"
    fi
    rm -f "iso/_test_present.iso"
}

# On a first run an explicit --iso must win over DEFAULT_INSTALLER, or the VM
# boots something the user never asked for.
test_explicit_iso_beats_default_installer() {
    suite "explicit --iso overrides DEFAULT_INSTALLER" || return 0

    local conf out
    conf=$(make_vm isowins \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_isowins/hdd.qcow2"' \
        'DEFAULT_INSTALLER="_test_installer"')

    local_installer _test_installer
    : > "iso/_test_mine.iso"
    out=$(run_mac --config "$conf" --iso "iso/_test_mine.iso")
    assert_contains "$out" "iso/_test_mine.iso" "the ISO passed on the command line is attached"
    assert_not_contains "$out" "_test_installer.iso" \
        "the default installer does not replace an explicit --iso"

    # And with no --iso the default installer must still be used, so the
    # override cannot have disabled first-run setup altogether.
    rm -rf vms/_test_isowins/hdd.qcow2
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "first-run installer" \
        "the default installer still runs when no --iso is given"

    rm -f "iso/_test_mine.iso" iso/custom-software.json "iso/_test_installer.iso" src.iso
}

# download_and_place_file must never report success without leaving a file at
# dest_path - run-mac.sh treats its success as "installer media is ready".
test_download_extraction_failures() {
    suite "download/extract failure handling" || return 0

    local sandbox out
    sandbox=$(mktemp -d)

    # A zip whose contents do not match the database's `filename`.
    mkdir -p "$sandbox/src"
    : > "$sandbox/src/actual-name.iso"
    (cd "$sandbox/src" && zip -q ../archive.zip actual-name.iso)

    # Drive the real function with a local file:// URL so no network is needed.
    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c "
cd '$REPO_ROOT'
source lib/common.sh
download_and_place_file 'file://$sandbox/archive.zip' '' '$sandbox/out.iso' 'wrong-name.iso'
" 2>&1)
    if [[ -f "$sandbox/out.iso" ]]; then
        fail "a zip missing the expected file does not install anything" \
             "out.iso was created anyway"
    else
        pass "a zip missing the expected file does not install anything"
    fi

    assert_contains "$out" "actual-name.iso" \
        "the error lists what the archive really contains"

    # The matching case must still work.
    TESTS_RUN=$((TESTS_RUN + 1))
    bash -c "
cd '$REPO_ROOT'
source lib/common.sh
download_and_place_file 'file://$sandbox/archive.zip' '' '$sandbox/good.iso' 'actual-name.iso'
" >/dev/null 2>&1
    if [[ -f "$sandbox/good.iso" ]]; then
        pass "a zip containing the expected file installs correctly"
    else
        fail "a zip containing the expected file installs correctly"
    fi

    rm -rf "$sandbox"
}

# An unresolved selection must not reach curl as the string "null".
test_downloader_guards() {
    suite "downloader input validation" || return 0

    # Strip the trailing `main "$@"` so the functions can be driven directly.
    local lib out
    lib=$(mktemp)
    sed '$d' iso-downloader.sh > "$lib"

    out=$(bash -c "set -euo pipefail
cd '$REPO_ROOT'
source '$lib'
db=\$(load_software_db)
download_file \"\$db\" ''" 2>&1)
    assert_contains "$out" "No item selected" "an empty selection is rejected with a clear message"
    assert_not_contains "$out" "resolve host" "an empty selection never reaches curl"

    out=$(bash -c "set -euo pipefail
cd '$REPO_ROOT'
source '$lib'
db=\$(load_software_db)
download_file \"\$db\" \"\$(printf 'bogus_key\tBogus\tdesc\tcd')\"" 2>&1)
    assert_contains "$out" "not in the software database" "an unknown key is reported by name"
    assert_not_contains "$out" "resolve host" "an unknown key never reaches curl"

    rm -f "$lib"
}

# The Linux shared-disk delivery path had no coverage at all. It calls
# mount-shared.sh by path (not via PATH), so it is exercised in a sandbox repo
# whose mount-shared.sh is a recording stub. That covers the orchestration and
# both failure paths on any host; the real loop mount is a separate CI job,
# since it needs root and kernel hfsplus.
test_shared_delivery_linux() {
    suite "Linux shared-disk delivery" || return 0

    local sandbox mountpoint out
    sandbox=$(mktemp -d)
    mountpoint="$sandbox/mnt"
    mkdir -p "$sandbox/lib" "$mountpoint"
    cp lib/common.sh lib/disk-lock.sh lib/shared-disk.sh "$sandbox/lib/"

    : > "$sandbox/shared.img"
    printf '#!/bin/sh\n[ "$1" = "-s" ] && echo Linux\n' > "$sandbox/uname"
    printf '#!/bin/sh\nexit 1\n' > "$sandbox/mountpoint"
    chmod +x "$sandbox/uname" "$sandbox/mountpoint"

    # Recording stub: logs how it was called and succeeds.
    cat > "$sandbox/mount-shared.sh" <<STUB
#!/bin/sh
echo "mount-shared.sh \$*" >> "$sandbox/calls.log"
exit 0
STUB
    chmod +x "$sandbox/mount-shared.sh"

    cat > "$sandbox/runner.sh" <<STUB
set -euo pipefail
cd "$sandbox"
source lib/common.sh
source lib/shared-disk.sh
SHARED_DISK="$sandbox/shared.img"
SHARED_MOUNT_POINT="$mountpoint"
put_on_shared_disk "\$1" "\$2"
STUB

    # Happy path: file is delivered, disk mounted then released.
    printf 'payload' > "$sandbox/payload.bin"
    local run="env PATH=$sandbox:$PATH OSTYPE=linux-gnu bash $sandbox/runner.sh"
    out=$($run "$sandbox/payload.bin" "MyApp" 2>&1)

    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -f "$mountpoint/MyApp" ]]; then
        pass "the downloaded file is delivered onto the shared disk"
    else
        fail "the downloaded file is delivered onto the shared disk" "$out"
    fi

    assert_contains "$(cat "$sandbox/calls.log")" "mount-shared.sh -u" \
        "the shared disk is released after delivery"
    assert_eq "$(cat "$sandbox/payload.bin")" "payload" "the file that was copied is left alone"

    # A copy that fails must release the disk and leave no half file.
    : > "$sandbox/calls.log"
    printf '#!/bin/sh\nfor last; do :; done\n: > "$last"\nexit 1\n' > "$sandbox/cp"
    chmod +x "$sandbox/cp"
    printf 'payload' > "$sandbox/payload3.bin"
    out=$($run "$sandbox/payload3.bin" "Full" 2>&1)
    assert_contains "$(cat "$sandbox/calls.log")" "mount-shared.sh -u" "a failed copy releases the disk"
    assert_not_contains "$out" "Copied to" "a failed copy does not report success"
    assert_eq "$(ls -A "$mountpoint")" "MyApp" "no half file stays on the disk"
    rm -f "$sandbox/cp"

    # Mount failure: must not leave the temp file, and must not claim success.
    cat > "$sandbox/mount-shared.sh" <<'STUB'
#!/bin/sh
[ "$1" = "-u" ] && exit 0
exit 1
STUB
    chmod +x "$sandbox/mount-shared.sh"
    printf 'payload' > "$sandbox/payload2.bin"
    out=$($run "$sandbox/payload2.bin" "Other" 2>&1)

    assert_contains "$out" "Failed to mount" "a failed mount is reported"
    assert_not_contains "$out" "Copied to" "a failed mount does not report success"
    assert_file_missing "$mountpoint/Other" "nothing is delivered when the mount fails"

    rm -rf "$sandbox"
}

# QEMU defaults to ALSA on Linux. With no sound card the Quadra's Apple Sound
# Chip fails to initialise and QEMU segfaults instead of degrading, so a
# headless Linux host could not start a VM at all. The backend is now always
# chosen explicitly.
test_audio_backend() {
    suite "audio backend selection" || return 0

    local conf out
    conf=$(make_vm audio \
        'ARCH="m68k"' 'MACHINE_TYPE="q800"' 'RAM_SIZE="128M"' 'HD_SIZE="2G"' \
        'PRAM_FILE="vms/_test_audio/pram.img"' 'HD_IMAGE="vms/_test_audio/hdd.qcow2"' \
        'HD_SCSI_ID=6' 'CD_SCSI_ID=3')

    out=$(run_mac --config "$conf")
    assert_contains "$out" "q800,audiodev=audio0" "the machine is wired to an explicit audiodev"
    assert_contains "$out" "id=audio0"            "an -audiodev is always supplied"

    # An explicit backend must win, so a user on an odd setup can force it.
    echo 'AUDIO_BACKEND="none"' >> "$conf"
    out=$(run_mac --config "$conf")
    assert_contains "$out" "none,id=audio0" "AUDIO_BACKEND overrides the auto-detected backend"

    # A Linux host with no sound card must resolve to "none", never ALSA -
    # that is the combination that crashed QEMU.
    cat > "$STUB_DIR/uname" <<'STUB'
#!/bin/sh
[ "$1" = "-s" ] && echo Linux || /usr/bin/uname "$@"
STUB
    chmod +x "$STUB_DIR/uname"
    conf=$(make_vm audio2 \
        'ARCH="m68k"' 'MACHINE_TYPE="q800"' 'RAM_SIZE="128M"' 'HD_SIZE="2G"' \
        'PRAM_FILE="vms/_test_audio2/pram.img"' 'HD_IMAGE="vms/_test_audio2/hdd.qcow2"' \
        'HD_SCSI_ID=6' 'CD_SCSI_ID=3')
    # PATH without pactl, and no /proc/asound on a macOS dev box, is exactly
    # the soundless-Linux case.
    out=$(OSTYPE=linux-gnu PATH="$STUB_DIR:/usr/bin:/bin" QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" \
        ./run-mac.sh --config "$conf" 2>/dev/null)
    if [[ -r /proc/asound/cards ]]; then
        printf '  %s-%s soundless-Linux case skipped (this host has a sound card)\n' "$Y" "$N"
    else
        assert_contains "$out" "none,id=audio0" "a Linux host with no sound card selects no audio"
        assert_not_contains "$out" "alsa,id=audio0" "never falls back to ALSA without a card"
    fi
    rm -f "$STUB_DIR/uname"

}

test_script_hygiene() {
    suite "script hygiene" || return 0


    local f out
    while IFS= read -r f; do
        TESTS_RUN=$((TESTS_RUN + 1))
        if out=$(/bin/bash -n "$f" 2>&1); then
            pass "$f parses under the system bash ($(/bin/bash --version | head -1 | grep -o '[0-9]\+\.[0-9]\+' | head -1))"
        else
            fail "$f parses under the system bash" "$out"
        fi
    done < <(./tests/ci/shell-files.sh)

    # bash 3.2 is what macOS ships, so bash 4+ only syntax must not appear.
    # The test suite is scanned too: a dev box with Homebrew bash 5 first on
    # PATH never exercises 3.2.
    # Now that tests/ is in scope these greps can match their own pattern
    # strings and comments, so drop comment lines and the checker lines here.
    local scan_files
    scan_files=$(./tests/ci/shell-files.sh | tr '\n' ' ')
    local self='grep -nE|:[[:space:]]*#'

    TESTS_RUN=$((TESTS_RUN + 1))
    # shellcheck disable=SC2086  # the file list is meant to split
    if out=$(grep -nE 'local -n|declare -n|mapfile|readarray' -- $scan_files 2>/dev/null \
             | grep -vE "$self"); then
        fail "no bash 4+ only constructs" "$out"
    else
        pass "no bash 4+ only constructs"
    fi

    # `source <(cmd)` / `. <(cmd)` silently defines nothing under bash 3.2:
    # the process substitution is gone before source reads it. Redirect to a
    # temp file and source that instead.
    TESTS_RUN=$((TESTS_RUN + 1))
    # shellcheck disable=SC2086  # the file list is meant to split
    if out=$(grep -nE '(^|[^a-zA-Z_])(source|\.)[[:space:]]+<\(' -- $scan_files 2>/dev/null \
             | grep -vE "$self"); then
        fail "no process-substitution sourcing - unsupported in bash 3.2" "$out"
    else
        pass "no process-substitution sourcing - unsupported in bash 3.2"
    fi
}

test_shell_file_list() {
    suite "the list of shell scripts" || return 0

    local f

    # tests/shell-files.txt drives shellcheck, the bash 3.2 parse check and
    # the scans above. A script missing from it is silently unchecked.
    TESTS_RUN=$((TESTS_RUN + 1))
    local unlisted
    unlisted=$(comm -23 \
        <(ls ./*.sh lib/*.sh tests/*.sh tests/ci/*.sh 2>/dev/null | sed 's|^\./||' | sort) \
        <(./tests/ci/shell-files.sh | sort))
    if [[ -z "$unlisted" ]]; then
        pass "every shell script is listed in tests/shell-files.txt"
    else
        fail "every shell script is listed in tests/shell-files.txt" "$unlisted"
    fi

    # ...and nothing listed is missing from disk.
    TESTS_RUN=$((TESTS_RUN + 1))
    local missing_listed=""
    while IFS= read -r f; do
        [[ -f "$f" ]] || missing_listed="${missing_listed} ${f}"
    done < <(./tests/ci/shell-files.sh)
    if [[ -z "$missing_listed" ]]; then
        pass "every file in tests/shell-files.txt exists"
    else
        fail "every file in tests/shell-files.txt exists" "$missing_listed"
    fi
}

test_shipped_configs() {
    suite "shipped VM configs" || return 0

    local f

    # Every VM ships a distinct MAC, or guests collide on the same network.
    TESTS_RUN=$((TESTS_RUN + 1))
    local total unique
    total=$(grep -h '^MAC_ADDRESS=' vms/*/*.conf 2>/dev/null | wc -l | tr -d ' ')
    unique=$(grep -h '^MAC_ADDRESS=' vms/*/*.conf 2>/dev/null | sort -u | wc -l | tr -d ' ')
    if [[ "$total" == "$unique" && "$total" -gt 0 ]]; then
        pass "all ${total} VM configs have unique MAC addresses"
    else
        fail "all VM configs have unique MAC addresses" "${total} configs, ${unique} distinct"
    fi

    # Every shipped config must name an architecture run-mac.sh understands.
    TESTS_RUN=$((TESTS_RUN + 1))
    local bad=""
    for f in vms/*/*.conf; do
        grep -qE '^ARCH="(m68k|ppc)"' "$f" || bad="${bad} ${f}"
    done
    if [[ -z "$bad" ]]; then
        pass "all VM configs declare a supported ARCH"
    else
        fail "all VM configs declare a supported ARCH" "offending:${bad}"
    fi
}

test_database_integrity() {
    suite "software database" || return 0

    TESTS_RUN=$((TESTS_RUN + 1))
    if jq empty iso/software-database.json 2>/dev/null; then
        pass "software-database.json is valid JSON"
    else
        fail "software-database.json is valid JSON"
    fi

    # Every default installer referenced by a shipped VM must resolve, or the
    # VM's first run fails.
    local f key
    for f in vms/*/*.conf; do
        key=$(grep '^DEFAULT_INSTALLER=' "$f" 2>/dev/null | cut -d'"' -f2)
        [[ -z "$key" ]] && continue
        TESTS_RUN=$((TESTS_RUN + 1))
        if jq -e --arg k "$key" '.cds[$k]' iso/software-database.json >/dev/null 2>&1; then
            pass "$(basename "$f"): DEFAULT_INSTALLER '${key}' exists in the database"
        else
            fail "$(basename "$f"): DEFAULT_INSTALLER '${key}' exists in the database"
        fi
    done

    # Every shipped entry carries a checksum. Several are served over plaintext
    # HTTP, so the digest is the only integrity check there is; the ROM in
    # particular is auto-downloaded on every m68k first run. A missing or
    # malformed digest means silent acceptance of a corrupt or tampered file.
    # (Entries a user adds in custom-software.json are not seen here; download_to
    # warns about them at run time.)
    TESTS_RUN=$((TESTS_RUN + 1))
    local bad_md5
    bad_md5=$(jq -r '(.cds, .roms) | to_entries[]
        | select((.value.md5 | type) != "string"
              or (.value.md5 | test("^[0-9a-f]{32}$") | not))
        | "\(.key)=\(.value.md5)"' iso/software-database.json 2>/dev/null)
    if [[ -z "$bad_md5" ]]; then
        pass "every database entry has a well-formed 32-char hex md5"
    else
        fail "every database entry has a well-formed 32-char hex md5" "$bad_md5"
    fi

    # Every entry needs the fields the downloader dereferences unconditionally.
    TESTS_RUN=$((TESTS_RUN + 1))
    local incomplete
    incomplete=$(jq -r '(.cds, .roms) | to_entries[]
        | select((.value | has("url") | not)
              or (.value | has("filename") | not)
              or (.value | has("name") | not))
        | .key' iso/software-database.json 2>/dev/null)
    if [[ -z "$incomplete" ]]; then
        pass "every database entry has url, filename and name"
    else
        fail "every database entry has url, filename and name" "$incomplete"
    fi

    # Installers must declare the architectures they support, or the
    # create-config filter silently offers nothing.
    TESTS_RUN=$((TESTS_RUN + 1))
    local missing
    missing=$(jq -r '.cds | to_entries[] | select(.value.architectures == null) | .key' \
        iso/software-database.json 2>/dev/null)
    if [[ -z "$missing" ]]; then
        pass "every installer declares its architectures"
    else
        fail "every installer declares its architectures" "missing: $(echo "$missing" | tr '\n' ' ')"
    fi
}

# GNU coreutils and BSD/macOS userland differ in ways that fail silently or
# only at runtime. Each pattern below is a construct that works on one and
# breaks on the other, so it must not appear in the scripts.
test_gnu_bsd_portability() {
    suite "GNU/BSD userland portability" || return 0

    local scripts="run-mac.sh iso-downloader.sh install-deps.sh mount-shared.sh lib/*.sh"
    local desc pattern hits

    # Format: description<TAB>extended-regex
    while IFS=$'\t' read -r desc pattern; do
        [[ -z "$desc" ]] && continue
        TESTS_RUN=$((TESTS_RUN + 1))
        # shellcheck disable=SC2086  # the file list is meant to split
        hits=$(grep -nE "$pattern" $scripts 2>/dev/null | grep -vE '^[^:]+:[0-9]+:[[:space:]]*#' || true)
        if [[ -z "$hits" ]]; then
            pass "$desc"
        else
            fail "$desc" "$(echo "$hits" | head -3)"
        fi
    done <<'PATTERNS'
sed -i takes a mandatory suffix on BSD	sed +-i[[:space:]]
readlink -f is GNU only (absent on older macOS)	readlink[[:space:]]+-f
stat -c is GNU; BSD uses stat -f	stat[[:space:]]+-c
grep -P (PCRE) is unavailable in BSD grep	grep[[:space:]]+(-[a-zA-Z]*P|--perl-regexp)
date -d is GNU; BSD uses date -v	date[[:space:]]+-d[[:space:]]
find -printf is GNU only	find[[:space:]].*-printf
cp --parents is GNU only	cp[[:space:]].*--parents
sort -h is GNU only	sort[[:space:]]+-h[[:space:]]
seq is absent on some minimal systems	[^a-z]seq[[:space:]]+[0-9]
realpath is not on stock macOS	[^a-z_]realpath[[:space:]]
timeout is GNU coreutils and absent on stock macOS	(^|[|;(&][[:space:]]*)timeout[[:space:]]+[0-9]
xargs -r is GNU only (BSD xargs skips empty input already)	xargs[[:space:]]+(-[a-zA-Z]*r|--no-run-if-empty)
PATTERNS

    # md5sum is coreutils; stock macOS provides md5. Only compute_md5 (in
    # lib/common.sh) may invoke either directly - everything else must route
    # through it, or one platform silently loses checksum verification.
    TESTS_RUN=$((TESTS_RUN + 1))
    # Anchored to command position so the tool names can still be mentioned
    # in comments and error messages.
    hits=$(grep -nE '(^[[:space:]]*|[|;(&][[:space:]]*|\$\()(md5sum|md5)[[:space:]]+[-"$/]' \
        run-mac.sh iso-downloader.sh install-deps.sh mount-shared.sh 2>/dev/null || true)
    if [[ -z "$hits" ]]; then
        pass "md5 is only invoked through compute_md5"
    else
        fail "md5 is only invoked through compute_md5" "$(echo "$hits" | head -3)"
    fi
}

# The OS branch that does not match the host still has to be exercised. A stub
# uname on PATH makes detect_os report Linux, which drives run-mac.sh down the
# SDL path even on a macOS developer machine (and vice versa is covered by CI).
test_cross_platform_branches() {
    suite "cross-platform display branches" || return 0

    local conf out
    conf=$(make_vm xplat \
        'ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"' \
        'HD_IMAGE="vms/_test_xplat/hdd.qcow2"')

    cat > "$STUB_DIR/uname" <<'STUB'
#!/bin/sh
[ "$1" = "-s" ] && echo Linux || /usr/bin/uname "$@"
STUB
    chmod +x "$STUB_DIR/uname"

    out=$(OSTYPE=linux-gnu run_mac --config "$conf")
    assert_contains "$out" "sdl"           "Linux branch selects the SDL display"
    assert_contains "$out" "grab-mod=rctrl" "Linux branch sets the mouse-grab modifier"
    assert_not_contains "$out" "cocoa"     "Linux branch never emits Cocoa options"
    assert_not_contains "$out" "zoom-to-fit" "Linux branch never emits Cocoa-only zoom options"

    echo 'DISPLAY_FULLSCREEN=true' >> "$conf"
    out=$(OSTYPE=linux-gnu run_mac --config "$conf")
    assert_contains "$out" "full-screen=on" "DISPLAY_FULLSCREEN applies on the SDL branch"

    # DISPLAY_ZOOM is Cocoa-only and must be inert, not an invalid SDL option.
    echo 'DISPLAY_ZOOM=true' >> "$conf"
    out=$(OSTYPE=linux-gnu run_mac --config "$conf")
    assert_not_contains "$out" "zoom-to-fit" "DISPLAY_ZOOM is ignored on SDL rather than passed through"

    rm -f "$STUB_DIR/uname"

    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c 'source lib/common.sh; OSTYPE=darwin24 detect_os')
    if [[ "$out" == "macos" ]]; then
        pass "detect_os identifies macOS from OSTYPE"
    else
        fail "detect_os identifies macOS from OSTYPE" "got '${out}'"
    fi
}

# The md5 helper must work whichever tool the host provides. Shadowing PATH
# lets both branches be exercised on a single machine.
test_md5_fallbacks() {
    suite "checksum tool fallbacks" || return 0

    local sandbox out
    sandbox=$(mktemp -d)

    # Only md5sum available (the Linux case)
    mkdir -p "$sandbox/gnu"
    if command -v md5sum >/dev/null 2>&1; then
        ln -sf "$(command -v md5sum)" "$sandbox/gnu/md5sum"
        out=$(PATH="$sandbox/gnu:/usr/bin:/bin" bash -c 'source lib/common.sh; compute_md5 /dev/null')
        assert_eq "$out" "d41d8cd98f00b204e9800998ecf8427e" "compute_md5 works with only md5sum present"
    fi

    # Only md5 available (the stock-macOS case)
    mkdir -p "$sandbox/bsd"
    if command -v md5 >/dev/null 2>&1; then
        cat > "$sandbox/bsd/md5" <<STUB
#!/bin/sh
exec $(command -v md5) "\$@"
STUB
        chmod +x "$sandbox/bsd/md5"
        cat > "$sandbox/bsd/runner.sh" <<'STUB'
source lib/common.sh
# hide md5sum so the BSD branch is taken
md5sum() { return 127; }
command_exists() { [ "$1" != "md5sum" ] && command -v "$1" >/dev/null 2>&1; }
compute_md5 /dev/null
STUB
        out=$(bash "$sandbox/bsd/runner.sh")
        assert_eq "$out" "d41d8cd98f00b204e9800998ecf8427e" "compute_md5 falls back to BSD md5 -q"
    fi

    # Neither available: must report failure, not a bogus digest
    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c 'source lib/common.sh
command_exists() { return 1; }
if compute_md5 /dev/null >/dev/null 2>&1; then echo unexpected-success; else echo failed; fi')
    if [[ "$out" == "failed" ]]; then
        pass "compute_md5 reports failure when no checksum tool exists"
    else
        fail "compute_md5 reports failure when no checksum tool exists" "got '${out}'"
    fi

    # disk_in_use must say "unknown" (2), not "free", without lsof/fuser -
    # guessing "free" here would let two writers corrupt the shared disk.
    TESTS_RUN=$((TESTS_RUN + 1))
    : > "$sandbox/disk.img"
    out=$(bash -c "source lib/common.sh
command_exists() { return 1; }
disk_in_use '$sandbox/disk.img'; echo \$?")
    if [[ "$out" == "2" ]]; then
        pass "disk_in_use reports 'unknown' when neither lsof nor fuser exists"
    else
        fail "disk_in_use reports 'unknown' when neither lsof nor fuser exists" "got '${out}'"
    fi

    rm -rf "$sandbox"
}

# install-deps.sh without its last line, so its functions can be sourced. Through
# a file: `source <(...)` silently defines nothing under bash 3.2.
installer_functions() {
    local lib
    lib=$(mktemp)
    sed '$d' install-deps.sh > "$lib"
    printf '%s\n' "$lib"
}

test_installer_versions() {
    suite "install-deps.sh versions and build record" || return 0

    local lib out
    lib=$(installer_functions)
    local loader="source '$lib'"

    out=$(bash -c "$loader
for pair in '11.0.3 8.2' '10.1.0 8.2' '8.2 8.2' '8.0 8.2' '7.2 8.2'; do
  set -- \$pair
  if version_at_least \$1 \$2; then echo \"\$1:yes\"; else echo \"\$1:no\"; fi
done" 2>/dev/null | tr '\n' ' ')
    assert_eq "$out" "11.0.3:yes 10.1.0:yes 8.2:yes 8.0:no 7.2:no " \
        "version_at_least compares numerically, not lexically (10.x > 8.x)"

    # BUILD_INFO ties the installed binary to its source commit.
    local bi_dir bi_out
    bi_dir=$(mktemp -d)
    mkdir -p "$bi_dir/inst/bin" "$bi_dir/src"
    printf 'fake-qemu\n' > "$bi_dir/inst/bin/qemu-system-ppc"
    git -C "$bi_dir/src" init -q
    git -C "$bi_dir/src" -c user.name=t -c user.email=t@t commit -q --allow-empty -m x
    bi_out=$(bash -c "$loader
write_qemu_build_info '$bi_dir/inst' '$bi_dir/src' && cat '$bi_dir/inst/BUILD_INFO'" 2>&1)
    assert_contains "$bi_out" "commit=$(git -C "$bi_dir/src" rev-parse HEAD)" \
        "BUILD_INFO records the full source commit"
    assert_contains "$bi_out" "sha256=$( (sha256sum "$bi_dir/inst/bin/qemu-system-ppc" 2>/dev/null || shasum -a 256 "$bi_dir/inst/bin/qemu-system-ppc") | awk '{print $1}')" \
        "BUILD_INFO records the installed binary's sha256"
    assert_contains "$bi_out" "built=" "BUILD_INFO records the build time"
    bi_out=$(bash -c "$loader
write_qemu_build_info '$bi_dir/inst' '$bi_dir/nonexistent' || echo rc=\$?" 2>&1)
    assert_contains "$bi_out" "rc=1" "BUILD_INFO refuses to write without a source commit"
    rm -rf "$bi_dir"

    rm -f "$lib"
}

test_installer_packages() {
    suite "install-deps.sh packages and checks" || return 0

    local lib out
    lib=$(installer_functions)

    # A local source build installs qemu-img under the prefix alongside the
    # emulators. Checking the bare name made verify_installation fail on every
    # local build unless a system qemu-img happened to exist.
    TESTS_RUN=$((TESTS_RUN + 1))
    local sandbox
    sandbox=$(mktemp -d)
    mkdir -p "$sandbox/qemu-install/bin"
    for b in qemu-system-m68k qemu-system-ppc qemu-img; do
        printf '#!/bin/sh\necho "QEMU emulator version 11.0.3"\n' > "$sandbox/qemu-install/bin/$b"
        chmod +x "$sandbox/qemu-install/bin/$b"
    done
    cp "$lib" "$sandbox/idlib.sh"
    cp -R lib "$sandbox/lib"
    # PATH deliberately lacks a system qemu-img, which is the failing case.
    out=$(cd "$sandbox" && PATH="/usr/bin:/bin" bash -c '
source ./idlib.sh
verify_installation local 2>&1 | grep -c "qemu-img not found"' 2>/dev/null)
    if [[ "$out" == "0" ]]; then
        pass "verify_installation finds qemu-img inside a local build"
    else
        fail "verify_installation finds qemu-img inside a local build" \
             "reported qemu-img missing despite ./qemu-install/bin/qemu-img"
    fi
    rm -rf "$sandbox"

    # apt has no 'qemu-img' package; qemu-utils provides it.
    out=$(bash -c "source '$lib'
sudo() { echo \"sudo \$*\"; }
install_qemu_from_packages linux" 2>/dev/null)
    assert_contains "$out" "qemu-utils" "the apt route gets qemu-img from qemu-utils"
    assert_not_contains "$out" " qemu-img" "does not ask apt for the non-existent 'qemu-img' package"

    # A failed required package must not be followed by a success message.
    out=$(bash -c "source '$lib'
sudo() { [[ \"\$*\" != *jq* ]]; }
install_runtime_dependencies linux" 2>&1)
    assert_contains "$out" "Could not install jq" "a failed runtime package stops the installer"
    assert_not_contains "$out" "Success:" "a failed runtime package is not reported as success"

    # Homebrew reads stdin and would eat the menu answers queued behind it.
    out=$(printf 'next-answer\n' | bash -c "source '$lib'
brew() { cat >/dev/null; }
install_runtime_dependencies macos >/dev/null 2>&1
read -r x; echo \"got:\$x\"" 2>/dev/null)
    assert_eq "$out" "got:next-answer" "brew leaves the installer's stdin alone"

    rm -f "$lib"
}

test_installer_source_builds() {
    suite "install-deps.sh source builds" || return 0

    local lib out
    lib=$(installer_functions)
    local loader="source '$lib'"

    # Both source routes build a recorded commit and check what they got.
    local pin git_stub
    pin=$(bash -c 'source lib/common.sh; echo "$RADEON_QEMU_PIN"')
    git_stub='git() {
  case "$*" in *"rev-parse HEAD"*) echo "${HEAD_IS:-}" ;; *) echo "git $*" ;; esac
}
QEMU_SOURCE_DIR=$(mktemp -d)/src'
    out=$(HEAD_IS="$pin" bash -c "$loader
$git_stub
clone_qemu_source radeon" 2>&1)
    assert_contains "$out" "remote add origin https://github.com/matthewdeaves/qemu.git" \
        "the Radeon build uses the fork"
    assert_contains "$out" "fetch --depth 1 origin $pin" "and fetches the recorded commit"
    assert_contains "$out" "QEMU downloaded, commit $pin" "and says which commit it has"
    out=$(HEAD_IS=deadbeef bash -c "$loader
$git_stub
clone_qemu_source radeon; echo CONTINUED" 2>&1)
    assert_not_contains "$out" "CONTINUED" "another commit than the pinned one stops the Radeon build"
    out=$(RADEON_QEMU_BRANCH=radeon-9700 HEAD_IS=deadbeef bash -c "$loader
$git_stub
clone_qemu_source radeon" 2>&1)
    assert_contains "$out" "--branch radeon-9700 https://github.com/matthewdeaves/qemu.git" \
        "RADEON_QEMU_BRANCH builds the tip of that branch"
    assert_contains "$out" "QEMU downloaded, commit deadbeef" "and prints the commit built"

    out=$(bash -c "$loader
$git_stub
HEAD_IS=\$QEMU_STABLE_COMMIT
clone_qemu_source stable" 2>&1)
    assert_contains "$out" "--branch $(sed -n 's/^QEMU_STABLE_RELEASE="\(.*\)"$/\1/p' install-deps.sh) https://gitlab.com/qemu-project/qemu.git" \
        "the plain source build clones the pinned release"
    out=$(bash -c "$loader
$git_stub
HEAD_IS=deadbeef
clone_qemu_source stable; echo CONTINUED" 2>&1)
    assert_not_contains "$out" "CONTINUED" "a release tag that moved stops the build"

    local tree
    tree=$(mktemp -d)
    : > "$tree/my-change"
    out=$(bash -c "source '$lib'
git() { echo \"git \$*\"; }
QEMU_SOURCE_DIR='$tree'
clone_qemu_source stable" </dev/null 2>&1)
    assert_contains "$out" "Kept" "an existing source tree is kept without a terminal"
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -f "$tree/my-change" ]]; then pass "nothing in the source tree is deleted"
    else fail "nothing in the source tree is deleted"; fi
    out=$(bash -c "source '$lib'
git() { :; }
ASSUME_YES=true
QEMU_SOURCE_DIR='$tree'
clone_qemu_source stable" </dev/null 2>&1)
    assert_contains "$out" "pass --replace" "--yes does not delete it either"
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -f "$tree/my-change" ]]; then pass "so it is still there"
    else fail "so it is still there"; fi
    bash -c "source '$lib'
git() { :; }
QEMU_SOURCE_DIR='$tree'
parse_args --replace
clone_qemu_source stable" </dev/null >/dev/null 2>&1
    assert_file_missing "$tree/my-change" "--replace does"
    rm -rf "$tree"

    # Every optional library present must still configure: forcing VDE or
    # nettle on breaks macOS source builds (see set_configure_args).
    local src
    src=$(mktemp -d)
    printf '#!/bin/sh\nprintf "%%s\\n" "$@"\nexit 1\n' > "$src/configure"
    chmod +x "$src/configure"
    out=$(bash -c "source '$lib'
pkg-config() { return 0; }
QEMU_SOURCE_DIR='$src'
build_and_install_qemu global macos" 2>/dev/null)
    rm -rf "$src"
    assert_contains "$out" "--enable-cocoa" "configure gets the optional features that are present"
    assert_not_contains "$out" "--enable-vde" "configure never forces VDE on"
    assert_contains "$out" "--disable-nettle" "configure turns nettle off"

    # On macOS both make and make install sign with Rez, and must find Apple's
    # first: a Retro68 Rez earlier on PATH fails the install step.
    src=$(mktemp -d)
    printf '#!/bin/sh\nexit 0\n' > "$src/configure"
    chmod +x "$src/configure"
    out=$(bash -c "source '$lib'
pkg-config() { return 1; }
sysctl() { echo 2; }
make() { echo \"make \$* PATH=\${PATH%%:*}\"; }
QEMU_SOURCE_DIR='$src'
LOCAL_QEMU_DIR='$src/prefix'
build_and_install_qemu local macos" 2>/dev/null | grep '^make')
    rm -rf "$src"
    assert_eq "$out" "make -j2 PATH=/usr/bin
make install PATH=/usr/bin" "macOS builds and installs with Apple's tools first on PATH"

    rm -f "$lib"
}

# Each script must run on both platforms without an interactive terminal, and
# --help must never fail (packagers and CI rely on it).
test_help_and_noninteractive() {
    suite "help output and non-interactive safety" || return 0

    local script out rc
    for script in run-mac.sh iso-downloader.sh install-deps.sh mount-shared.sh; do
        TESTS_RUN=$((TESTS_RUN + 1))
        out=$(./"$script" --help </dev/null 2>&1)
        rc=$?
        if [[ $rc -eq 0 && -n "$out" ]]; then
            pass "$script --help exits 0 with output"
        else
            fail "$script --help exits 0 with output" "rc=${rc}"
        fi
    done

    # A menu reading EOF must quit cleanly rather than fall through with an
    # empty selection.
    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c 'source lib/common.sh; menu "pick" "A" "B" </dev/null' 2>/dev/null)
    if [[ "$out" == "QUIT" ]]; then
        pass "menu returns QUIT on EOF instead of an empty selection"
    else
        fail "menu returns QUIT on EOF instead of an empty selection" "got '${out}'"
    fi

    # Colour codes must degrade to plain text when stdout is not a terminal.
    TESTS_RUN=$((TESTS_RUN + 1))
    out=$(bash -c 'source lib/common.sh; echo "[${C_RED}]"' 2>/dev/null | cat)
    if [[ "$out" == "[]" ]]; then
        pass "colour codes are empty when not attached to a terminal"
    else
        fail "colour codes are empty when not attached to a terminal" "got '${out}'"
    fi
}

test_helpers() {
    suite "library helpers" || return 0

    local out
    out=$(bash -c 'source lib/common.sh; shared_disk_path')
    assert_eq "$out" "shared/shared-disk.img" "shared_disk_path defaults correctly"

    out=$(bash -c 'source lib/common.sh; SHARED_DISK=custom.img shared_disk_path')
    assert_eq "$out" "custom.img" "shared_disk_path honours SHARED_DISK"

    out=$(bash -c 'source lib/common.sh; compute_md5 /dev/null')
    assert_eq "$out" "d41d8cd98f00b204e9800998ecf8427e" "compute_md5 matches the known empty-input digest"

    out=$(bash -c 'source lib/common.sh; disk_in_use /nonexistent-file; echo $?')
    assert_eq "$out" "1" "disk_in_use reports a missing file as free"
}

# The argv item following the first occurrence of option $2 in argv dump $1.
arg_after() {
    printf '%s\n' "$1" | awk -v opt="$2" 'found { print; exit } $0 == opt { found = 1 }'
}

# DISPLAY_GPU="radeon9700": the ATI Radeon 9700 PRO in place of QEMU's VGA.
test_radeon_gpu() {
    suite "ATI Radeon 9700 display card" || return 0

    local base=('ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"'
                'MAC_ADDRESS="08:00:07:ab:cd:ef"')
    local conf out err

    conf=$(make_vm gpu_std "${base[@]}" 'HD_IMAGE="vms/_test_gpu_std/hdd.qcow2"')
    out=$(run_mac --config "$conf")
    assert_eq "$(arg_after "$out" -vga)" "std"   "defaults to QEMU's standard VGA"
    assert_not_contains "$out" "ati-radeon-9700" "adds no Radeon unless asked"
    assert_not_contains "$out" "roms/radeon"     "uses QEMU's own firmware by default"

    conf=$(make_vm gpu_radeon "${base[@]}" 'HD_IMAGE="vms/_test_gpu_radeon/hdd.qcow2"' \
        'DISPLAY_GPU="radeon9700"')
    out=$(run_mac --config "$conf")
    assert_contains "$out" "ati-radeon-9700,addr=0e.0,vgamem_mb=128,romfile=" \
        "pins the Radeon to slot 0x0E with 128 MB and no ROM"
    assert_contains "$out" "/pci@f2000000/QEMU,VGA@e" "the boot command finds the card at that slot"
    assert_contains "$out" "ATY,R300"            "gives the card the 9700 PRO identity"
    assert_contains "$out" "uni-north-pci.agp-capable=on" "enables AGP on the host bridge"
    assert_contains "$out" "file=roms/radeon/ppc-ndrvloader" "loads the NDRV loader"
    assert_eq "$(arg_after "$out" -vga)" "none"  "drops the standard VGA"
    TESTS_RUN=$((TESTS_RUN + 1))
    local first_l first_radeon
    first_l=$(printf '%s\n' "$out" | grep -n -x -- "-L" | head -n1 | cut -d: -f1)
    if [[ -n "$first_l" ]] && [[ "$(printf '%s\n' "$out" | sed -n "$((first_l + 1))p")" == "roms/radeon" ]]; then
        pass "puts roms/radeon first on the firmware search path"
    else
        fail "puts roms/radeon first on the firmware search path"
    fi
    TESTS_RUN=$((TESTS_RUN + 1))
    first_radeon=$(printf '%s\n' "$out" | grep -n "ati-radeon-9700" | head -n1 | cut -d: -f1)
    local first_pci
    first_pci=$(printf '%s\n' "$out" | grep -n -e "^sungem" -e "^pci-ohci" | head -n1 | cut -d: -f1)
    if [[ -n "$first_radeon" && -n "$first_pci" && "$first_radeon" -lt "$first_pci" ]]; then
        pass "adds the Radeon before any auto-placed PCI device"
    else
        fail "adds the Radeon before any auto-placed PCI device" "radeon at ${first_radeon:-?}, first PCI at ${first_pci:-?}"
    fi

    # Sound follows the Screamer, not the display card.
    assert_contains "$out" "screamer.audiodev=audio0" "gives the Screamer a sound backend"
    out=$(QEMU_STUB_NO_RADEON=1 run_mac --config "$(make_vm gpu_nosnd "${base[@]}" \
        'HD_IMAGE="vms/_test_gpu_nosnd/hdd.qcow2"')")
    assert_not_contains "$out" "screamer" "passes no Screamer to a QEMU without one"
    assert_eq "$(arg_after "$out" -vga)" "std" "and still boots it with the standard VGA"

    # The firmware ships in the repo; its checksums catch a bad copy.
    TESTS_RUN=$((TESTS_RUN + 1))
    if (cd roms/radeon && shasum -c SHA1SUMS >/dev/null 2>&1); then
        pass "roms/radeon firmware matches SHA1SUMS"
    else
        fail "roms/radeon firmware matches SHA1SUMS"
    fi
}

test_radeon_refused() {
    suite "settings the Radeon card refuses" || return 0

    local base=('ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"'
                'MAC_ADDRESS="08:00:07:ab:cd:ef"')
    local conf err

    # A QEMU without the device must be refused before the disk is created,
    # or the VM would look installed and skip its installer next time.
    conf=$(make_vm gpu_nobuild "${base[@]}" 'HD_IMAGE="vms/_test_gpu_nobuild/hdd.qcow2"' \
        'DISPLAY_GPU="radeon9700"')
    err=$(QEMU_STUB_NO_RADEON=1 run_mac_stderr --config "$conf")
    local want='set DISPLAY_GPU="std"'
    [[ "$(uname -s)" != "Darwin" ]] || want="--method radeon"
    assert_contains "$err" "$want" "a QEMU without the Radeon says what to do"
    assert_file_missing "vms/_test_gpu_nobuild/hdd.qcow2" "and creates no disk"

    conf=$(make_vm gpu_m68k 'ARCH="m68k"' 'MACHINE_TYPE="q800"' 'RAM_SIZE="128M"' \
        'HD_SIZE="2G"' 'PRAM_FILE="vms/_test_gpu_m68k/pram.img"' \
        'HD_IMAGE="vms/_test_gpu_m68k/hdd.qcow2"' 'DISPLAY_GPU="radeon9700"')
    err=$(run_mac_stderr --config "$conf")
    assert_contains "$err" "PowerMac G4 card" "refuses the Radeon on a 68k VM"
    assert_file_missing "vms/_test_gpu_m68k/hdd.qcow2" "and creates no disk"

    conf=$(make_vm gpu_bad "${base[@]}" 'HD_IMAGE="vms/_test_gpu_bad/hdd.qcow2"' \
        'DISPLAY_GPU="voodoo"')
    err=$(run_mac_stderr --config "$conf")
    assert_contains "$err" 'DISPLAY_GPU="voodoo" is not a valid value' "rejects an unknown DISPLAY_GPU"
}

test_local_qemu() {
    suite "the local QEMU build" || return 0

    local base=('ARCH="ppc"' 'MACHINE_TYPE="mac99"' 'RAM_SIZE="512M"' 'HD_SIZE="10G"'
                'MAC_ADDRESS="08:00:07:ab:cd:ef"')
    local conf out

    # The suite must never reach a real ./qemu-install build, or it launches
    # real VMs. The override that prevents it must be honoured.
    local fake
    fake=$(mktemp -d)
    mkdir -p "$fake/bin"
    printf '#!/bin/sh\ncase "$*" in *--version*) echo "QEMU emulator version 11.1.1";; *help*) echo "name \\"ati-radeon-9700\\"";; *) echo FAKE-LOCAL-BUILD;; esac\n' \
        > "$fake/bin/qemu-system-ppc"
    chmod +x "$fake/bin/qemu-system-ppc"
    ln -s "$STUB_DIR/qemu-img" "$fake/bin/qemu-img"
    conf=$(make_vm gpu_local "${base[@]}" 'HD_IMAGE="vms/_test_gpu_local/hdd.qcow2"')
    out=$(PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$fake" ./run-mac.sh --config "$conf" 2>/dev/null)
    rm -rf "$fake"
    assert_eq "$out" "FAKE-LOCAL-BUILD" "QEMUMAC_QEMU_INSTALL_DIR selects the local build"
}

# A folder of stubs that replace single tools for one test.
tool_dir() {
    mktemp -d
}
stub() {
    printf '#!/bin/sh\n%s\n' "$2" > "$1"
    chmod +x "$1"
}

# Disks the script did not make in this run are never deleted or overwritten.
test_disks_are_not_overwritten() {
    suite "a disk that appears meanwhile is left alone" || return 0

    local box dir="vms/_test_race" conf out
    box=$(tool_dir)
    conf=$(make_vm race 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"" "SHARED_DISK=\"$box/shared.img\"")
    printf 'BD' > "$box/shared.img"

    # qemu-img: someone else makes the disk while ours is being created.
    stub "$box/qemu-img" "if [ \"\$1\" = create ]; then echo theirs > '$REPO_ROOT/$dir/hdd.qcow2'; : > \"\$4\"; fi; exit 0"
    cp "$STUB_DIR"/qemu-system-* "$box/"
    out=$(PATH="$box:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$box/none" ./run-mac.sh --config "$conf" 2>&1)
    assert_eq "$(cat "$dir/hdd.qcow2" 2>/dev/null)" "theirs" "the other disk is neither replaced nor deleted"
    assert_not_contains "$out" "Starting QEMU" "and the VM is not started on it"
    assert_eq "$(find "$dir" -name '.qemumac*')" "" "the temporary folder is gone"

    rm -f "$dir/hdd.qcow2"
    stub "$box/qemu-img" "if [ \"\$1\" = create ]; then echo theirs > '$REPO_ROOT/$dir/hdd.qcow2'; exit 1; fi; exit 0"
    PATH="$box:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$box/none" ./run-mac.sh --config "$conf" >/dev/null 2>&1
    assert_eq "$(cat "$dir/hdd.qcow2" 2>/dev/null)" "theirs" "nor when qemu-img itself fails"

    # Without hard links the move must still not overwrite.
    printf 'new' > "$box/new"; printf 'old' > "$box/old"
    stub "$box/ln" 'exit 1'
    out=$(PATH="$box:$PATH" bash -c "source lib/common.sh; place_new_file '$box/new' '$box/old' || echo refused")
    assert_eq "$out $(cat "$box/old")" "refused old" "an existing file is never replaced"
    PATH="$box:$PATH" bash -c "source lib/common.sh; place_new_file '$box/new' '$box/moved'"
    assert_eq "$(cat "$box/moved" 2>/dev/null)" "new" "and a new one is placed without hard links"
    rm -rf "$box"
}

test_settings_do_not_leak() {
    suite "settings come from the config alone" || return 0

    local conf out other
    conf=$(make_vm leak 'ARCH="ppc"' 'HD_IMAGE="vms/_test_leak/hdd.qcow2"')
    other=$(make_vm leak_other 'ARCH="ppc"' 'HD_IMAGE="vms/_test_leak_other/hdd.qcow2"' \
        'SHARED_DISK="vms/_test_leak_other/private.img"' 'SSH_PORT="2200"' 'AUDIO_BACKEND="none"')

    out=$(SHARED_DISK="vms/_test_leak/env.img" DISPLAY_RES="640x480x8" SSH_PORT=2299 \
        run_mac --config "$conf")
    assert_contains "$out" "file=shared/shared-disk.img" "SHARED_DISK in the environment is ignored"
    assert_contains "$out" "1024x768x32" "so is DISPLAY_RES"
    assert_not_contains "$out" "hostfwd" "and SSH_PORT"

    out=$(bash -c "source lib/common.sh; source lib/vm-config.sh
load_config '$other'; load_config '$conf'; echo \"\$SHARED_DISK|\$SSH_PORT|\$AUDIO_BACKEND\"")
    assert_eq "$out" "shared/shared-disk.img||" "nothing is carried from one VM's config to the next"
}

test_bad_settings_leave_nothing() {
    suite "a setting QEMU would refuse stops before any disk" || return 0

    local setting conf out dir="vms/_test_badset"
    for setting in 'RAM_SIZE="lots"' 'HD_SIZE="0G"' 'DISPLAY_RES="big"' 'DISPLAY_RES="1152x870x24"' \
        'SSH_PORT="70000"' 'SSH_PORT="ssh"' 'DISPLAY_ZOOM="yes"' 'MAC_ADDRESS="nope"' \
        'HD_SCSI_ID=3' 'SHARED_SCSI_ID=6' 'SHARED_SCSI_ID=3'; do
        rm -rf "$dir"
        conf=$(make_vm badset 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"" "$setting")
        out=$(run_mac_stderr --config "$conf")
        TESTS_RUN=$((TESTS_RUN + 1))
        if [[ ! -e "$dir/hdd.qcow2" && ! -e "$dir/pram.img" ]] \
            && grep -q "badset.conf'.*${setting%%=*}" <<<"$out"; then
            pass "$setting is refused, naming file and setting"
        else
            fail "$setting is refused, naming file and setting" "$(tail -n 3 <<<"$out")"
        fi
    done

    conf=$(make_vm same 'ARCH="ppc"' 'HD_IMAGE="vms/_test_same/hdd.qcow2"' \
        'SHARED_DISK="vms/_test_same/hdd.qcow2"')
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "are the same file" "one file cannot be both disks"
}

# Limits seen in QEMU 8.2.2: q800 takes 1024 MiB, mac99 2048 MiB, and both
# refuse a multicast (odd) MAC address and other colour depths.
test_machine_limits() {
    suite "settings the machine cannot have stop before any disk" || return 0

    local case arch setting conf out dir="vms/_test_limits"
    for case in 'm68k RAM_SIZE="1025M"' 'm68k RAM_SIZE=2G' 'ppc RAM_SIZE="2049M"' 'ppc RAM_SIZE="3G"' \
        'm68k MACHINE_TYPE="mac99"' 'ppc MACHINE_TYPE="g3beige"' 'ppc DISPLAY_RES="1024x768x3"' \
        'ppc MAC_ADDRESS="09:00:07:12:34:56"' 'm68k MAC_ADDRESS="0b:00:07:12:34:56"'; do
        arch=${case%% *} setting=${case#* }
        rm -rf "$dir"
        conf=$(make_vm limits "ARCH=\"$arch\"" "HD_IMAGE=\"$dir/hdd.qcow2\"" "$setting")
        out=$(run_mac_stderr --config "$conf")
        TESTS_RUN=$((TESTS_RUN + 1))
        if [[ ! -e "$dir/hdd.qcow2" && ! -e "$dir/pram.img" ]] \
            && grep -q "limits.conf.*${setting%%=*}" <<<"$out"; then
            pass "$case is refused, naming file and setting"
        else
            fail "$case is refused, naming file and setting" "$(tail -n 3 <<<"$out")"
        fi
    done
    for case in 'm68k RAM_SIZE="1024M"' 'm68k RAM_SIZE=1G' 'ppc RAM_SIZE="2048M"' 'ppc DISPLAY_RES="800x600x15"'; do
        arch=${case%% *} setting=${case#* }
        conf=$(make_vm limits "ARCH=\"$arch\"" "HD_IMAGE=\"$dir/hdd.qcow2\"" "$setting")
        assert_contains "$(run_mac --config "$conf")" "file=$dir/hdd.qcow2" "$case is accepted"
    done

    local fake
    fake=$(tool_dir)
    mkdir -p "$fake/bin"
    stub "$fake/bin/qemu-system-m68k" 'case "$1 $2" in
  "--version "*) echo "QEMU emulator version 8.2.2" ;;
  "-audiodev help") printf "Available audio drivers:\nnone\nalsa\noss\n" ;;
esac'
    stub "$fake/bin/qemu-img" 'exit 1'
    rm -rf "$dir"
    conf=$(make_vm limits 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"" 'AUDIO_BACKEND="pulse"')
    out=$(PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$fake" ./run-mac.sh --config "$conf" 2>&1)
    assert_contains "$out" "AUDIO_BACKEND=\"pulse\", which this QEMU does not have. It has: none alsa oss" \
        "a sound backend this QEMU lacks is named, with the ones it has"
    assert_file_missing "$dir/hdd.qcow2" "and no disk is made"
    rm -rf "$fake" "$dir"
}

# A broken custom list must be said, not read as an empty one.
test_broken_custom_database() {
    suite "a broken custom-software.json" || return 0

    local content out dir="vms/_test_brokendb"
    for content in '{"cds": {' '[]' '{"cds": {"a": "b"}}'; do
        rm -rf "$dir"
        printf '%s' "$content" > iso/custom-software.json
        out=$(PATH="$STUB_DIR:$PATH" ./run-mac.sh --create-config _test_brokendb --arch ppc 2>&1 </dev/null)
        assert_contains "$out" "jq . iso/custom-software.json" "$content: names the file and how to check it"
        assert_file_missing "$dir/_test_brokendb.conf" "$content: no VM is created"
        out=$(printf '1\n2\n1\n' | PATH="$STUB_DIR:$PATH" ./run-mac.sh --create-config _test_brokendb 2>&1)
        assert_not_contains "$out" "Choose a default installer" "$content: no empty installer menu"
        out=$(./iso-downloader.sh </dev/null 2>&1)
        assert_contains "$out" "iso/custom-software.json is not a usable" "$content: the downloader says so too"
        assert_not_contains "$out" "Select a Category" "$content: and shows no menu"
    done
    printf '{"cds": {' > iso/custom-software.json
    out=$(./iso-downloader.sh </dev/null 2>&1)
    out=$(grep -o "mv iso/custom-software.json [a-z./-]*json.bad" <<<"$out")
    bash -c "$out" 2>/dev/null
    assert_file_missing iso/custom-software.json "the printed command moves it away"
    rm -rf iso/custom-software.json.bad "$dir"
}

test_blank_disk_gets_installer() {
    suite "a disk nothing was written to still gets its installer" || return 0

    local conf argv dir="vms/_test_blank"
    conf=$(make_vm blank 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"" 'DEFAULT_INSTALLER="_test_blank"')
    local_installer _test_blank

    : > "$dir/hdd.qcow2"                     # the stub's idea of blank
    argv=$(run_mac --config "$conf")
    assert_contains "$argv" "_test_blank.iso" "a blank disk boots the installer"
    printf 'system' > "$dir/hdd.qcow2"
    argv=$(run_mac --config "$conf")
    assert_not_contains "$argv" "_test_blank.iso" "a written disk does not"
    assert_eq "$(cat "$dir/hdd.qcow2")" "system" "and it is left as it was"
    assert_contains "$(run_mac_stderr --config "$conf" --boot-from-cd)" "needs a CD" \
        "--boot-from-cd with no CD is refused"

    # The menus, with the VM and ISO found by name: nothing is asked about an
    # empty disk, which has only the CD to boot from.
    local number
    conf=$(make_vm blank 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"")
    : > "$dir/hdd.qcow2"
    printf 'cd' > iso/_test_menu.iso
    number=$(printf '0\n' | ./run-mac.sh 2>&1 | sed -n 's/^ *\([0-9]*\)) .*_test_blank.*/\1/p' | head -1)
    out=$(printf '%s\n' "$number" 2 | PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" \
        ./run-mac.sh 2>&1)
    assert_contains "$out" "boots from the CD" "an empty disk boots the chosen CD"
    assert_contains "$out" "drive=cd0,bootindex=1" "from the CD"
    rm -f iso/custom-software.json iso/_test_blank.iso iso/_test_menu.iso src.iso
}

test_run_from_another_folder() {
    suite "run from another folder" || return 0

    local away argv conf
    away=$(mktemp -d)
    conf=$(make_vm away 'ARCH="ppc"' 'HD_IMAGE="vms/_test_away/hdd.qcow2"')
    printf 'cd' > "$away/mine.iso"
    argv=$(cd "$away" && PATH="$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$STUB_DIR/no-install" \
        "$REPO_ROOT/run-mac.sh" --config "$REPO_ROOT/$conf" --iso mine.iso 2>/dev/null)
    assert_contains "$argv" "file=$(cd "$away" && pwd)/mine.iso" "a relative --iso is the caller's file"
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -f "vms/_test_away/hdd.qcow2" ]]; then pass "the disk is made in the repo"
    else fail "the disk is made in the repo"; fi
    assert_eq "$(ls -A "$away")" "mine.iso" "nothing is made in the other folder"
    rm -rf "$away"
}

test_unknown_disk_state() {
    suite "a disk whose state is unknown is not used" || return 0

    local box out conf dir="vms/_test_unknown" disk
    box=$(tool_dir)
    disk="$box/shared.img"
    printf 'BD' > "$disk"
    # lsof fails on the shared disk only.
    stub "$box/lsof" 'for a in "$@"; do case "$a" in *shared.img) echo "lsof: broken" >&2 ;; esac; done; exit 1'
    conf=$(make_vm unknown 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"" "SHARED_DISK=\"$disk\"")

    out=$(PATH="$box:$PATH" run_mac --config "$conf")
    assert_not_contains "$out" "$disk" "the shared disk is not attached"
    out=$(PATH="$box:$PATH" run_mac_stderr --config "$conf")
    assert_contains "$(tail -n 4 <<<"$out")" "cannot tell whether it is in use" \
        "and says so just before QEMU starts"
    out=$(PATH="$box:$PATH" SHARED_DISK="$disk" QEMUMAC_MOUNT_POINT="$box/mnt" ./mount-shared.sh 2>&1)
    assert_contains "$out" "Cannot tell whether" "mount-shared.sh refuses it too"

    printf 'system' > "$dir/hdd.qcow2"
    stub "$box/lsof" 'echo "lsof: broken" >&2; exit 1'
    out=$(PATH="$box:$PATH" run_mac_stderr --config "$conf")
    assert_contains "$out" "Cannot tell whether this VM is already running" "nor is the VM started"
    assert_not_contains "$out" "Starting QEMU" "QEMU is not run"

    rm -rf "$box"
}

# The macOS side against the real hfsutils and a real HFS image. Only uname and
# hdiutil are stubbed (hdiutil has nothing attached unless a test says so).
# Debian 13 has no hfsutils; Ubuntu and Homebrew do, and CI installs it.
hfsutils_tests_can_run() {
    command -v hformat >/dev/null 2>&1 && return 0
    if [[ -n "${QEMUMAC_REQUIRE_HFSUTILS:-}" ]]; then
        TESTS_RUN=$((TESTS_RUN + 1))
        fail "hfsutils is installed" "QEMUMAC_REQUIRE_HFSUTILS is set and there is no hformat"
    else
        printf '  %s-%s SKIPPED: hfsutils is not installed, so the macOS shared disk is not tested\n' "$Y" "$N"
    fi
    return 1
}

# mac <command...>: run as on a Mac, with a HOME of its own.
mac() {
    env PATH="$box/bin:$PATH" HOME="$box/home" OSTYPE=darwin SHARED_DISK="$disk" "$@" </dev/null 2>&1
}

# new_hfs_image <file> <label>: formatted, and not left open.
new_hfs_image() {
    dd if=/dev/zero of="$1" bs=1024 count=4096 2>/dev/null
    HOME="$box/home" hformat -l "$2" "$1" >/dev/null && HOME="$box/home" humount >/dev/null
}

# on_disk <hfs command...>: look at or change the test disk directly.
on_disk() {
    HOME="$box/home" hmount "$disk" >/dev/null || return 1
    HOME="$box/home" "$@" 2>&1
    HOME="$box/home" humount "$disk" >/dev/null
}

real_hfs_box() {
    box=$(tool_dir)
    disk="$box/shared disk.img"
    mkdir -p "$box/bin" "$box/home" "$box/work" "$box/got"
    stub "$box/bin/uname" '[ "$1" = "-s" ] && echo Darwin'
    stub "$box/bin/hdiutil" 'exit 0'
    new_hfs_image "$disk" Shared
}

# put <name> <content> [option]
put() {
    printf '%s' "$2" > "$box/work/$1"
    mac "$REPO_ROOT/mount-shared.sh" --put "$box/work/$1" ${3:+"$3"}
}

# get <name>: into an empty folder; prints what mount-shared.sh says.
get() {
    rm -rf "$box/got"
    mkdir "$box/got"
    (cd "$box/got" && mac "$REPO_ROOT/mount-shared.sh" --get "$1")
}

listed() { cat "$box/home/.hcwd" 2>/dev/null; }

test_hfs_put_and_get() {
    suite "macOS shared disk, real hfsutils: --put and --get" || return 0
    hfsutils_tests_can_run || return 0

    local box disk out name
    real_hfs_box

    out=$(put "New.bin" first)
    assert_contains "$out" "Copied to the shared disk" "a new file is copied"
    out=$(get "New.bin")
    assert_eq "$(cat "$box/got/New.bin" 2>/dev/null)" "first" "and comes back as it was"
    assert_not_contains "$(listed)" "$disk" "the disk is released"
    out=$(put "New.bin" first)
    assert_contains "$out" "already on the shared disk" "the same file again succeeds"
    out=$(put "New.bin" second)
    assert_contains "$out" "Pass --replace" "a different file is not replaced"
    put "New.bin" second --replace >/dev/null
    out=$(get "New.bin")
    assert_eq "$(cat "$box/got/New.bin" 2>/dev/null)" "second" "--replace replaces it"
    assert_eq "$(on_disk hls -1a)" "New.bin" "and leaves nothing else on the disk"

    # hfsutils reads some characters as patterns: each name means only itself.
    put "Game1" one >/dev/null
    out=$(get "Game?")
    assert_contains "$out" "Not on the shared disk" "--get Game? does not fetch Game1"
    assert_eq "$(ls -A "$box/got")" "" "and writes nothing"
    for name in 'Game?' 'st*r' 'br[1]' 'cur{a}' 'back\slash' '-dash' '$var (x)' "q\"uo'te" 'café'; do
        put "$name" "of $name" >/dev/null
        out=$(get "$name")
        assert_eq "$(cat "$box/got/$name" 2>/dev/null)" "of $name" "round trip: $name"
    done
    out=$(get "Game1")
    assert_eq "$(cat "$box/got/Game1" 2>/dev/null)" "one" "Game1 was not overwritten by Game?"

    on_disk hmkdir ":Folder" >/dev/null
    out=$(put "Folder" text)
    assert_contains "$out" "is a folder" "--put onto a folder is refused"
    assert_eq "$(on_disk hls -1a :Folder)" "" "and nothing goes into it"
    out=$(get "Folder")
    assert_contains "$out" "is a folder" "--get of a folder says so"

    # Too big for the 4 MB disk: the old file must survive, and no part stay.
    put "Game1" one >/dev/null
    dd if=/dev/zero of="$box/work/Game1" bs=1024 count=6000 2>/dev/null
    out=$(mac "$REPO_ROOT/mount-shared.sh" --put "$box/work/Game1" --replace)
    assert_contains "$out" "is it full" "a copy that does not fit fails"
    out=$(get "Game1")
    assert_eq "$(cat "$box/got/Game1" 2>/dev/null)" "one" "and keeps the file that was there"
    assert_not_contains "$(on_disk hls -1a)" "partial" "and leaves no part behind"
    rm -rf "$box"
}

test_hfs_never_releases_yours() {
    suite "macOS shared disk, real hfsutils: what you opened stays" || return 0
    hfsutils_tests_can_run || return 0

    local box disk out other
    real_hfs_box
    other="$box/other.img"
    new_hfs_image "$other" Other

    HOME="$box/home" hmount "$other" >/dev/null
    out=$(put "a" text)
    assert_contains "$out" "a volume of yours open" "--put is refused while you have a volume open"
    assert_contains "$(HOME="$box/home" hpwd)" "Other:" "and yours is still the current one"
    mac "$REPO_ROOT/mount-shared.sh" -u >/dev/null
    assert_contains "$(listed)" "$other" "-u does not release another volume"

    # The command it prints, exactly.
    out=$(grep -o 'retry: .*$' <<<"$(put "a" text)")
    assert_eq "$out" "retry: humount" "it says how to release yours"
    mac bash -c "${out#retry: }" >/dev/null
    out=$(put "a" text)
    assert_contains "$out" "Copied to" "after that the copy works"

    out=$(mac "$REPO_ROOT/mount-shared.sh")
    assert_contains "$out" "mounted via hfsutils" "mount-shared.sh opens the shared disk"
    out=$(mac "$REPO_ROOT/mount-shared.sh" --list)
    assert_contains "$out" " a" "--list lists it"
    out=$(put "b" text)
    assert_contains "$out" "not free" "--put leaves a disk you opened alone"
    assert_contains "$(listed)" "$disk" "which stays open"

    HOME="$box/home" hmount "$other" >/dev/null      # ours is no longer current
    out=$(mac "$REPO_ROOT/mount-shared.sh" --list)
    assert_contains "$out" "not free" "--list does not list another volume as the shared disk"
    assert_not_contains "$out" "Other:" "none of it"
    out=$(put "b" text)
    assert_contains "$out" "not free" "an open disk that is not current still counts"
    out=$(grep -o 'or run .*, and retry' <<<"$out")
    out=${out#or run }
    (cd "$REPO_ROOT" && mac bash -c "${out%, and retry}") >/dev/null
    assert_not_contains "$(listed)" "$disk" "the printed command releases the shared disk"
    assert_contains "$(HOME="$box/home" hpwd)" "Other:" "and only that"
    rm -rf "$box"
}

test_hfs_disks_left_alone() {
    suite "macOS shared disk, real hfsutils: busy, unknown, unusable" || return 0
    hfsutils_tests_can_run || return 0

    local box disk out before fix
    real_hfs_box
    before=$(cksum < "$disk")

    stub "$box/bin/hdiutil" "echo 'image-path      : $disk'"
    out=$(put "a" text)
    assert_contains "$out" "not free" "an attached image is refused"
    assert_eq "$(cksum < "$disk")" "$before" "and not touched"
    stub "$box/bin/hdiutil" 'exit 0'

    printf 'something else\n' > "$box/home/.hcwd"
    out=$(put "a" text)
    assert_contains "$out" "Cannot tell whether" "an unknown list of volumes means not free"
    assert_eq "$(cksum < "$disk")" "$before" "and the disk is not touched"
    fix=$(grep -o 'mv ~/.*$' <<<"$out" | head -n1)
    mac bash -c "$fix" >/dev/null
    out=$(put "a" text)
    assert_contains "$out" "Copied to" "the printed command clears it"

    chmod 444 "$disk"
    if [[ ! -w "$disk" ]]; then
        out=$(put "b" text)
        assert_contains "$out" "can only be read" "a write-protected disk is said to be one"
        assert_not_contains "$(listed)" "$disk" "and released"
    fi
    chmod 644 "$disk"

    dd if=/dev/zero of="$disk" bs=1024 count=4096 2>/dev/null
    out=$(put "b" text)
    assert_contains "$out" "not formatted yet" "a blank disk is explained"
    rm -rf "$box"
}

test_hfs_downloader() {
    suite "macOS shared disk, real hfsutils: downloading onto it" || return 0
    hfsutils_tests_can_run || return 0

    local box disk out
    real_hfs_box
    printf 'data' > "$box/source.bin"
    cat > iso/custom-software.json <<JSON
{"cds":{},"roms":{"_test_shared":{"name":"Test","filename":"Test.bin","delivery":"shared",
"url":"file://$box/source.bin","md5":"8d777f385d3dfec8815d20f7496026dc"}}}
JSON
    put "Test.bin" mine >/dev/null
    out=$(mac "$REPO_ROOT/iso-downloader.sh" --get _test_shared --yes)
    assert_contains "$out" "Pass --replace" "--yes does not replace a file on the shared disk"
    get "Test.bin" >/dev/null
    assert_eq "$(cat "$box/got/Test.bin" 2>/dev/null)" "mine" "which is unchanged"
    mac "$REPO_ROOT/iso-downloader.sh" --get _test_shared --replace >/dev/null
    get "Test.bin" >/dev/null
    assert_eq "$(cat "$box/got/Test.bin" 2>/dev/null)" "data" "--replace replaces it"
    rm -f iso/custom-software.json
    rm -rf "$box"
}

# --put and --get through the real mount-shared.sh; the mount itself is faked
# as an ordinary folder.
# A QEMU that stays running, as the real one does. It notes its process id in
# $HOLD_LOG and its arguments in $HOLD_LOG.<pid>.
holding_qemu() {
    stub "$1" 'for a in "$@"; do case "$a" in
    --version) echo "QEMU emulator version 11.0.3"; exit 0 ;;
    help|*,help) exit 0 ;;
esac; done
printf "%s\n" "$@" > "$HOLD_LOG.$$"
echo $$ >> "$HOLD_LOG"
exec sleep 120'
}

lines_in() {
    if [[ -f "$1" ]]; then grep -c . "$1"; else echo 0; fi
}

# start_many <box> <count> <conf>: start the VM that many times at once, and
# return when each has either ended or become QEMU.
start_many() {
    local box="$1" n=0 waited=0
    : > "$box/ended"; : > "$box/held"
    while [[ $n -lt $2 ]]; do
        { PATH="$box/bin:$PATH" HOLD_LOG="$box/held" QEMUMAC_QEMU_INSTALL_DIR="$box/none" \
              ./run-mac.sh --config "$3" > "$box/out.$n" 2>&1; echo . >> "$box/ended"; } &
        n=$((n + 1))
    done
    while [[ $(($(lines_in "$box/held") + $(lines_in "$box/ended"))) -lt $2 && $waited -lt 1800 ]]; do
        sleep 0.1
        waited=$((waited + 1))
    done
}

# Ends the holding QEMUs, by the process ids they noted.
stop_holders() {
    local pid waited
    while read -r pid; do
        kill "${2:--TERM}" "$pid" 2>/dev/null
        waited=0
        while kill -0 "$pid" 2>/dev/null && [[ $waited -lt 100 ]]; do
            sleep 0.1
            waited=$((waited + 1))
        done
    done < "$1/held"
}

test_disk_locks() {
    suite "one user of a disk at a time" || return 0

    local box conf other out pid disk
    box=$(tool_dir)
    mkdir -p "$box/bin"
    holding_qemu "$box/bin/qemu-system-ppc"
    cp "$STUB_DIR/qemu-img" "$box/bin/qemu-img"
    conf=$(make_vm lock 'ARCH="ppc"' 'HD_IMAGE="vms/_test_lock/hdd.qcow2"' "SHARED_DISK=\"$box/shared.img\"")
    other=$(make_vm lock2 'ARCH="ppc"' 'HD_IMAGE="vms/_test_lock2/hdd.qcow2"' "SHARED_DISK=\"$box/shared.img\"")

    start_many "$box" 20 "$conf"
    assert_eq "$(lines_in "$box/held")" "1" "of twenty starts at once, one runs"
    assert_contains "$(cat "$box"/out.*)" "This VM is being started or is running already" \
        "and the others are told why"
    pid=$(cat "$box/held")
    assert_contains "$(cat "$box/held.$pid")" "shared0" "the one running has the shared disk"

    out=$(PATH="$box/bin:$PATH" HOLD_LOG="$box/held" QEMUMAC_QEMU_INSTALL_DIR="$box/none" \
        ./run-mac.sh --config "$conf" 2>&1)
    assert_contains "$out" "Process ${pid} has it" "the lock lasts as long as QEMU, and names it"
    out=$(SHARED_DISK="$box/shared.img" ./mount-shared.sh 2>&1)
    assert_contains "$out" "The shared disk is in use. Process ${pid} has it" \
        "mount-shared.sh takes the same lock"
    ln -s shared.img "$box/link.img"
    out=$(SHARED_DISK="$box/link.img" ./mount-shared.sh 2>&1)
    assert_contains "$out" "Process ${pid} has it" "a link to the disk is the same disk"

    # Another VM meanwhile runs, without the shared disk.
    { PATH="$box/bin:$PATH" HOLD_LOG="$box/held2" QEMUMAC_QEMU_INSTALL_DIR="$box/none" \
        ./run-mac.sh --config "$other" > "$box/other" 2>&1; } &
    local waited=0
    while [[ ! -s "$box/held2" && $waited -lt 900 ]]; do sleep 0.1; waited=$((waited + 1)); done
    assert_contains "$(cat "$box/other")" "is NOT attached" "a second VM is not given the shared disk"
    assert_not_contains "$(cat "$box/held2.$(cat "$box/held2")")" "shared0" "and runs without it"
    assert_eq "$(ls "$box"/shared.img.lock.* | wc -l | tr -d ' ')" "1" "and leaves no lock on it"

    stop_holders "$box" -KILL
    kill "$(cat "$box/held2")" 2>/dev/null
    start_many "$box" 1 "$conf"
    assert_eq "$(lines_in "$box/held")" "1" "a VM that was killed leaves nobody locked out"
    assert_contains "$(cat "$box/held.$(cat "$box/held")")" "shared0" "nor the shared disk"
    assert_eq "$(ls "$box"/shared.img.lock.* | wc -l | tr -d ' ')" "1" "the dead lock is cleared away"
    stop_holders "$box"
    rm -f "$box"/shared.img.lock.*

    # Entries made by hand. A sleep of ours stands for the other process.
    sleep 60 &
    pid=$!
    disk="$box/shared.img"
    lock_try() {
        bash -c 'source lib/common.sh; lock_disk "$1"; s=$?; echo "$s $LOCK_WHY"' - "$disk"
    }
    printf '%s\n%s\nheld\n' "$(uname -n)" "" > "$disk.lock.$pid-1"
    assert_contains "$(lock_try)" "1 Process $pid has it" "a process that cannot be identified holds it"
    printf '%s\n%s\nheld\n' "$(uname -n)" "some earlier process" > "$disk.lock.$pid-1"
    assert_eq "$(lock_try)" "0 " "its number now belongs to another: stale"
    assert_file_missing "$disk.lock.$pid-1" "and removed"
    printf 'elsewhere\nx\nheld\n' > "$disk.lock.999999-1"
    assert_contains "$(lock_try)" "1 Process 999999" "a lock from another computer is not judged"
    rm -f "$disk.lock.999999-1"
    : > "$disk.lock.$pid-1"
    assert_contains "$(lock_try)" "1 " "an entry that cannot be read holds it"
    rm -f "$disk.lock.$pid-1"
    printf '%s\n\n' "$(uname -n)" > "$disk.lock.$pid-1"
    assert_contains "$(lock_try)" "1 " "one still trying with a lower name goes first"
    mv "$disk.lock.$pid-1" "$disk.lock.999999999-1"
    assert_eq "$(lock_try)" "0 " "a dead one that was still trying is stale"
    local mv_name="$disk.lock.$pid-1"
    printf 'keep' > "$disk.lock.old"
    printf '%s\n\n' "$(uname -n)" > "$mv_name"
    assert_contains "$(lock_try)" "1 " "a file that only looks alike changes nothing"
    assert_eq "$(cat "$disk.lock.old")" "keep" "and is left alone"
    rm -f "$mv_name"
    assert_eq "$(ls "$disk".lock.* "$disk".lock-new.* 2>/dev/null)" "$disk.lock.old" \
        "a script that ends leaves no lock"
    kill "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null
    unset -f lock_try
    rm -rf "$box"
}

# A Linux host of pretend, in $1: sudo mount and umount record a loop device and
# a mount table entry, as the kernel would. $1/mode sets ro or rw.
linux_box() {
    local box="$1"
    mkdir -p "$box/bin" "$box/mnt" "$box/work" "$box/sys"
    printf 'BD' > "$box/shared.img"
    stub "$box/bin/uname" 'if [ "$1" = "-s" ]; then echo Linux; else exec /usr/bin/uname "$@"; fi'
    stub "$box/bin/mountpoint" "[ -e '$box/mounted' ]"
    stub "$box/bin/sudo" "case \"\$1\" in
mount) : > '$box/mounted'
    mkdir -p '$box/sys/loop0/loop'; echo '$box/shared.img' > '$box/sys/loop0/loop/backing_file'
    echo \"/dev/loop0 $box/mnt hfsplus \$(cat '$box/mode' 2>/dev/null || echo rw),relatime 0 0\" > '$box/table' ;;
umount) rm -rf '$box/mounted' '$box/sys/loop0' '$box/table' ;;
esac"
}

# As linux_env <box> <command>...
linux_env() {
    local box="$1"; shift
    env PATH="$box/bin:$PATH" OSTYPE=linux-gnu SHARED_DISK="$box/shared.img" \
        QEMUMAC_MOUNT_POINT="$box/mnt" QEMUMAC_SYSFS_BLOCK="$box/sys" \
        QEMUMAC_MOUNTS="${MOUNT_TABLE:-$box/table}" "$@"
}

# What mount-shared.sh refuses before it touches anything.
test_mount_refusals() {
    suite "mount-shared.sh refusals" || return 0

    local box out holder
    box=$(tool_dir)
    linux_box "$box"

    out=$(linux_env "$box" ./mount-shared.sh --list --unmount 2>&1)
    assert_contains "$out" "Give one option at most" "two options are refused"
    out=$(linux_env "$box" ./mount-shared.sh --put 2>&1)
    assert_contains "$out" "--put needs a value" "--put alone is refused"
    assert_contains "$(linux_env "$box" ./mount-shared.sh --help)" "at: $box/mnt" "help names the mount point"
    assert_contains "$(env OSTYPE=darwin ./mount-shared.sh --help)" "hfsutils" "or, on macOS, the tools"
    out=$(env OSTYPE=darwin SHARED_DISK="$box/none.img" ./mount-shared.sh 2>&1)
    assert_contains "$out" "Run a VM first" "macOS says how a missing disk is made"
    assert_contains "$(./iso-downloader.sh --get 2>&1)" "needs an item key" "--get alone is refused"

    : > "$box/mounted"
    assert_contains "$(linux_env "$box" ./mount-shared.sh 2>&1)" "To unmount, run" "a second mount is refused"
    echo "$box/shared.img" > "$box/backing"
    mkdir -p "$box/sys/loop0/loop"
    cp "$box/backing" "$box/sys/loop0/loop/backing_file"
    echo "/dev/loop0 $box/mnt hfsplus rw 0 0" > "$box/table"
    sleep 30 &
    holder=$!
    printf '%s\n\nheld\n' "$(uname -n)" > "$box/shared.img.lock.${holder}-1"
    out=$(linux_env "$box" ./mount-shared.sh -u 2>&1)
    assert_contains "$out" "Process ${holder} has it" "-u waits for a script that is using the disk"
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -e "$box/mounted" ]]; then pass "and leaves it mounted"; else fail "and leaves it mounted"; fi
    kill "$holder" 2>/dev/null

    rm -rf "$box/mounted" "$box/sys/loop0" "$box/table" "$box/shared.img.lock."*
    stub "$box/bin/sudo" 'exit 1'
    assert_contains "$(linux_env "$box" ./mount-shared.sh 2>&1)" "Mounting needs sudo" "no sudo, no mount"
    rm -rf "$box"
}

# A shared disk in use by another script, and a mount that cannot be vouched
# for, are left alone.
test_shared_disk_refusals() {
    suite "shared disk refusals" || return 0

    local box out holder cmd table
    box=$(tool_dir)
    linux_box "$box"
    printf 'data' > "$box/work/f"

    sleep 60 &
    holder=$!
    printf '%s\n\nheld\n' "$(uname -n)" > "$box/shared.img.lock.${holder}-1"
    for cmd in "--put $box/work/f" "--get f" "--list"; do
        # shellcheck disable=SC2086  # option and value
        out=$(linux_env "$box" ./mount-shared.sh $cmd 2>&1)
        assert_contains "$out" "Process ${holder} has it" "${cmd%% *} waits its turn"
    done
    for cmd in hmount hpwd humount hls hcopy hdel hrename hdiutil; do
        stub "$box/bin/$cmd" 'exit 1'
    done
    out=$(env OSTYPE=darwin SHARED_DISK="$box/shared.img" HOME="$box" PATH="$box/bin:$PATH" \
        ./mount-shared.sh 2>&1)
    assert_contains "$out" "Process ${holder} has it" "so does opening it on macOS"
    kill "$holder" 2>/dev/null
    rm "$box/shared.img.lock.${holder}-1"

    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put /dev/null/none 2>&1)
    assert_contains "$out" "No such file" "--put of a missing file is refused"
    assert_file_missing "$box/table" "without mounting"
    printf 'x' > "$box/work/abcdefghijklmnopqrstuvwxyz123456"
    out=$(linux_env "$box" ./mount-shared.sh --put "$box/work/abcdefghijklmnopqrstuvwxyz123456" 2>&1)
    assert_contains "$out" "31 characters" "a 32 character name is refused"
    out=$(SHARED_DISK="$box/none.img" QEMUMAC_MOUNT_POINT="$box/mnt" OSTYPE=linux-gnu ./mount-shared.sh --list 2>&1)
    assert_contains "$out" "Run a VM first" "a missing shared disk is explained"

    : > "$box/mounted"
    echo "/dev/loop0 $box/mnt hfsplus rw 0 0" > "$box/table"
    mkdir -p "$box/sys/loop0/loop/backing_file"
    for table in "$box/none" "$box/table"; do
        out=$(MOUNT_TABLE="$table" linux_env "$box" ./mount-shared.sh -u 2>&1)
        assert_contains "$out" "Cannot tell whether" "a mount that cannot be traced is left: ${table##*/}"
    done
    TESTS_RUN=$((TESTS_RUN + 1))
    if [[ -e "$box/mounted" ]]; then pass "and stays mounted"; else fail "and stays mounted"; fi

    rm -rf "$box/mounted" "$box/sys/loop0" "$box/table"
    stub "$box/bin/sudo" "case \"\$1\" in
mount) : > '$box/mounted'
    mkdir -p '$box/sys/loop0/loop'; echo '$box/shared.img' > '$box/sys/loop0/loop/backing_file'
    echo \"/dev/loop0 $box/mnt hfsplus rw 0 0\" > '$box/table' ;;
umount) exit 32 ;;
esac"
    out=$(linux_env "$box" ./mount-shared.sh --put "$box/work/f" 2>&1)
    assert_contains "$out" "copied, but the shared disk is still mounted" "a copy that cannot be released says so"
    rm -rf "$box"
}

test_put_and_get() {
    suite "--put and --get" || return 0

    local box out mnt
    box=$(tool_dir)
    mnt="$box/mnt"
    linux_box "$box"

    printf 'first' > "$box/work/My App.bin"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put "My App.bin" 2>&1)
    assert_eq "$(cat "$mnt/My App.bin" 2>/dev/null)" "first" "--put copies a file given relative to the caller"
    assert_file_missing "$box/mounted" "and releases the disk"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put "My App.bin" 2>&1)
    assert_contains "$out" "already on the shared disk" "putting the same file again succeeds"

    printf 'second' > "$box/work/My App.bin"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put "My App.bin" </dev/null 2>&1)
    assert_eq "$(cat "$mnt/My App.bin")" "first" "a different file is not replaced without a yes"
    assert_file_missing "$box/mounted" "the disk is released after the refusal"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put "My App.bin" --yes 2>&1)
    assert_eq "$(cat "$mnt/My App.bin")" "first" "--yes does not replace it either"
    assert_contains "$out" "Pass --replace" "and says what does"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put "My App.bin" --replace 2>&1)
    assert_eq "$(cat "$mnt/My App.bin")" "second" "--replace replaces it"

    mkdir "$mnt/Folder" "$box/work/Dir"
    printf 'text' > "$box/work/Folder"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put Folder --replace 2>&1)
    assert_contains "$out" "is a folder" "--put onto a folder is refused"
    assert_eq "$(ls -A "$mnt/Folder")" "" "and nothing goes into it"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put Dir 2>&1)
    assert_contains "$out" "only single files can be copied. Pack it into one first" "--put of a folder says what to do"
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --get Folder 2>&1)
    assert_contains "$out" "'Folder' on the shared disk is a folder" "--get of a folder says so"

    mkdir "$box/got"
    out=$(cd "$box/got" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --get "My App.bin" 2>&1)
    assert_eq "$(cat "$box/got/My App.bin" 2>/dev/null)" "second" "--get copies it to the current folder"
    printf 'keep me' > "$box/got/My App.bin"
    out=$(cd "$box/got" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --get "My App.bin" 2>&1)
    assert_eq "$(cat "$box/got/My App.bin")" "keep me" "--get never replaces a different file"
    assert_contains "$out" "already exists and is different" "and says why"
    assert_eq "$(ls -A "$box/got")" "My App.bin" "and leaves nothing else"
    assert_file_missing "$box/mounted" "the disk is released"
    out=$(cd "$box/got" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --get "../x" 2>&1)
    assert_contains "$out" "not a file name on the shared disk" "a path is not a name on the disk"
    out=$(cd "$box/got" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --get "Missing" 2>&1)
    assert_contains "$out" "mount-shared.sh --list" "a name that is not there says how to see what is"
    out=$(linux_env "$box" ./mount-shared.sh --list 2>&1)
    assert_contains "$out" "My App.bin" "--list opens the disk itself"
    assert_file_missing "$box/mounted" "and releases it"
    rm -rf "$box"
}

test_linux_mounting() {
    suite "mounting on Linux" || return 0

    local box out mnt
    box=$(tool_dir)
    mnt="$box/mnt"
    linux_box "$box"

    # A volume that was not unmounted cleanly is mounted read-only by Linux.
    echo ro > "$box/mode"
    printf 'text' > "$box/work/file"
    out=$(linux_env "$box" ./mount-shared.sh 2>&1)
    assert_contains "$out" "READ-ONLY" "a read-only mount is said to be one"
    assert_not_contains "$out" "read-write" "and not called read-write"
    linux_env "$box" ./mount-shared.sh -u 2>/dev/null
    out=$(cd "$box/work" && linux_env "$box" "$REPO_ROOT/mount-shared.sh" --put file 2>&1)
    assert_contains "$out" "read-only, so nothing was copied" "--put says why it cannot write"
    echo rw > "$box/mode"
    out=$(linux_env "$box" ./mount-shared.sh 2>&1)
    assert_contains "$out" "(read-write)" "a writable mount is reported as such"
    assert_contains "$out" "Release it before starting a VM" "with what to do before starting a VM"
    linux_env "$box" ./mount-shared.sh -u 2>/dev/null
    out=$(MOUNT_TABLE="$box/no-table" linux_env "$box" ./mount-shared.sh 2>&1)
    assert_contains "$out" "could not check" "without the table nothing is claimed"
    assert_not_contains "$out" "read-write" "least of all read-write"

    # Something else is mounted there: it is neither listed nor unmounted.
    linux_env "$box" ./mount-shared.sh -u >/dev/null 2>&1
    linux_env "$box" ./mount-shared.sh >/dev/null 2>&1
    printf 'BD' > "$box/per-vm.img"
    out=$(linux_env "$box" env SHARED_DISK="$box/per-vm.img" ./mount-shared.sh -u 2>&1)
    assert_contains "$out" "is not $box/per-vm.img, so it was left alone" "another disk's mount is not unmounted"
    assert_eq "$([[ -e "$box/mounted" ]] && echo there)" "there" "and stays mounted"
    out=$(linux_env "$box" env SHARED_DISK="$box/per-vm.img" ./mount-shared.sh --list 2>&1)
    assert_contains "$out" "is not $box/per-vm.img" "nor listed as this one"
    echo "/dev/sdz1 $mnt hfsplus rw 0 0" > "$box/table"
    out=$(linux_env "$box" ./mount-shared.sh -u 2>&1)
    assert_contains "$out" "left alone" "nor is a mount of something that is no image"
    linux_env "$box" sudo umount

    # A failed unmount says what holds it.
    linux_env "$box" ./mount-shared.sh >/dev/null 2>&1
    cp "$box/bin/sudo" "$box/sudo.good"
    stub "$box/bin/sudo" 'echo "umount: target is busy." >&2; exit 32'
    out=$(linux_env "$box" ./mount-shared.sh -u 2>&1)
    assert_contains "$out" "cd out of it), then run again: SHARED_DISK=" "a failed unmount says what to do"
    cp "$box/sudo.good" "$box/bin/sudo"
    linux_env "$box" sudo umount

    # A VM starts while sudo waits for the password.
    stub "$box/bin/sudo" "case \"\$1\" in -v) mkdir -p '$box/sys/loop0/loop'; echo '$box/shared.img' > '$box/sys/loop0/loop/backing_file' ;; mount) : > '$box/mounted' ;; esac"
    out=$(linux_env "$box" ./mount-shared.sh 2>&1)
    assert_contains "$out" "in use" "the disk is checked again after sudo's prompt"
    assert_file_missing "$box/mounted" "and not mounted"
    rm -rf "$box/sys/loop0"

    # The kernel cannot mount it: the advice is a whole command.
    stub "$box/bin/sudo" "case \"\$1\" in mount) echo \"mount: unknown filesystem type 'hfsplus'.\" >&2; exit 32 ;; apt) echo \"\$*\" > '$box/apt' ;; esac"
    out=$(linux_env "$box" ./mount-shared.sh 2>&1)
    printf '%s\n' "$out" > "$box/said"
    out=$(grep -o 'sudo apt install [a-z0-9.+_-]*' "$box/said")
    linux_env "$box" bash -c "$out" 2>/dev/null
    assert_eq "$(cat "$box/apt" 2>/dev/null)" "apt install linux-modules-extra-$(uname -r)" \
        "a kernel without HFS gets the package that has it"

    # A mount that fails is explained even when the folder cannot be removed.
    stub "$box/bin/sudo" '[ "$1" = "-v" ] && exit 0; echo "mount: wrong fs type" >&2; exit 32'
    : > "$mnt/left-over"
    out=$(linux_env "$box" ./mount-shared.sh 2>&1)
    assert_contains "$out" "Failed to mount the shared disk" "the mount error is shown"
    rm -rf "$box"
}

test_database_fields() {
    suite "database entries with empty fields" || return 0

    local out conf
    printf 'payload' > src.iso
    printf '{"cds":{"bare":{"name":"","description":"","url":"file://%s/src.iso","filename":"bare.iso","md5":"","category":"AAA","architectures":["ppc"]},"nourl":{"name":"No URL","filename":"nourl.iso","category":"Operating Systems","architectures":["ppc"]}}}\n' \
        "$REPO_ROOT" > iso/custom-software.json
    out=$(./iso-downloader.sh --get bare 2>&1)
    assert_eq "$(cat iso/bare.iso 2>/dev/null)" "payload" "an empty name, description and checksum shift nothing"
    assert_contains "$out" "Next: run ./run-mac.sh" "and it says what to do next"
    assert_eq "$(grep -c 'iso/bare.iso' <<<"$out")" "1" "success is reported once"
    out=$(printf '1\n1\n' | ./iso-downloader.sh 2>&1)
    assert_contains "$out" "Preparing to download 'bare'" "the menus find their item too"
    out=$(./iso-downloader.sh --get nourl 2>&1)
    assert_contains "$out" "'nourl' has no download URL" "the downloader names an entry with no URL"
    conf=$(make_vm nourl 'ARCH="ppc"' 'HD_IMAGE="vms/_test_nourl/hdd.qcow2"' 'DEFAULT_INSTALLER="nourl"')
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "'nourl' has no download URL" "and so does run-mac.sh, without running curl"
    assert_not_contains "$out" "Downloading from" "nothing is fetched"
    rm -rf iso/custom-software.json iso/bare.iso src.iso vms/_test_nourl
}

# A download meant for the shared disk is not made when the disk cannot take it.
test_shared_disk_checked_first() {
    suite "the shared disk is checked before a download" || return 0

    local box out
    box=$(tool_dir)
    linux_box "$box"
    printf 'payload' > src.bin
    printf '{"cds":{"sh":{"name":"Shared thing","url":"file://%s/src.bin","filename":"Thing","delivery":"shared","category":"Games"}}}\n' \
        "$REPO_ROOT" > iso/custom-software.json
    get_sh() { linux_env "$box" "$REPO_ROOT/iso-downloader.sh" --get sh 2>&1; }

    dd if=/dev/zero of="$box/shared.img" bs=4096 count=1 2>/dev/null
    out=$(get_sh)
    assert_contains "$out" "not formatted yet" "a blank disk is said to be blank"
    assert_not_contains "$out" "Downloading from" "before anything is downloaded"
    rm -f "$box/shared.img"
    out=$(get_sh)
    assert_contains "$out" "Shared disk not found" "a missing disk too"
    assert_not_contains "$out" "Downloading from" "before anything is downloaded either"
    printf 'BD' > "$box/shared.img"
    mkdir -p "$box/sys/loop0/loop"; echo "$box/shared.img" > "$box/sys/loop0/loop/backing_file"
    out=$(get_sh)
    assert_contains "$out" "not free" "and a disk that is in use"
    assert_not_contains "$out" "Downloading from" "before the download"
    rm -rf "$box/sys/loop0"
    out=$(get_sh)
    assert_eq "$(cat "$box/mnt/Thing" 2>/dev/null)" "payload" "a free disk gets it"
    unset -f get_sh
    rm -rf "$box" iso/custom-software.json src.bin
}

test_downloader_again() {
    suite "--get a second time" || return 0

    local out status
    printf 'data' > roms/_test_src
    cat > iso/custom-software.json <<JSON
{"cds":{},"roms":{"_test_rom":{"name":"Test ROM","filename":"_test_placed.rom",
"url":"file://$REPO_ROOT/roms/_test_src","md5":"8d777f385d3dfec8815d20f7496026dc"}}}
JSON
    ./iso-downloader.sh --get _test_rom >/dev/null 2>&1
    out=$(./iso-downloader.sh --get _test_rom 2>&1) && status=0 || status=$?
    assert_eq "$status" "0" "getting an item that is already there succeeds"
    assert_contains "$out" "checksum matches" "after checking the file"
    rm -f iso/custom-software.json roms/_test_src roms/_test_placed.rom
}

test_menus() {
    suite "menus" || return 0

    local out status
    out=$(printf '1\n' | bash -c 'source lib/common.sh; menu p "Backgammon.iso" "Back"' 2>/dev/null)
    assert_eq "$out" "Backgammon.iso" "a name that begins with Back is not Back"
    out=$(printf '1\n' | bash -c 'source lib/common.sh; menu p "Nonesuch.iso"' 2>/dev/null)
    assert_eq "$out" "Nonesuch.iso" "nor is one that begins with None"
    bash -c 'source lib/common.sh; menu p A </dev/null' >/dev/null 2>&1 && status=0 || status=$?
    assert_eq "$status" "1" "end of input is not a choice"

    out=$(./run-mac.sh --create-config _test_game --arch m68k --installer marathon_trilogy </dev/null 2>&1)
    assert_contains "$out" "No m68k installer called" "a game is not an installer"
}

test_missing_tools() {
    suite "missing tools are named" || return 0

    local box out tool conf
    box=$(tool_dir)
    for tool in bash sh dirname uname cat; do
        ln -s "$(command -v "$tool")" "$box/$tool"
    done
    conf=$(make_vm notools 'ARCH="ppc"' 'HD_IMAGE="vms/_test_notools/hdd.qcow2"')
    out=$(PATH="$box" "$BASH" ./run-mac.sh --config "$conf" 2>&1)
    assert_contains "$out" "Not installed: jq curl unzip. Run ./install-deps.sh" "run-mac.sh stops at once"
    assert_not_contains "$out" "command not found" "without raw shell errors"

    sed '$d' install-deps.sh > "$box/lib.sh"
    cp -R lib "$box/lib"
    out=$(PATH="$box" "$BASH" -c "source '$box/lib.sh'; install_qemu_from_packages macos" "$box/lib.sh" 2>&1)
    assert_contains "$out" "Homebrew is not installed" "the package route says that Homebrew is missing"
    rm -rf "$box"
}

# The help after the first start fits the installer that is attached.
test_first_boot_help_per_installer() {
    suite "first-boot help for each system" || return 0

    local key words conf out
    for key in macos_x_leopard:"installation failed" macos_x_tiger:"Disk Utility and erase" \
        apple_legacy_recovery:"Mac OS 7.6.1" macos922:"Drive Setup; Disk Utility"; do
        words=${key#*:}
        key=${key%%:*}
        printf 'installer' > src.iso
        printf '{"cds":{"%s":{"url":"file://%s/src.iso","md5":null}}}\n' "$key" "$REPO_ROOT" \
            > iso/custom-software.json
        conf=$(make_vm "help_$key" 'ARCH="ppc"' "HD_IMAGE=\"vms/_test_help_$key/hdd.qcow2\"" \
            "DEFAULT_INSTALLER=\"$key\"")
        out=$(run_mac_stderr --config "$conf" --yes)
        assert_contains "$out" "$words" "$key has its own steps"
    done

    printf 'other' > iso/_test_own.iso
    conf=$(make_vm help_own 'ARCH="ppc"' 'HD_IMAGE="vms/_test_help_own/hdd.qcow2"' \
        'DEFAULT_INSTALLER="macos_x_leopard"')
    out=$(run_mac_stderr --config "$conf" --iso iso/_test_own.iso)
    assert_not_contains "$out" "installation failed" "another CD gets the general steps"
    rm -f iso/custom-software.json src.iso iso/_test_own.iso
}

test_database_url_check() {
    suite "database URL check" || return 0

    local box status
    box=$(tool_dir)
    stub "$box/curl" 'printf 500'
    PATH="$box:$PATH" ./tests/ci/check-database-urls.sh >/dev/null 2>&1 && status=0 || status=$?
    assert_eq "$status" "0" "a server error only warns"
    stub "$box/curl" 'printf 000; exit 28'
    PATH="$box:$PATH" ./tests/ci/check-database-urls.sh >/dev/null 2>&1 && status=0 || status=$?
    assert_eq "$status" "0" "so does a timeout"
    stub "$box/curl" 'printf 404'
    PATH="$box:$PATH" ./tests/ci/check-database-urls.sh >/dev/null 2>&1 && status=0 || status=$?
    assert_eq "$status" "1" "a definite 404 fails"
    rm -rf "$box"
}

# ---------------------------------------------------------------------------

# Downloads and prompts take a while; what was true before them is checked again.
test_checks_again_after_download() {
    suite "a disk that appears during a download" || return 0

    local box conf out dir="vms/_test_late" real
    box=$(tool_dir)
    conf=$(make_vm late 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"" 'DEFAULT_INSTALLER="_test_late"')
    local_installer _test_late
    real=$(PATH="$STUB_DIR/net:$PATH" command -v curl)
    stub "$box/curl" "mkdir -p '$REPO_ROOT/$dir'; echo theirs > '$REPO_ROOT/$dir/hdd.qcow2'; exec '$real' \"\$@\""
    out=$(PATH="$box:$PATH" run_mac_stderr --config "$conf" --yes)
    assert_contains "$out" "appeared while this script was waiting" "the VM is not started on it"
    assert_eq "$(cat "$dir/hdd.qcow2")" "theirs" "and it is left alone"
    assert_file_missing "$dir/pram.img" "before any PRAM is made"
    rm -f iso/custom-software.json iso/_test_late.iso src.iso
    rm -rf "$box"
}

test_files_guards() {
    suite "files the script must not damage" || return 0

    local dir="vms/_test_guard" conf out other

    conf=$(make_vm guard 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"")
    printf 'not a PRAM' > "$dir/pram.img"
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "is not a PRAM file" "a PRAM file of the wrong size is refused"
    assert_eq "$(cat "$dir/pram.img")" "not a PRAM" "and not patched"
    assert_file_missing "$dir/hdd.qcow2" "before a disk is made"

    printf 'disk' > "$dir/hdd.qcow2"
    for other in 'PRAM_FILE:hdd.qcow2' 'PRAM_FILE:shared.img' 'SHARED_DISK:hdd.qcow2'; do
        printf 'shared' > "$dir/shared.img"
        conf=$(make_vm guard 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"" "SHARED_DISK=\"$dir/shared.img\"" \
            "${other%:*}=\"$dir/${other#*:}\"")
        out=$(run_mac_stderr --config "$conf")
        assert_contains "$out" "are the same file" "two settings for one file are refused: $other"
        assert_eq "$(cat "$dir/hdd.qcow2" "$dir/shared.img")" "diskshared" "and nothing is written"
    done

    rm -rf "$dir"
    conf=$(make_vm guard 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"")
    out=$(run_mac_stderr --create-config _test_guard --arch m68k)
    assert_contains "$out" "already exists" "an existing VM is not made again"
    assert_contains "$(cat "$conf")" 'ARCH="ppc"' "and its config stays"

    perl -MIO::Socket::UNIX -e 'IO::Socket::UNIX->new(Local => shift, Listen => 1) or die' "$dir/monitor.sock"
    out=$(run_mac --config "$conf")
    assert_contains "$out" "unix:$dir/monitor.sock,server,nowait" "the monitor is beside the disk"
    assert_file_missing "$dir/monitor.sock" "and a socket left by an earlier run is removed first"
    rm -rf "$dir"
}

# What a slow download cannot be trusted to have left as it was, and Ctrl-C.
test_changes_during_download() {
    suite "a disk that changes during a download, and Ctrl-C" || return 0

    local box conf out status dir="vms/_test_late" real
    box=$(tool_dir)
    real=$(PATH="$STUB_DIR/net:$PATH" command -v curl)
    conf=$(make_vm late 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"" 'DEFAULT_INSTALLER="_test_late"')
    local_installer _test_late

    : > "$dir/hdd.qcow2"
    stub "$box/curl" "echo theirs > '$REPO_ROOT/$dir/hdd.qcow2'; exec '$real' \"\$@\""
    out=$(PATH="$box:$PATH" run_mac_stderr --config "$conf" --yes)
    assert_contains "$out" "was written to while" "a disk written to meanwhile is not installed over"
    assert_not_contains "$out" "Starting QEMU" "and no VM starts"

    : > "$dir/hdd.qcow2"
    rm -f iso/_test_late.iso
    stub "$box/curl" "sleep 30 9<'$REPO_ROOT/$dir/hdd.qcow2' >/dev/null 2>&1 & echo \$! > '$box/holder'; exec '$real' \"\$@\""
    out=$(PATH="$box:$PATH" run_mac_stderr --config "$conf" --yes)
    assert_contains "$out" "already running" "nor is a disk that another program opened meanwhile"
    kill "$(cat "$box/holder")" 2>/dev/null

    rm -f iso/_test_late.iso
    stub "$box/curl" "while [ \$# -gt 1 ]; do [ \"\$1\" = -o ] && echo part > \"\$2\"; shift; done; kill -INT \$PPID; sleep 1"
    PATH="$box:$PATH" run_mac_stderr --config "$conf" --yes >/dev/null && status=0 || status=$?
    assert_eq "$status" "130" "Ctrl-C during a download ends the script"
    assert_eq "$(find iso -name '.qemumac*' -o -name '_test_late.iso')" "" "and leaves no part of the file"
    rm -rf "$box" "$dir" iso/custom-software.json iso/_test_late.iso src.iso
}

# Refusals and messages that no other suite reaches.
test_refusals_and_messages() {
    suite "refusals and messages" || return 0

    local box out conf dir="vms/_test_say" shared
    box=$(tool_dir)
    shared="SHARED_DISK=\"$box/shared.img\""

    for out in '--arch sparc:--arch must be m68k or ppc' '--arch m68k --gpu radeon9700:needs --arch ppc' \
        '--arch ppc --gpu vga:--gpu must be std or radeon9700' '--installer none:need --arch'; do
        # shellcheck disable=SC2086  # the words are separate options
        assert_contains "$(run_mac_stderr --create-config _test_say ${out%%:*})" "${out#*:}" \
            "--create-config refuses ${out%%:*}"
    done
    : > vms/_test_say
    assert_contains "$(run_mac_stderr --create-config _test_say --arch ppc)" "Could not create" \
        "a file where the VM's folder goes is reported"
    rm -f vms/_test_say

    conf=$(make_vm say 'ARCH="ppc"' "HD_IMAGE=\"$dir\"" "$shared")
    assert_contains "$(run_mac_stderr --config "$conf")" "not a disk image file" "a folder is not a hard disk"

    conf=$(make_vm say 'ARCH="ppc"' "HD_IMAGE=\"$dir/hdd.qcow2\"" "$shared" 'DEFAULT_INSTALLER="_test_say"')
    local_installer _test_say
    out=$(run_mac_stderr --config "$conf")
    assert_contains "$out" "will be downloaded to iso/_test_say.iso" "a download is announced"
    assert_contains "$out" "the installer starts by itself" "the first boot steps know the default installer"
    assert_contains "$out" "Two disks are offered" "and tell the two disks apart"
    printf 'cd' > "$box/other.iso"
    : > "$dir/hdd.qcow2"
    out=$(run_mac_stderr --config "$conf" --iso "$box/other.iso")
    assert_contains "$out" "Using the ISO given" "--iso wins over the default installer"
    assert_contains "$out" "If you stop before installing" "and its steps are the general ones"

    stub "$box/qemu-img" 'exit 1'
    cp "$STUB_DIR"/qemu-system-* "$box/"
    out=$(PATH="$box:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$box/none" ./run-mac.sh --config "$conf" 2>&1)
    assert_not_contains "$out" "_test_say.iso" "a disk qemu-img cannot read is not installed over"
    rm -f "$dir/hdd.qcow2"
    out=$(PATH="$box:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$box/none" ./run-mac.sh --config "$conf" --iso "$box/other.iso" 2>&1)
    assert_contains "$out" "Failed to create disk image" "a disk that cannot be made is reported"
    rm -f "$box/qemu-img" "$box"/qemu-system-*

    conf=$(make_vm say 'ARCH="m68k"' "HD_IMAGE=\"$dir/hdd.qcow2\"" "$shared")
    out=$(run_mac --config "$conf" --iso "$box/other.iso")
    assert_contains "$out" "scsi-cd,scsi-id=" "the Quadra gets the CD"
    assert_contains "$out" "drive=shared0" "and the shared disk"
    out=$(run_mac --config "$conf")
    assert_not_contains "$out" "scsi-cd" "and no CD drive without one"

    stub "$box/dd" 'exit 1'
    assert_contains "$(PATH="$box:$PATH" run_mac_stderr --config "$conf")" "Could not set the boot device" \
        "a PRAM that cannot be written stops the start"
    rm -f "$dir/pram.img"
    assert_contains "$(PATH="$box:$PATH" run_mac_stderr --config "$conf")" "Failed to create PRAM" \
        "and so does one that cannot be made"
    rm -f "$box/dd"

    stub "$box/pactl" 'exit 0'
    stub "$box/qemu-system-m68k" 'case "$*" in "-audiodev help") printf "Available audio drivers:\nnone\npa\n" ;; *) exec '"$STUB_DIR"'/qemu-system-m68k "$@" ;; esac'
    out=$(OSTYPE=linux-gnu PATH="$box:$STUB_DIR:$PATH" QEMUMAC_QEMU_INSTALL_DIR="$box/none" \
        ./run-mac.sh --config "$conf" 2>/dev/null)
    assert_contains "$out" "pa,id=audio0" "a Linux host with a sound server uses it"

    rm -rf "$box" "$dir" iso/custom-software.json iso/_test_say.iso src.iso
}

# What a new config holds depends on the machine.
test_config_contents() {
    suite "new config contents" || return 0

    local arch conf
    for arch in m68k ppc; do
        rm -rf vms/_test_contents
        ./run-mac.sh --create-config _test_contents --arch "$arch" </dev/null >/dev/null 2>&1
        conf=$(cat vms/_test_contents/_test_contents.conf 2>/dev/null)
        if [[ "$arch" == m68k ]]; then
            assert_contains "$conf" "PRAM_FILE=" "a Quadra has a PRAM file"
            assert_contains "$conf" "HD_SCSI_ID=" "and SCSI IDs"
            assert_not_contains "$conf" "DISPLAY_GPU=" "and no display card"
        else
            assert_contains "$conf" "DISPLAY_GPU=" "a PowerPC Mac has a display card"
            assert_not_contains "$conf" "SCSI_ID=" "and no SCSI IDs"
            assert_not_contains "$conf" "PRAM_FILE=" "and no PRAM file"
        fi
    done
    rm -rf vms/_test_contents
}

# A disk whose lock cannot be written is not taken as free.
test_lock_unwritable() {
    suite "unwritable lock" || return 0
    [[ $EUID -ne 0 ]] || return 0

    local box
    box=$(tool_dir)
    : > "$box/d.img"
    chmod a-w "$box"
    assert_eq "$(bash -c "source lib/common.sh; lock_disk '$box/d.img'; echo \$?" 2>/dev/null)" "2" \
        "no lock file, no lock"
    chmod u+w "$box"
    rm -rf "$box"
}

# Failures of the programs asked about a disk, or used to change it.
test_failing_tools() {
    suite "a tool that fails" || return 0

    local box out common="source lib/common.sh"
    box=$(tool_dir)
    printf 'data' > "$box/f"

    out=$(bash -c "$common; lsof() { return 0; }; disk_open_by_process '$box/f'; echo \$?")
    assert_eq "$out" "0" "lsof finding a holder means in use"
    out=$(bash -c "$common; command_exists() { [[ \$1 != lsof ]] && command -v \$1 >/dev/null; }
        fuser() { return 0; }; disk_open_by_process '$box/f'; echo \$?")
    assert_eq "$out" "0" "so does fuser"

    local hfs="$common; source lib/shared-disk.sh"
    out=$(bash -c "$hfs; hls() { echo boom >&2; return 1; }; hfs_kind x; echo \$HFS_KIND" 2>&1)
    assert_contains "$out" "Could not read the shared disk: boom" "a failing hls is not 'no such file'"
    out=$(bash -c "$hfs; hls() { echo odd; }; hfs_kind x; echo \$HFS_KIND" 2>&1)
    assert_contains "$out" "Could not read the shared disk: odd" "nor is an answer it does not know"

    # An old file that differs is there; each step of replacing it can fail.
    local put="$hfs; REPLACE=true; hls() { echo :x; }
        hcopy() { [[ \$2 != */old ]] || echo other > \"\$3\$2\"; }
        hdel() { echo DELETED; }; hrename() { :; }"
    out=$(bash -c "$put; hcopy() { return 1; }; put_with_hfsutils '$box/f' x" 2>&1)
    assert_contains "$out" "so it was left alone" "an old file that cannot be read is kept"
    assert_not_contains "$out" "DELETED" "and not deleted"
    out=$(bash -c "$put; hdel() { return 1; }; put_with_hfsutils '$box/f' x" 2>&1)
    assert_contains "$out" "Could not replace 'x'" "a failed delete says where the new copy is"
    out=$(bash -c "$put; hrename() { return 1; }; put_with_hfsutils '$box/f' x" 2>&1)
    assert_contains "$out" "Could not rename the new copy" "so does a failed rename"
    rm -rf "$box"
}

# The answers that keep a disk or a file safe, asked of the functions directly.
test_library_guards() {
    suite "guards in lib/" || return 0

    local box disk out holder
    box=$(tool_dir)
    disk="$box/d.img"
    : > "$disk"
    mkdir -p "$box/sys/loop0/loop/backing_file" "$box/home/.hcwd" "$box/bin"

    out=$(QEMUMAC_SYSFS_BLOCK="$box/sys" bash -c "source lib/common.sh; disk_loop_attached '$disk'; echo \$?")
    assert_eq "$out" "2" "a loop device that cannot be read is unknown, not free"
    out=$(HOME="$box/home" bash -c "source lib/common.sh; hfs_listed '$disk'; echo \$?")
    assert_eq "$out" "2" "nor is a .hcwd that cannot be read"
    rmdir "$box/home/.hcwd"
    stub "$box/bin/hdiutil" 'exit 1'
    out=$(HOME="$box/home" PATH="$box/bin:$PATH" bash -c "source lib/common.sh; disk_attached_macos '$disk'; echo \$?")
    assert_eq "$out" "2" "nor when hdiutil fails"
    rm "$box/bin/hdiutil"
    out=$(HOME="$box/home" bash -c "source lib/common.sh; command_exists hdiutil || { disk_attached_macos '$disk'; echo \$?; }")
    [[ -z "$out" ]] || assert_eq "$out" "2" "or is missing"

    # An entry named 0-0 sorts first: every other trying process gives way.
    local look="source lib/common.sh; look_for_holders '$disk' '$disk.lock.0-0'; echo \$?"
    sleep 30 &
    holder=$!
    printf '%s\n\nheld\n' "$(uname -n)" > "$disk.lock.${holder}-1"
    assert_eq "$(bash -c "$look")" "1" "a live process that holds the lock has it"
    printf '%s\n\n' "$(uname -n)" > "$disk.lock.${holder}-1"
    assert_eq "$(bash -c "$look")" "3" "one still trying, after us, is waited for"
    printf '%s\nanother start\nheld\n' "$(uname -n)" > "$disk.lock.${holder}-1"
    assert_eq "$(bash -c "$look")" "0" "a number that is another process now holds nothing"
    assert_file_missing "$disk.lock.${holder}-1" "and the entry is removed"
    printf 'elsewhere\n\nheld\n' > "$disk.lock.${holder}-1"
    assert_eq "$(bash -c "$look")" "1" "another computer's entry is believed"
    rm "$disk.lock.${holder}-1"
    printf '%s\n\nheld\n' "$(uname -n)" > "$box/other.img.lock.${holder}-1"
    printf '%s\n\nheld\n' "$(uname -n)" > "$disk.lock.notes"
    assert_eq "$(bash -c "$look")" "0" "another disk's lock and other files are not ours"
    ln -s d.img "$box/link1"
    ln -s "$box/link1" "$box/link2"
    assert_eq "$(bash -c "source lib/common.sh; link_target '$box/link2'")" "$disk" "links are followed to the disk"
    kill "$holder" 2>/dev/null

    out=$(bash -c "source lib/common.sh; ITEM_URL=u ITEM_KEY=k ITEM_NICE=n ITEM_FILENAME=../x; require_download_fields; echo TAKEN" 2>&1)
    assert_not_contains "$out" "TAKEN" "a database file name with a path is refused"
    rm -rf "$box"
}

test_installer_checks() {
    suite "what the installer checks" || return 0

    local box out
    box=$(tool_dir)
    sed '$d' install-deps.sh > "$box/lib.sh"
    cp -R lib "$box/lib"
    stub "$box/qemu" 'exit 0'
    out=$(bash -c "source '$box/lib.sh'; check_qemu_features '$box/qemu' '$box/qemu'" "$box/lib.sh" 2>&1)
    assert_contains "$out" "Could not read the QEMU version" "an unreadable version is said to be unreadable"
    assert_not_contains "$out" "is older than" "and is not called too old"

    stub "$box/sudo" "echo \"\$*\" >> '$box/apt'"
    PATH="$box:$PATH" bash -c "source '$box/lib.sh'; install_runtime_dependencies linux" "$box/lib.sh" >/dev/null 2>&1
    assert_contains "$(cat "$box/apt" 2>/dev/null)" "lsof" "Linux gets lsof"
    out=$(PATH="$box:$PATH" bash -c "source '$box/lib.sh'
        command_exists() { [[ \"\$1\" != lsof ]]; }; detect_os() { echo linux; }
        verify_installation system" "$box/lib.sh" 2>&1)
    assert_contains "$out" "lsof not found" "and it is checked afterwards"
    rm -rf "$box"
}


main() {
    local tool missing=""
    for tool in jq zip unzip curl git; do
        command -v "$tool" >/dev/null 2>&1 || missing="$missing $tool"
    done
    command -v lsof >/dev/null 2>&1 || command -v fuser >/dev/null 2>&1 \
        || missing="$missing lsof(or-fuser)"
    [[ -z "$missing" ]] || { echo "The tests need:${missing}" >&2; exit 1; }
    enter_sandbox
    make_stubs
    forbid_network
    make_placeholder_rom

    test_script_hygiene
    test_shell_file_list
    test_shipped_configs
    test_shellcheck
    test_gnu_bsd_portability
    test_helpers
    test_md5_fallbacks
    test_database_integrity
    test_m68k_args
    test_ppc_args
    test_radeon_gpu
    test_radeon_refused
    test_local_qemu
    test_display_options
    test_qemu_version_floor
    test_audio_backend
    test_cross_platform_branches
    test_pram_boot_patch
    test_device_args_are_single_words
    test_arch_validation
    test_first_run_is_retryable
    test_shared_disk_locking
    test_shared_disk_override
    test_mount_shared_commands
    test_shared_disk_write_guard
    test_no_disk_before_validation
    test_explicit_iso_beats_default_installer
    test_download_extraction_failures
    test_downloader_guards
    test_shared_delivery_linux
    test_host_mounted_shared_disk
    test_already_running
    test_nothing_left_after_failure
    test_first_boot_help
    test_printed_commands
    test_install_old_qemu
    test_config_lines
    test_minimal_config
    test_create_config
    test_download_verification
    test_downloader_flags
    test_unknown_options
    test_unformatted_shared_disk
    test_installer_versions
    test_installer_packages
    test_installer_source_builds
    test_help_and_noninteractive
    test_disks_are_not_overwritten
    test_settings_do_not_leak
    test_bad_settings_leave_nothing
    test_machine_limits
    test_broken_custom_database
    test_blank_disk_gets_installer
    test_run_from_another_folder
    test_unknown_disk_state
    test_disk_locks
    test_mount_refusals
    test_shared_disk_refusals
    test_put_and_get
    test_linux_mounting
    test_hfs_put_and_get
    test_hfs_never_releases_yours
    test_hfs_disks_left_alone
    test_hfs_downloader
    test_database_fields
    test_shared_disk_checked_first
    test_downloader_again
    test_menus
    test_missing_tools
    test_first_boot_help_per_installer
    test_database_url_check
    test_files_guards
    test_changes_during_download
    test_refusals_and_messages
    test_library_guards
    test_failing_tools
    test_config_contents
    test_lock_unwritable
    test_installer_checks
    test_checks_again_after_download

    if [[ -s "$NETWORK_LOG" ]]; then
        TESTS_RUN=$((TESTS_RUN + 1))
        fail "no test asks the network for anything" "$(head -n 5 "$NETWORK_LOG")"
    fi

    printf '\n'
    if [[ $TESTS_FAILED -eq 0 ]]; then
        printf '%s%d passed%s\n' "$G" "$TESTS_RUN" "$N"
        exit 0
    fi
    printf '%s%d of %d failed%s\n' "$R" "$TESTS_FAILED" "$TESTS_RUN" "$N"
    exit 1
}

main "$@"
