#!/usr/bin/env bash
#
# macOS integration test: installs QEMU through qemumac install's Homebrew
# path, then checks the resulting build against real QEMU.
#
# The tests stub QEMU and brew, so a wrong formula name or a
# broken feature probe would only surface on a user's machine.
#
# qemumac run then boots a 68k and a PowerPC VM on it, with only the Cocoa
# window replaced by none: a CI runner may have no window server.
#
# Usage: ./tests/ci/macos-integration.sh
#

set -Eeuo pipefail

# shellcheck source=tests/ci/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
require_os Darwin
trap remove_sandbox EXIT

# ---------------------------------------------------------------------------

step "Install QEMU through qemumac install (Homebrew path)"
"$QEMUMAC" install --method packages --yes

step "Both QEMU targets and the runtime tools are present"
qemu-system-m68k --version | head -1
qemu-system-ppc --version | head -1
qemu-img --version | head -1
command -v curl >/dev/null || fail "curl missing"
command -v hmount >/dev/null || fail "hfsutils missing - the shared disk needs it on macOS"

step "The QEMU Homebrew ships clears the version floor"
assert_qemu_at_least_floor qemu-system-m68k
assert_qemu_at_least_floor qemu-system-ppc

step "Cocoa zoom-to-fit is present, as the floor promises"
# qemumac does not probe for this - it passes it unconditionally. If a
# real build ever lacked it, VMs would fail to launch on macOS with nothing
# but a QEMU parameter error to go on.
# `if`, not `grep -q ... && fail`: under set -e a non-matching grep makes the
# whole && list return non-zero and kills the script on the success path.
zoom_probe=$(qemu-system-m68k -M q800 -display cocoa,zoom-to-fit=on -bios /nonexistent 2>&1 || true)
if grep -q "is unexpected" <<<"$zoom_probe"; then
    fail "this QEMU rejects zoom-to-fit, which qemumac passes unconditionally"
fi
echo "  zoom-to-fit accepted"

step "The Quadra framebuffer accepts the modes the docs promise"
# README states 640x480 and 800x600 support 24-bit, 1152x870 does not. If that
# ever stops being true the documented DISPLAY_RES values become wrong.
probe_mode() {
    local mode="$1" out
    out=$(qemu-system-m68k -M q800 -g "$mode" -display none -bios /nonexistent 2>&1 || true)
    ! grep -q "unknown display mode" <<<"$out"
}
for mode in 640x480x24 800x600x24 1152x870x8; do
    probe_mode "$mode" || fail "q800 rejected ${mode}, which the docs list as valid"
    echo "  ${mode} accepted"
done
if probe_mode 1152x870x24; then
    warn "1152x870x24 is now accepted - the docs say it is not; they may need updating"
else
    echo "  1152x870x24 correctly rejected"
fi

step "Quadra 800 audio is available in this build"
qemu-system-m68k -M q800,help 2>&1 | grep audiodev >/dev/null \
    || fail "this QEMU has no q800 audiodev - qemumac's audio selection assumes it"
echo "  audiodev supported"

step "qemumac run boots a PowerPC VM"
assert_qemumac_boots ppc

step "The guest actually executes and draws"
rom_kind=$(ensure_rom)
if [[ "$rom_kind" == "real" ]]; then
    assert_guest_draws qemu-system-m68k

    step "qemumac run boots a 68k VM"
    assert_qemumac_boots m68k

    step "Negative control"
    assert_rejects_bad_device qemu-system-m68k
else
    warn "only a placeholder ROM is available - guest execution was NOT verified"
fi

printf '\nmacOS integration: OK\n'
