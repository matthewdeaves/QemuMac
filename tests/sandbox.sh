#!/usr/bin/env bash
#
# Sourced by the tests. They run in a throwaway copy of the repo, so they can
# never delete or alter the user's VMs, disks, media, ROM or QEMU build.

# copy_repo_to <empty-dir>: the scripts, the database, the VM configs and the
# firmware. No disk images, media, shared disk or QEMU build.
copy_repo_to() {
    local dest="$1" src conf
    src="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
    mkdir -p "$dest/iso" "$dest/roms" "$dest/shared" "$dest/vms" || return 1
    cp "$src"/*.sh "$dest/" || return 1
    cp -R "$src/lib" "$src/tests" "$src/docs" "$dest/" || return 1
    cp -R "$src/roms/radeon" "$dest/roms/" || return 1
    cp "$src/iso/software-database.json" "$dest/iso/" || return 1
    for conf in "$src"/vms/*/*.conf; do
        mkdir -p "$dest/vms/$(basename "$(dirname "$conf")")" || return 1
        cp "$conf" "$dest/vms/$(basename "$(dirname "$conf")")/" || return 1
    done
}
