# QEMU builds

`install-deps.sh` offers three routes. Without menus:

```bash
./install-deps.sh --method packages
./install-deps.sh --method stable --location local
./install-deps.sh --method radeon --location local    # macOS only
```

A source build clones into `qemu-source/`. An existing `qemu-source/` is replaced only
after you agree, or with `--yes`. A local build goes to `qemu-install/`, which
`run-mac.sh` prefers over the QEMU on `PATH`. Both print the commit they built.

## Versions

- Stable: the release named by `QEMU_STABLE_TAG` at the top of `install-deps.sh`. Change
  it there to move to a newer release, then run `tests/ci/linux-source-build.sh`.
  For one build: `QEMU_STABLE_TAG=v11.2.0 ./install-deps.sh --method stable`.
- Radeon: `RADEON_QEMU_BRANCH` in `lib/common.sh`, a branch or tag of the fork. It can be
  set in the environment in the same way.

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

## Checks in CI

The source builds (`tests/ci/linux-source-build.sh`, `tests/ci/macos-radeon-build.sh`)
take tens of minutes, so CI runs them weekly and on demand, not on every push.
