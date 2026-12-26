#!/usr/bin/env bash
#
# Real HFS+ shared-disk test for Linux.
#
# The tests cover copying to and from the disk with a stubbed sudo and mount.
# This does the genuine article: formats an HFS+ volume,
# mounts it through qemumac, writes a file, unmounts, remounts and
# checks the file survived. Before that it confirms that a disk another process
# holds open is refused.
#
# Needs a Linux host with passwordless sudo, hfsprogs, and a kernel that can
# mount hfsplus. Usage: ./tests/ci/linux-shared-disk.sh
#

set -Eeuo pipefail

# shellcheck source=tests/ci/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
require_os Linux

# A disk and mount point of this test's own, inside the copy of the repo.
DISK="shared/ci-disk.img"
MOUNT_POINT="$CI_REPO_ROOT/mnt"
# Absolute: one command below is run from another folder.
export SHARED_DISK="$CI_REPO_ROOT/$DISK" QEMUMAC_MOUNT_POINT="$MOUNT_POINT"

cleanup() {
    if mountpoint -q "$MOUNT_POINT" 2>/dev/null; then
        sudo umount "$MOUNT_POINT" || return 0   # never delete a mounted tree
    fi
    remove_sandbox
}
trap cleanup EXIT

# ---------------------------------------------------------------------------

# First: it needs no HFS support in the kernel, so it is tested everywhere.
step "The in-use guard refuses a disk another process has open"
mkdir -p shared
qemu-img create -f raw "$DISK" 64M >/dev/null
# Holding the image open stands in for a running VM. Nothing arbitrates
# access to the image, so a host write underneath a guest corrupts the
# catalog - this refusal is the only thing preventing that.
exec 9<>"$DISK"
# Without descriptor 9 itself: the holder must be another process.
out=$("$QEMUMAC" shared mount 2>&1 9>&- || true)
exec 9>&-
echo "$out" | tail -3

grep -q "not free" <<<"$out" \
    || fail "qemumac did not refuse a disk held open by another process"
mountpoint -q "$MOUNT_POINT" && fail "it mounted the disk anyway"
echo "in-use guard held against a real mount"

step "Does this kernel support hfsplus?"
sudo modprobe hfsplus 2>/dev/null || true
if ! grep -qw hfsplus /proc/filesystems; then
    # A warning, not a pass: silently skipping would read as "covered".
    echo "::warning::kernel has no hfsplus support - the real mount was NOT exercised"
    echo "skip: no hfsplus in /proc/filesystems"
    exit 0
fi
command -v mkfs.hfsplus >/dev/null || fail "mkfs.hfsplus missing - install hfsprogs"
echo "hfsplus available"

step "Format a real HFS+ volume"
mkfs.hfsplus -v QemuMacTest "$DISK" >/dev/null
echo "formatted ${DISK}"

step "Mount through qemumac, deliver a file, release"
"$QEMUMAC" shared mount
mountpoint -q "$MOUNT_POINT" || fail "qemumac did not mount the disk"

echo "built-on-the-host" > "${MOUNT_POINT}/MyApp"
[[ -f "${MOUNT_POINT}/MyApp" ]] || fail "could not write to the mounted volume"

"$QEMUMAC" shared release
mountpoint -q "$MOUNT_POINT" && fail "shared release did not release the disk"
echo "mounted, wrote, released"

step "The file survives a round trip through the HFS+ volume"
"$QEMUMAC" shared mount
# No process holds the image open; only the loop device shows it is mounted.
out=$(QEMUMAC_MOUNT_POINT="$CI_REPO_ROOT/mnt2" "$QEMUMAC" shared mount 2>&1 || true)
grep -q "not free" <<<"$out" \
    || fail "a mounted shared disk was not detected as in use"
grep -q built-on-the-host "${MOUNT_POINT}/MyApp" \
    || fail "the delivered file did not persist across a remount"
"$QEMUMAC" shared release
echo "round trip OK"

step "shared put and get on the real volume"
# The whole point of the project: a host-built file onto a disk a classic Mac
# can read, and back.
mkdir -p "$CI_REPO_ROOT/out"
printf 'a-host-built-artifact' > "$CI_REPO_ROOT/MyApp.bin"
"$QEMUMAC" shared put MyApp.bin
mountpoint -q "$MOUNT_POINT" && fail "put left the disk mounted"
( cd "$CI_REPO_ROOT/out" && "$QEMUMAC" shared get MyApp.bin )
cmp -s MyApp.bin out/MyApp.bin || fail "the file did not come back unchanged"
echo "put and got through a real HFS+ volume"

printf '\nLinux shared disk: OK\n'
