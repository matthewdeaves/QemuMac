# QemuMac

One program, `qemumac`, that runs classic Macs in QEMU on macOS or Ubuntu: a 68k Quadra 800
and a PowerPC Power Mac G4, with a shared disk for moving files between your computer and
the Mac. Three commands to a running Mac. The first, on **macOS**:

```bash
mkdir -p ~/QemuMac && cd ~/QemuMac && curl -fL https://github.com/matthewdeaves/QemuMac/releases/latest/download/qemumac-macos-universal.tar.gz | tar xz
```

on **Ubuntu** (x86_64 or aarch64; Ubuntu Desktop does not come with `curl`):

```bash
sudo apt-get update && sudo apt-get install -y curl && mkdir -p ~/QemuMac && cd ~/QemuMac && curl -fL https://github.com/matthewdeaves/QemuMac/releases/latest/download/qemumac-linux-$(uname -m).tar.gz | tar xz
```

then on both:

```bash
./qemumac install     # choose "Package manager"
./qemumac             # choose 68k_quadra_800
```

Each release lists checksums in `SHA256SUMS`. To update, run the same download line again:
it replaces `qemumac` and `LICENSE` and leaves your VMs, disks and downloads alone.

Use it to run old software, or for classic Mac development: build on your own computer with
modern tools, put the result on the shared disk, and run it under Mac OS 7, 8, 9 or X.

![Development loop: build on the host, copy to the shared disk, run in the VM](docs/dev-loop.svg)

[Documentation index](docs/README.md)

## From nothing to a booted Mac

**You need**

- macOS with [Homebrew](https://brew.sh) installed, or Ubuntu 24.04 / Debian 13 or later with
  `sudo`. Older releases ship a QEMU older than the 8.2 this needs.
- `curl`, to fetch the program and what it downloads. macOS has it.
- A desktop session: QEMU opens a window (SDL on Ubuntu, Cocoa on macOS). `run` and `doctor`
  say so, before anything is made, when there is none or QEMU was built without it.
- About 5 GB of free disk for the first VM. The download is about 600 MB.
- About half an hour, mostly downloading and the Mac OS installer. A slow connection
  takes longer.

**Get it.** The three commands above put everything in `~/QemuMac`: the one program, and
beside it, as you use it, your VMs, disks and downloads. To build it yourself instead you need Rust
1.88 or later from [rustup](https://rustup.rs) (the `cargo` that `apt` installs on Ubuntu 24.04
and Debian 13 is older). Clone this repository and run `cargo build --release`; the program is then
`target/release/qemumac` and uses the folder you cloned.

**Install the tools.** `./qemumac install` shows each command before it runs and asks before
it uses `sudo`.

**Start your first VM.** Start with `68k_quadra_800` (Mac OS 7.6.1). It is the smallest to
set up, has sound and runs on the packaged QEMU on both systems.

```bash
./qemumac             # menus; or: ./qemumac run 68k_quadra_800
```

The first run downloads the ROM and the installer CD, creates a 2 GB hard disk and the
shared disk, and boots from the CD.

**At the first boot**, in the window that opens:

1. Start Drive Setup and initialise the hard disk, the **2 GB** one.
2. The **512 MB** disk is the shared one. Initialise it too. Mac OS 7.6.1 offers no choice of
   format; what it makes is what later systems call **Mac OS Standard (HFS)**, which your computer
   can read.
3. Run the installer and choose the hard disk.
4. Shut down from the Finder's Special menu.
5. Run `./qemumac` again, choose the VM, then **None (Boot from hard disk)**.

If you stop before initialising the hard disk, run again and the installer starts by itself.
After that, choose the installer in the ISO list and boot from it.

## The VMs

| VM | System | Download | Hard disk |
|---|---|---|---|
| `68k_quadra_800` | Mac OS 7.6.1 (start here) | 600 MB | 2 GB |
| `68k_quadra_800_os753` | Mac OS 7.5.3, from your own CD | the ROM only | 2 GB |
| `power_mac_g4_os9` | Mac OS 9.2.2 | 500 MB | 10 GB |
| `power_mac_g4_tiger` | Mac OS X 10.4 Tiger | 3.8 GB | 10 GB |
| `power_mac_g4_leopard` | Mac OS X 10.5 Leopard | 8 GB | 10 GB |
| `power_mac_g4_tiger_3d` | Tiger with 3D graphics and sound (macOS, [Radeon build](#3d-acceleration-mac-os-x)) | 3.8 GB | 20 GB |

The last column is the size the hard disk can grow to. It starts small.

| Machine | Runs |
|---|---|
| Quadra 800 | Mac OS 7.1 to 8.1 |
| Power Mac G4 | Mac OS 9 and Mac OS X up to 10.5 |

### First boot of the other VMs

`qemumac` prints these steps too, when it starts a VM with an empty hard disk. Such a VM
starts only with a CD: its default installer, or one named with `--iso`.

- **Mac OS 7.5.3.** The database has no 7.5.3 CD, so this VM downloads no installer. With
  your own CD image: `./qemumac run 68k_quadra_800_os753 --iso <your CD> --boot-from-cd`.
  Then follow the steps above.
- **Mac OS 9.2.2.** Initialise the hard disk with Drive Setup, install, shut down, and run
  again from the hard disk.
- **Tiger.** In the installer, open Disk Utility and erase the hard disk, then install.
  When the Mac restarts into the installer again, close the window and run the VM again.
- **Leopard** takes two passes. Erase the hard disk with Disk Utility and let the install
  finish. It reports that the installation failed, which is expected. Choose the hard disk
  as the startup disk; the Mac restarts from the CD. Close the window at the language
  screen, then run the VM again and it starts from the hard disk.

## Words used here

- **Host and guest**: the host is your own computer. The guest is the Mac running in QEMU.
- **Hard disk**: the VM's own disk, a file in its folder under `vms/`.
- **Shared disk**: a disk image, `shared/shared-disk.img`, that the host and every VM can
  read and write, one at a time.
- **Mac OS Standard (HFS)**: the classic Mac file system.
- **Mac OS Extended (HFS+)**: its successor, which Mac OS X uses unless told otherwise.
- **ROM**: a copy of the Mac's built-in start-up chip. The Quadra needs one.
- **PRAM**: the small memory a Mac keeps settings in while switched off. For the Quadra,
  `qemumac` writes into it which disk to boot.
- **ISO**: an image of a CD.
- **qcow2**: QEMU's disk image format. The file grows as the guest writes.

## Known limits

- Mac OS 9 and Mac OS X have no sound on the packaged QEMU. The Radeon build adds it.
- On macOS, Homebrew's QEMU may crash when a guest shuts down in its window. The Radeon
  build fixes this.
- 3D graphics need macOS and Mac OS X. Mac OS 9 has no driver for the card.
- On the Quadra, millions of colours work only at 640x480 and 800x600.
- The shared disk has one user at a time. `lsof` without `sudo` sees only your own
  programs, so do not use one shared disk from two accounts.
- `shared list`, `put` and `get` reach only the top of the shared disk, not its folders.
- On a macOS host the shared disk has to be Mac OS Standard (HFS): `qemumac` cannot open a
  Mac OS Extended (HFS+) one there.
- Linux does not write journaled Mac OS Extended (HFS+), which Mac OS X makes by default.
- A plain copy of a classic Mac application breaks it
  ([resource forks](#resource-forks)).
- Ctrl-C, or closing the terminal, during `shared put` waits for the copy to finish first.
  `kill -9` or a power cut in the middle of one cannot be held off, and can leave a shared disk
  that no longer mounts: `hfsutils` cannot repair it. Then write nothing more to it and keep a
  copy of its file. Keep the originals of what you put there.

## What gets installed

`./qemumac install` adds QEMU 8.2 or later, `curl`, `hfsutils` (to reach the shared disk) and
on Ubuntu and Debian `lsof` (to tell whether a disk is in use). Debian 13 has no `hfsutils`
package: the install goes on without it, and [the shared disk](#the-shared-disk) is mounted with
`sudo` instead.
It offers your package manager, a source build of a fixed QEMU release, and on macOS a build
with the Radeon card. See [QEMU builds](docs/QEMU-BUILDS.md). `./qemumac doctor` says what is
there and what is missing, and changes nothing.

## The shared disk

Every VM sees the shared disk. It is made blank; initialise it once inside a VM as Mac OS
Standard (HFS), with Drive Setup, or Disk Utility on Mac OS X. On a macOS host no other format
works. Then, with the VM shut down:

```bash
./qemumac shared put MyApp.sit    # host to shared disk
./qemumac shared put a.sit b.sit  # several, one after another
./qemumac shared get Saved.txt    # shared disk to the current folder
./qemumac shared get Saved.txt d  # or into the folder d
./qemumac shared list             # what is on it
```

All three reach only the top of the disk. For a file in a folder, move it out of the folder
inside a VM first.

`put` and `get` work the same on macOS and Linux, release the disk when done, and do not
replace a different file of the same name unless you pass `--replace` with `put`. `put` looks
at the free room before it copies: replacing
a file needs room for both copies. With several files, `put` stops at the first it cannot
copy and names the ones left. `get` never replaces. Names are at most 31 characters. A name the Mac
shows with a slash has to be changed inside a VM before `get` can copy that file.

On Linux a Mac OS Standard (HFS) disk is reached with `hfsutils`, without `sudo`. A Mac OS
Extended (HFS+) disk, or any disk where `hfsutils` is not installed (Debian 13 has no package), is mounted with `sudo`
instead, which carries no resource forks. Linux does not write journaled Mac OS Extended
(HFS+). To turn the journal off,
start a Mac OS X VM, run `sudo diskutil disableJournal /Volumes/NAME` in its Terminal (NAME is
what the Mac calls the disk), and shut down.

To work on several files, mount it: `./qemumac shared mount` mounts it at `/tmp/qemu-shared`
on Ubuntu. macOS cannot mount Mac OS Standard (HFS) for writing, so there it opens the disk with
`hfsutils` (`hls`, `hcopy`). Either way, `./qemumac shared release` releases it.

The shared disk is also the way to move files between VMs.

### Resource forks

Classic Mac files have a data fork and a resource fork, and an application is mostly the second.

- `shared get` of a file with a resource fork saves `NAME.bin`, a MacBinary file that keeps
  both forks, and says so.
- `shared put` copies plain data. A file from macOS that has a resource fork is refused: pack
  it first. A Mac application is best carried to the disk as a `.sit` or MacBinary (`.bin`) file.
- A mounted disk on Linux shows only data forks. Where `get` has to copy from a mount (see
  above, or a disk you mounted yourself), it says that only the data fork was copied, and refuses
  a file that has no data at all.

To unpack inside the guest you need StuffIt Expander. With the VM shut down, run
`./qemumac download stuffit_expander_55_img`: it lands on the shared disk as
`stuffit_expander_5.5.img`. On Mac OS 7 to 9, open that image with Disk Copy (Mac OS 9 has
it; for the Quadra it is on the Apple Legacy Software Recovery CD (Mac OS 7.6.1)) and run the installer in it.

### One writer at a time

HFS cannot be written by two systems at once: the guest keeps a copy of the disk's
index in memory, so a write from the host underneath it corrupts the disk.
`./qemumac shared` refuses a disk that a VM has open, and `./qemumac run` starts without the
shared disk if a VM or the host has it. If it cannot tell, it leaves the disk alone.
It also refuses to start a VM that is already running.

A `<disk>.qemumac.lock` file sits beside each disk that has been used. The lock is the
operating system's and ends with the VM, however it ends. The file stays; all it holds is the
number of the last process that took the lock.

A source build takes the same kind of lock on `qemu-source/` and, for a local one, on the
install folder, so a second `install` stops and says which process is building.

## Downloading software

A download whose connection breaks goes on from where it was, up to five times. One that still
fails, or that you interrupt, is removed and starts from the beginning next time. Messages are
coloured at a terminal; `NO_COLOR=1` turns that off.

```bash
./qemumac download              # menus
./qemumac list software         # every item and its key
./qemumac download macos922     # one item, no menus
```

Installers, ROMs and applications from a curated database. Each download is checked
against its checksum where the database has one (`sha256` where given, else `md5`). The menu says which Mac an item is for and
which Mac OS it needs (`needs` in the database). Some items are written straight to the
shared disk. Add your own sources in `iso/custom-software.json` (same layout as
`iso/software-database.json`); it is merged over the defaults.

## Creating a VM

```bash
./qemumac new my_mac        # asks, with Back in each menu
./qemumac new my_mac --arch ppc --installer macos922 --description "OS 9"
```

This writes `vms/my_mac/my_mac.conf` with its own MAC address. A name may use letters,
digits, spaces, `.`, `_` and `-`. `--gpu radeon9700` picks the Radeon card. `--installer`
defaults to `none`.

To start a VM without menus: `./qemumac run my_mac` (a name or a config file). `--yes` goes
ahead without asking (install, download, start). It never answers whether to replace or delete
something: that takes `--replace`, or your answer at a terminal. In a script or a pipe there is
nobody to ask, so CDs and other downloads of hundreds of MB need `--yes`. `./qemumac <command> --help` lists every option.

A VM's settings are in that file. They are listed in the
[config reference](docs/CONFIG.md), with display modes and sound.

## 3D acceleration (Mac OS X)

On macOS, `DISPLAY_GPU="radeon9700"` gives the Power Mac an ATI Radeon 9700 in place of
plain VGA, driven by Mac OS X's own drivers, for OpenGL games, Quartz Extreme and Core
Image. Read [what has been tested](docs/QEMU-BUILDS.md#the-radeon-build) first.

```bash
./qemumac install     # choose the Radeon 9700 build, then Local
./qemumac             # choose power_mac_g4_tiger_3d
```

It needs a [source build](docs/QEMU-BUILDS.md). `qemumac` will not start a Radeon VM
on a QEMU without the card.

## Moving from the scripts

Versions before 2.0 were shell scripts. Your `vms/` folder, disks, shared disk, downloads and
`qemu-install/` are used as they are. Put `qemumac` in the folder you cloned (or build it
there), or set `QEMUMAC_HOME` to that folder. Shut down VMs the scripts started first.
What each script became:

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
| `SHARED_DISK=x ./mount-shared.sh` | `./qemumac shared mount --disk x` (the variable still works; a relative one is now from the folder you are in, not the QemuMac folder) |
| `./install-deps.sh` | `./qemumac install` |
| (none) | `./qemumac list`, `./qemumac doctor` |

A config is now read, never run. It may use quotes, comments, `export`, `$HOME` and a
leading `~/`; anything else a shell would act on is refused with the file and line.

## Tests

```bash
cargo test      # no network; needs curl, lsof and zip, and hfsutils for the shared disk tests
```

See [docs/TESTING.md](docs/TESTING.md).

## Troubleshooting

**Mouse is trapped (Linux).** Right-Ctrl + G.

**"The shared disk is in use".** A VM has it, or it is mounted on the host. Shut the
VM down, or run `./qemumac shared release`.

**"Cannot tell whether ... is in use".** The rest of the message says why; often `lsof`
is missing. `./qemumac doctor` checks. Nothing is written until it can tell.

**"The shared disk is not initialised yet".** It holds only zeros. Start a VM and initialise
it as Mac OS Standard (HFS). "Could not read the shared disk" and "holds data but no Mac OS
volume" are different: do not initialise the disk then, the message says what to do.

**"Port ... cannot be used".** Another VM or program has that port. Change `SSH_PORT` in the
VM's config, or remove the line.

**"... is running already".** Shut that Mac down. The lock is gone when its QEMU ends,
however it ends, so there is never a file to delete.

**The VM boots to a flashing question mark.** The system is not installed yet. Start it
again, choose the installer and boot from it.

**"needs a QEMU with the ati-radeon-9700 device".** Run `./qemumac install` and choose the
Radeon build (Local), or set `DISPLAY_GPU="std"`.

**`assertion failed: (!qemu_mutex_iothread_locked())` and QEMU stops.** Seen with QEMU 8.2.2
when `roms/800.ROM` was not a Mac ROM. Move that file aside and run the VM again: a ROM that
is downloaded is checked against its checksum.

**Checksum mismatch.** The download is damaged or the file at the source has changed. Try
again. If it persists, do not use the file until you have checked where it comes from.

## Layout

```
src/                the program (Rust); docs/rust.md describes it
tests/              behavioural tests; tests/ci/ runs real QEMU
vms/                VM configs and disk images
iso/  roms/         media and ROMs (gitignored); roms/radeon/ is the Radeon firmware
shared/             the shared disk (gitignored)
```

## License

GPL-2.0-only. See [LICENSE](LICENSE). The bundled Radeon firmware in `roms/radeon/`
carries its own license — see `roms/radeon/README.md`.
