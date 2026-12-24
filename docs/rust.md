# qemumac: design of the Rust program

One binary, `qemumac`, replaces the four shell scripts and their libraries.

## Commands

| Old | New |
|---|---|
| `./run-mac.sh` | `./qemumac` (or `./qemumac run`) |
| `./run-mac.sh -c NAME [--iso F] [--boot-from-cd] [-y]` | `./qemumac run NAME [--iso F] [--boot-from-cd] [-y]` |
| `./run-mac.sh --create-config NAME [--arch ...]` | `./qemumac new NAME [--arch ...]` |
| `./iso-downloader.sh` | `./qemumac download` |
| `./iso-downloader.sh --list` | `./qemumac list software` |
| `./iso-downloader.sh --get KEY` | `./qemumac download KEY` |
| `./mount-shared.sh` | `./qemumac shared mount` |
| `./mount-shared.sh -u` | `./qemumac shared release` |
| `./mount-shared.sh --list / --put F / --get N` | `./qemumac shared list / put F / get N` |
| `SHARED_DISK=x ./mount-shared.sh` | `./qemumac shared mount --disk x` (the variable still works) |
| `./install-deps.sh` | `./qemumac install` |
| (none) | `./qemumac list`, `./qemumac doctor` |

No shims named like the old scripts are kept. A shim could only work after the
binary has been fetched, so it would save one line of typing and keep the shell
the rewrite removes. The table is in the README instead.

## The QemuMac folder

Configs, disks, downloads and `qemu-install/` are found as before, relative to
one folder: `QEMUMAC_HOME` if set; else the folder of the binary (a build in a
checkout uses the checkout, a binary in a `bin` folder uses `~/QemuMac`). The
current directory is never consulted.

The software database, the Radeon firmware and the shipped VM configs are built
into the binary, so one downloaded file is enough. Files on disk take precedence
and are never overwritten; the shipped VMs are written only when there is no
`vms/` folder yet.

## Layers

- Pure: `config` (parser, settings, writer), `db`, `qemu` (command line),
  `hfs` (parsing what hfsutils and HFS volumes say), `cli`. No files, no
  processes.
- Outside world: `files`, `lock`, `inuse`, `fetch`, `shared`, `install`,
  `doctor`, `run`.

## Config files

The same `NAME="value"` files, read by a parser that runs nothing. It takes
double quotes, single quotes, backslash escapes, `export`, a trailing `;` or
comment, and the only expansions are `$HOME`, `${HOME}` and a leading `~/`.
Anything else is refused with the file and line.

## Locks

`flock` on `<disk>.qemumac.lock`, beside the file the disk path resolves to. The
descriptor stays open across `exec`, so the lock lasts exactly as long as QEMU
and the kernel drops it however QEMU ends. The lock is on a separate file, not
on the image: on macOS `flock` and the `fcntl` locks QEMU puts on an image are
one mechanism and would refuse each other. The lock file is never removed
(removing a locked file lets two programs each lock "the" file). Entries left by
a VM that the shell version started (`<disk>.lock.<pid>-<random>`) are still
honoured. The lock only keeps QemuMac's own starts apart; whether anything else
has a disk is still asked of `lsof`/`fuser`, loop devices, `hdiutil` and
`~/.hcwd`, and "cannot tell" never counts as free.

## Dependencies

| Crate | Why |
|---|---|
| `serde_json` | the software database (was `jq`) |
| `md-5` | download checksums (was `md5sum`/`md5`) |
| `zip` (deflate only) | two zipped downloads (was `unzip`) |
| `libc` | `flock`, `isatty`, signals |

Versions are exact and `Cargo.lock` is in git. No async runtime and no argument
parsing crate. Downloads use the system `curl`: macOS ships it, the database has
`ftp://` addresses that the small Rust HTTP crates cannot fetch, and it keeps TLS
and certificates the job of the operating system. HFS disks stay with
`hfsutils` (macOS) and the kernel's mount (Linux); no small, trusted crate
writes HFS. A user needs: QEMU 8.2 or later, `curl`, `lsof` or `fuser`
(Linux), and `hfsutils` (macOS, for the shared disk). `qemumac install` adds
them.
