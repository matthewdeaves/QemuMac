# QemuMac tests

## Offline checks
Run `./tests/run-tests.sh [filter]`. Tests stub QEMU on PATH and check behaviour, not source text. Every discovered bug needs a regression test.
The suite needs `jq`, `zip`, `unzip`, `curl`, `git` and `lsof` or `fuser`. It runs in a throwaway copy of the repo and stops only processes it started; keep new tests to that.
The macOS shared disk tests also need `hfsutils` (Ubuntu and Homebrew have it, Debian 13 does not). They run the real tools on a real HFS image, with only `uname` and `hdiutil` stubbed. Without it they print SKIPPED; with `QEMUMAC_REQUIRE_HFSUTILS=1`, as in CI, that is a failure. A stub of an outside tool must copy behaviour seen in a run of that tool, not a guess. A `curl` stub refuses every address but `file://` and loopback, and the run fails if anything asked for another.
Set `QEMUMAC_QEMU_INSTALL_DIR` to an empty directory in tests, or a test can launch real VMs. Platform conventions: `docs/SHELL.md`.

## CI
ShellCheck must be clean at `-S warning`; an inline `# shellcheck disable=` needs a reason. List new scripts in `tests/shell-files.txt`; CI steps call scripts under `tests/ci/`.
The Radeon build check is `tests/ci/macos-radeon-build.sh`. Offline R300 tests in the QEMU fork are described in `docs/build-test-bench.md`.

CI runs the suite on Ubuntu 24.04, 26.04 and macOS. The other checks use real QEMU and skip on the wrong OS: `tests/ci/linux-integration.sh`, `linux-shared-disk.sh` and `macos-integration.sh`. `git config core.hooksPath .githooks` runs the checks before each push.

## Moving the QEMU pins

Both source builds are fixed to a commit and check it after downloading.

- Stable: `QEMU_STABLE_RELEASE` and `QEMU_STABLE_COMMIT` at the top of `install-deps.sh`.
  Change both to move to a newer release, then run `tests/ci/linux-source-build.sh`.
  To build another tag once: `QEMU_STABLE_TAG=<tag> ./install-deps.sh --method stable`.
  That tag is not checked against a commit.
- Radeon: `RADEON_QEMU_PIN` in `lib/common.sh`. To move it, change that one line. To build
  the newest work on a branch instead:
  `RADEON_QEMU_BRANCH=radeon-9700 ./install-deps.sh --method radeon`.

The source builds (`tests/ci/linux-source-build.sh`, `tests/ci/macos-radeon-build.sh`)
take tens of minutes, so CI runs them weekly and on demand, not on every push.

## Live smoke
VM launch and shared-disk commands are in `docs/build-test-bench.md`. Read `docs/VM-SAFETY.md` before a live run; `docs/vm-tiger3d.md` describes the fleet guest and its validation limits.
