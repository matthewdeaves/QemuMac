# QEMU builds

QemuMac needs QEMU 8.2 or later with the `m68k` and `ppc` targets, and checks this before
it starts a VM. Homebrew's package is usually current. Ubuntu's is older but works. Tested
on Ubuntu 24.04, 26.04 and macOS.

`./qemumac install` offers three routes. Without menus:

```bash
./qemumac install --method packages
./qemumac install --method stable --location local
./qemumac install --method radeon --location local    # macOS only
```

A source build takes 20 to 40 minutes and several GB. It is downloaded into
`qemu-source/`; an existing `qemu-source/` is replaced only after you agree, or with
`--replace`, and only once its successor has arrived. A download that fails or is
interrupted leaves nothing behind: run the command again. A local build goes to
`qemu-install/`, which QemuMac prefers over the QEMU
on `PATH`. A build that is there already is replaced, a Radeon build by a stable one too: you
are told which commit it is and asked, and in a script it takes `--replace`. The commit built is
printed and written to `qemu-install/BUILD_INFO`.

To build by hand on macOS, keep Apple's tools first: `PATH=/usr/bin:$PATH make`. Another
Mac toolchain's `Rez` on `PATH` breaks the signing step. `./qemumac install` handles this.

## Limits of the packaged and release builds

- On macOS, stock QEMU (Homebrew or the release build) may crash when a guest shuts down
  in its window. The guest has already shut down by then. The Radeon build fixes this.
- Mac OS 9 and Mac OS X have no sound.

## The Radeon build

The card is not in upstream QEMU. It lives on the `radeon-9700` branch of
[matthewdeaves/qemu](https://github.com/matthewdeaves/qemu/tree/radeon-9700), on top of
QEMU 11.2, from [ppcosxkvm](https://github.com/matthewdeaves/ppcosxkvm) and
[PowerEmu](https://github.com/Spartan0285/PowerEmu).

- The 3D engine is translated to Metal, so the build is offered on macOS only (developed
  on Apple Silicon).
- It adds the Screamer sound chip, which QemuMac wires up when the QEMU has it.
- It fixes two Cocoa window faults: the window opens at the guest's size, and shutting a
  guest down no longer crashes QEMU.
- The firmware it needs is in `roms/radeon/` (see its `README.md`) and built into `qemumac`.
- The pin moved from `623dde310d` to `fdee9661df`, which stops multisampled pictures
  writing past a buffer in the host's memory. A build made before that has the fault: run
  `./qemumac install --method radeon` again.
- Tested on the commit pinned before (`623dde310d`):
  - Mac OS 9 with the Radeon attached reached the desktop on Linux. This was before the
    branch's last fixes to PowerPC memory mapping.
  - Tiger with the Radeon hangs at the grey spinner with the software renderer, before
    and after those fixes.
  - The Metal renderer is proved only by the fork's macOS build and its offline tests.
