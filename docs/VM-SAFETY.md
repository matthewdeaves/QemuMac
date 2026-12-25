# VM and shared-disk safety

## Preflight before writes
Run every failing check before creating anything, and put a new hard disk at `HD_IMAGE` last (`src/run.rs`). `HD_IMAGE` counts as installed once something has been written to it (`qemu-img map`), so a blank one still gets its installer. A disk that cannot be read counts as written. An explicit `--iso` takes precedence over `DEFAULT_INSTALLER`.

## Never harm a disk
The program never deletes or overwrites a disk it did not make in that run. Make a new disk in a temporary folder beside its target, register only that folder for cleanup, and place the file with `files::place_new`, which refuses an existing one. Check again for a running VM and for the disk after prompts and downloads.
Settings come only from the VM's config (`src/config.rs`), which is parsed and never run.

## Shared disk and VM identity
The shared disk permits one writer. `inuse::disk_use` answers in use, free or unknown. Unknown is not free: the host writes only on `Use::Free`. "In use" includes a host mount: a Linux loop device, `hdiutil` or `hmount`. The refusal names the process where `lsof` lists it.
A VM whose `HD_IMAGE` is in use or cannot be checked is refused, before PRAM is touched. QemuMac's own starts are kept apart by `flock` on `<disk>.qemumac.lock`, which QEMU inherits (`src/lock.rs`); the lock file is never removed. A PRAM file and the shared disk are locked the same way, and QEMU's monitor socket is `<disk>.sock`, so it is the property of whoever holds the disk.
Assign a unique `MAC_ADDRESS` to each VM. Multi-threaded TCG is unstable and stays off. Never delete `qemu-install/` or `vms/`.

## QEMU feature gates
`qemu::MIN_VERSION` permits unconditional arguments; probe only newer features. Raising the minimum needs the user's decision.
For `DISPLAY_GPU="radeon9700"`, probe for the Radeon and the Screamer, and require the Radeon before anything is made. Add the card at slot 0x0E before other PCI devices. Never send Cocoa-only display suboptions to SDL.
