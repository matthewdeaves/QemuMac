# QEMU builds

QemuMac needs QEMU 8.2 or later with the `m68k` and `ppc` targets, and `run-mac.sh`
checks this. Homebrew's package is usually current. Ubuntu's is older but works. Tested
on Ubuntu 24.04, 26.04 and macOS.

`install-deps.sh` offers three routes. Without menus:

```bash
./install-deps.sh --method packages
./install-deps.sh --method stable --location local
./install-deps.sh --method radeon --location local    # macOS only
```

A source build takes 20 to 40 minutes and several GB. It is downloaded into
`qemu-source/`; an existing `qemu-source/` is replaced only after you agree, or with
`--replace`. A local build goes to `qemu-install/`, which `run-mac.sh` prefers over the QEMU
on `PATH`. The script prints the commit it built. Each build is fixed to a commit
(see [Moving the QEMU pins](TESTING.md#moving-the-qemu-pins)).

To build by hand on macOS, keep Apple's tools first: `PATH=/usr/bin:$PATH make`. Another
Mac toolchain's `Rez` on `PATH` breaks the signing step. `install-deps.sh` handles this.

## The Radeon build

The card is not in upstream QEMU. It lives on the `radeon-9700` branch of
[matthewdeaves/qemu](https://github.com/matthewdeaves/qemu/tree/radeon-9700), on top of a
QEMU release, from [ppcosxkvm](https://github.com/matthewdeaves/ppcosxkvm) and
[PowerEmu](https://github.com/Spartan0285/PowerEmu).

- The 3D engine is translated to Metal, so the build is offered on macOS only (developed
  on Apple Silicon).
- It adds the Screamer sound chip; `run-mac.sh` wires it up when the QEMU has it.
- It fixes two Cocoa window faults: the window opens at the guest's size, and shutting a
  guest down no longer crashes QEMU.
- The firmware it needs ships in `roms/radeon/` (see its `README.md`).
- Tested with Tiger 10.4.11.
