# QemuMac tests

## Offline checks
`cargo test` runs unit tests of the pure parts (`tests/unit/`) and behavioural tests of the program (`tests/*.rs`). The behavioural tests put stubs of QEMU, `curl`, `lsof` and `hdiutil` on PATH and point `QEMUMAC_HOME` and `QEMUMAC_QEMU_INSTALL_DIR` into a temporary folder. Never point them at real VMs: a test once launched them. Every discovered bug needs a regression test.
The macOS shared disk tests run the real `hfsutils` on a real HFS image (Ubuntu and Homebrew have it, Debian 13 does not). Without it they print `skipped`; with `QEMUMAC_TEST_NEEDS_HFS=1`, as in CI, that is a failure. A stub of an outside tool must copy behaviour seen in a run of that tool, not a guess. The `curl` stub serves `file://` addresses only. No test has to run alone: each makes its own folder for its files and locks, and a test that needs a taken port asks the system for one.

The one program has no library beside it: a module made `pub` for a test would hide what nothing uses, so tests run the program or are included in the module they test.

## Mutation testing
`cargo mutants` changes the program in one place at a time and wants a test to fail. `.cargo/mutants.toml` says which files it covers. Run it before a release (hours on 2 cores) or, for a change, `cargo mutants --in-diff <(git diff main)`; `--iterate` leaves out what an earlier run caught. Run it only in a container without network, with a copy of the repo and an empty `QEMUMAC_QEMU_INSTALL_DIR` mounted and nothing else of the host: a changed disk program may remove whatever it can reach.

Every survivor in `install.rs` and `doctor.rs` got a test. The other whole runs (969 changes, then `host.rs` and `ui.rs`, 81 changes), and the runs over lines changed since, left these uncaught, each because no test on Linux can tell the difference:
- `host.rs` `Host::detect`: without the `linux` arm, `QEMUMAC_OS=linux` still means Linux on a Linux machine; only a Mac tells them apart.
- `files.rs` `place_new`, `catalog.rs` `new_folder`: another program makes the file or folder between two calls.
- `files.rs` `without_hard_links`: without the guard, a name that is taken is tried once more by claiming it, which gives the same answer.
- `proc.rs` `wait`: `/` for `*` only makes the wait busy; what it returns is the same.
- `lock.rs` `DiskLock::take`: the flags share no bit, so `^` is `|`. `keep_across_exec`: `fcntl` on the program's own open file does not fail.
- `fetch.rs` `size_of`: a size of 0 and no size both ask the disk for no room.
- `fetch.rs` `require_room` and `extract`: `>=` for `>` differs only when the file is exactly the free space, which no test can hold still.
- `config.rs` `read_line_of`: `<=` for `<` differs only for a `#` straight after a value, which is read as part of the value.
- `shared.rs` `has_resource_fork`: only a Mac gives a file a second fork, so the test of it is compiled for macOS alone.

`cargo mutants` reports a change that makes tests wait out their time limits as a timeout, not as caught. Read its log: a test already `FAILED` there settles it. So does a change that makes a loop endless, as in `all_zero`, `ui.rs` `read_line` and the retry loop of `fetch.rs` `curl`, where a test never ends, or reads 16 GiB of empty disk through. Otherwise run it again on a quiet machine.

## CI
`.github/workflows/ci.yml`: `cargo fmt --check`, `tests/ci/health.sh` (`cargo health`, which is clippy with the limits of `Cargo.toml` and `clippy.toml`: complexity, function length, anything unused; then `jscpd` for copied code), ShellCheck of the CI scripts (`tests/ci/shellcheck.sh`), and `cargo test` on Ubuntu 24.04 and 26.04 (x86_64), Ubuntu 24.04 aarch64, and macOS on Apple silicon and Intel. The scripts in `tests/ci/` use real QEMU and skip on the wrong OS: `linux-integration.sh`, `linux-shared-disk.sh` and `macos-integration.sh`. Offline R300 tests in the QEMU fork are described in `docs/build-test-bench.md`. `git config core.hooksPath .githooks` runs the offline checks before each push.

A `v*` tag that matches the version in `Cargo.toml` builds the release files and publishes them with `SHA256SUMS`.

## Moving the QEMU pins

Both source builds are fixed to a commit and check it after downloading. The pins are constants at the top of `src/install.rs`.

- Stable: `STABLE_TAG` and `STABLE_COMMIT`. Change both, then run `tests/ci/linux-source-build.sh`.
  To build another tag once: `QEMU_STABLE_TAG=<tag> qemumac install --method stable`.
  That tag is not checked against a commit.
- Radeon: `RADEON_COMMIT`, one line, which the tests read. To build the newest work on a branch instead:
  `RADEON_QEMU_BRANCH=radeon-9700 qemumac install --method radeon`.

The source builds (`tests/ci/linux-source-build.sh`, `tests/ci/macos-radeon-build.sh`)
take tens of minutes, so CI runs them weekly and on demand, not on every push.

## Live smoke
VM launch and shared-disk commands are in `docs/build-test-bench.md`. Read `docs/VM-SAFETY.md` before a live run; `docs/vm-tiger3d.md` describes the fleet guest and its validation limits.
