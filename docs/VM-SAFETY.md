# VM and shared-disk safety

## Preflight before writes
Run every failing check before creating anything, and create the hard disk last. `HD_IMAGE` counts as installed once something has been written to it (`qemu-img map`), so a blank one still gets its installer. `die()` inside `$(...)` exits only the subshell: check its status. An explicit `--iso` takes precedence over `DEFAULT_INSTALLER`.

## Never harm a disk
A script never deletes or overwrites a disk it did not make in that run. Make a new disk in a temporary folder beside its target, register only that folder for cleanup, and place the file with `place_new_file`, which refuses an existing one. Check again for a running VM and for the disk after prompts and downloads.
Settings come only from the VM's config (`lib/vm-config.sh`); `load_config` unsets them all first.

## Shared disk and VM identity
The shared disk permits one writer. `disk_in_use()` returns 0 for in use, 1 for free, 2 for unknown. Unknown is not free: gate writes on `shared_disk_is_writable()`. "In use" includes a host mount: a Linux loop device, `hdiutil` or `hmount`.
`run-mac.sh` refuses a VM whose `HD_IMAGE` is in use or cannot be checked, before it touches PRAM.
Assign a unique `MAC_ADDRESS` to each VM. Multi-threaded TCG is unstable and stays off. Never delete `qemu-install/` or `vms/`.

## QEMU feature gates
`QEMU_MIN_VERSION` permits unconditional arguments; probe only newer features. Raising the minimum needs the user's decision.
For `DISPLAY_GPU="radeon9700"`, probe `qemu_has_radeon` and `qemu_has_screamer`. Run `require_radeon` before `preflight_checks`. Add the card at slot 0x0E before other PCI devices. Never send Cocoa-only display suboptions to SDL.
