#!/usr/bin/env bash
#
# Build QEMU from source through qemumac install, then check qemumac run
# prefers the local build and can launch a VM with it.
#
# This is the other half of the installer - clone the pinned release,
# configure with whatever optional dependencies are present, build, install
# into ./qemu-install. It takes tens of minutes, so CI runs it on demand and
# weekly rather than on every push.
#
# Usage: ./tests/ci/linux-source-build.sh
#
set -Eeuo pipefail

# shellcheck source=tests/ci/common.sh
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
require_os Linux

cleanup() {
    stop_vm
    remove_sandbox
}
trap cleanup EXIT

step "Build QEMU from source"
"$QEMUMAC" install --method stable --location local --yes

step "The local build exists and runs"
[[ -x qemu-install/bin/qemu-system-m68k ]] || fail "no local qemu-system-m68k"
[[ -x qemu-install/bin/qemu-system-ppc ]]  || fail "no local qemu-system-ppc"
./qemu-install/bin/qemu-system-m68k --version | head -1
./qemu-install/bin/qemu-system-ppc --version | head -1

step "qemumac prefers the local build"
command -v xvfb-run >/dev/null || fail "xvfb-run not installed"
mkdir -p vms/src_m68k
cat > vms/src_m68k/src_m68k.conf <<'CONF'
ARCH="m68k"
MACHINE_TYPE="q800"
RAM_SIZE="128M"
HD_SIZE="512M"
PRAM_FILE="vms/src_m68k/pram.img"
HD_IMAGE="vms/src_m68k/hdd.qcow2"
MAC_ADDRESS="08:00:07:c1:c1:03"
HD_SCSI_ID=6
CD_SCSI_ID=3
CONF

log="${TMPDIR:-/tmp}/qemumac-src.log"
start_vm "$log" xvfb-run -a "$QEMUMAC" run vms/src_m68k/src_m68k.conf --yes
sleep 25

grep -q "local QEMU build" "$log" || { cat "$log"; fail "did not use qemu-install/"; }
vm_process m68k >/dev/null || { cat "$log"; fail "the source-built QEMU did not start"; }
stop_vm

printf '\nLinux source build: OK\n'
