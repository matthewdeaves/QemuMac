# QemuMac

Run classic Macintosh VMs under QEMU on macOS or Ubuntu: a 68k Quadra 800 and a PowerPC
Power Mac G4, with a shared disk for moving files between your computer and the VM.

Use it to run old software, or for classic Mac development: build on your own computer with
modern tools, put the result on the shared disk, and run it under Mac OS 7, 8, 9 or X.

![Development loop: build on the host, copy to the shared disk, run in the VM](docs/dev-loop.svg)

[Documentation index](docs/README.md)

## From nothing to a booted Mac

**You need**

- macOS with [Homebrew](https://brew.sh) installed, or Ubuntu 24.04 / Debian 13 or later with
  `sudo`. Older releases ship a QEMU older than the 8.2 this needs.
- `git`. On macOS, `xcode-select --install` provides it.
- A desktop session: QEMU opens a window.
- About 5 GB of free disk for the first VM. The download is about 600 MB.
- About half an hour, mostly downloading and the Mac OS installer. A slow connection
  takes longer.

**Get it and install the tools**

```bash
git clone https://github.com/matthewdeaves/QemuMac.git
cd QemuMac
./install-deps.sh     # choose "Package manager"
```

**Start your first VM.** Start with `68k_quadra_800` (Mac OS 7.6.1). It is the smallest to
set up, has sound and runs on the packaged QEMU on both systems.

```bash
./run-mac.sh          # choose 68k_quadra_800
```

The first run downloads the ROM and the installer CD, creates a 2 GB hard disk and the
shared disk, and boots from the CD.

**At the first boot**, in the window that opens:

1. Start Drive Setup and initialise the hard disk, the **2 GB** one.
2. The **512 MB** disk is the shared one. Initialise it too. Mac OS 7.6.1 offers no choice of
   format; what it makes is what later systems call **Mac OS Standard**, which your computer
   can read.
3. Run the installer and choose the hard disk.
4. Shut down from the Finder's Special menu.
5. Run `./run-mac.sh` again, choose the VM, then **None (Boot from hard disk)**.

If you stop before initialising the hard disk, run again and the installer starts by itself.
After that, choose the installer in the ISO list and boot from it.

## The VMs

| VM | System | Download | Hard disk |
|---|---|---|---|
| `68k_quadra_800` | Mac OS 7.6.1 (start here) | 600 MB | 2 GB |
| `68k_quadra_800_os753` | Mac OS 7.5.3, from your own CD | the ROM only | 2 GB |
| `power_mac_g4_os9` | Mac OS 9.2.2 | 500 MB | 10 GB |
| `power_mac_g4_tiger` | Mac OS X 10.4 Tiger | 3.8 GB | 10 GB |
| `power_mac_g4_leopard` | Mac OS X 10.5.6 Leopard | 8 GB | 10 GB |
| `power_mac_g4_tiger_3d` | Tiger with 3D graphics and sound (macOS, [Radeon build](#3d-acceleration-mac-os-x)) | 3.8 GB | 20 GB |

The last column is the size the hard disk can grow to. It starts small.

| Machine | Runs |
|---|---|
| Quadra 800 | Mac OS 7.1 to 8.1 |
| Power Mac G4 | Mac OS 9 and Mac OS X up to 10.5 |

### First boot of the other VMs

`run-mac.sh` prints these steps too, when it starts a VM with an empty hard disk.

- **Mac OS 7.5.3.** The database has no 7.5.3 CD, so this VM downloads no installer. With
  your own CD image: `./run-mac.sh --config vms/68k_quadra_800_os753/68k_quadra_800_os753.conf --iso <your CD> --boot-from-cd`.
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
- **HFS**: the classic Mac file system. Mac OS calls it Mac OS Standard.
- **ROM**: a copy of the Mac's built-in start-up chip. The Quadra needs one.
- **PRAM**: the small memory a Mac keeps settings in while switched off. For the Quadra,
  `run-mac.sh` writes into it which disk to boot.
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
- A plain copy of a classic Mac application breaks it
  ([resource forks](#resource-forks)).

## What gets installed

`./install-deps.sh` installs QEMU, `jq`, `curl`, `unzip`, a tool to reach the shared disk
(`hfsutils`, on macOS only; Ubuntu mounts it with its kernel) and, on Ubuntu, `lsof` to tell
whether a disk is in use. It offers your package manager, a source build of a
fixed QEMU release, and on macOS a build with the Radeon card. See
[QEMU builds](docs/QEMU-BUILDS.md).

## The shared disk

Every VM sees the shared disk. It is made blank; initialise it once inside a VM as Mac OS
Standard (Drive Setup, or Disk Utility on Mac OS X). Then, with the VM shut down:

```bash
./mount-shared.sh --put MyApp.sit    # host to shared disk
./mount-shared.sh --get Saved.txt    # shared disk to the current folder
```

Both work the same on macOS and Ubuntu (where they ask for `sudo`), release the disk when
done, and do not replace a different file of the same name unless you pass `--replace` with
`--put`. `--get` never replaces. Names are at most 31 characters.

To work on several files, mount it: `./mount-shared.sh` mounts it at `/tmp/qemu-shared`
on Ubuntu. macOS cannot mount HFS for writing, so there it opens the disk with
`hfsutils` (`hls`, `hcopy`). Either way, `./mount-shared.sh -u` releases it.

The shared disk is also the way to move files between VMs.

### Resource forks

Classic Mac files have a data fork and a resource fork. A copy from Ubuntu or macOS
takes only the data, so an application arrives broken. Pack it first, as a `.sit` or
MacBinary (`.bin`) file. Plain data files (text, source, pictures) copy as they are.

To unpack inside the guest you need StuffIt Expander. With the VM shut down, run
`./iso-downloader.sh --get stuffit_expander_55_img`: it lands on the shared disk as
`stuffit_expander_5.5.img`. On Mac OS 7 to 9, open that image with Disk Copy (Mac OS 9 has
it; for the Quadra it is on the Apple Legacy Software Recovery CD (Mac OS 7.6.1)) and run the installer in it.

### One writer at a time

HFS cannot be written by two systems at once: the guest keeps a copy of the disk's
index in memory, so a write from the host underneath it corrupts the disk.
`mount-shared.sh` refuses a disk that a VM has open, and `run-mac.sh` starts without the
shared disk if a VM or the host has it. If either cannot tell, it leaves the disk alone.
`run-mac.sh` also refuses to start a VM that is already running.

While a disk is in use a `<disk>.lock.<numbers>` file sits beside it. One left by a VM
that has ended is ignored and removed at the next start.

## Downloading software

```bash
./iso-downloader.sh                  # menus
./iso-downloader.sh --list           # every item and its key
./iso-downloader.sh --get macos922   # one item, no menus
```

Installers, ROMs and applications from a curated database. Each download is checked
against its checksum where the database has one. Some items are written straight to the
shared disk. Add your own sources in `iso/custom-software.json` (same layout as
`iso/software-database.json`); it is merged over the defaults.

## Creating a VM

```bash
./run-mac.sh --create-config my_mac        # asks, with Back in each menu
./run-mac.sh --create-config my_mac --arch ppc --installer macos922 --description "OS 9"
```

This writes `vms/my_mac/my_mac.conf` with its own MAC address. A name may use letters,
digits, spaces, `.`, `_` and `-`. `--gpu radeon9700` picks the Radeon card. `--installer`
defaults to `none`.

To start a VM without menus: `./run-mac.sh --config my_mac` (a name or a config file). Add `--yes`
to download without being asked. In every script `--yes` answers prompts and never
replaces a file; `--replace` does that. `--help` lists every option.

A VM's settings are in that file. They are listed in the
[config reference](docs/CONFIG.md), with display modes and sound.

## 3D acceleration (Mac OS X)

On macOS, `DISPLAY_GPU="radeon9700"` gives the Power Mac an ATI Radeon 9700 in place of
plain VGA. Mac OS X's own drivers run it, so OpenGL games, Quartz Extreme and Core Image
work.

```bash
./install-deps.sh     # choose the Radeon 9700 build, then Local
./run-mac.sh          # choose power_mac_g4_tiger_3d
```

It needs a [source build](docs/QEMU-BUILDS.md). `run-mac.sh` will not start a Radeon VM
on a QEMU without the card.

## Tests

```bash
./tests/run-tests.sh            # everything, no network
./tests/run-tests.sh display    # filter by suite name
```

See [docs/TESTING.md](docs/TESTING.md).

## Troubleshooting

**Mouse is trapped (Linux).** Right-Ctrl + G.

**"The shared disk is in use".** A VM has it, or it is mounted on the host. Shut the
VM down, or run `./mount-shared.sh -u`.

**"Cannot tell whether ... is in use".** Install `lsof`.

**"The shared disk is not formatted yet".** Start a VM and initialise it as Mac OS Standard.

**"... is already running".** Shut that VM down first. If the message names a lock file
and you are sure nothing uses the disk, delete that file.

**The VM boots to a flashing question mark.** The system is not installed yet. Start it
again, choose the installer and boot from it.

**"needs a QEMU with the ati-radeon-9700 device".** Run `./install-deps.sh` and choose the
Radeon build (Local), or set `DISPLAY_GPU="std"`.

**Checksum mismatch.** The download is damaged or the file at the source has changed. Try
again. If it persists, do not use the file until you have checked where it comes from.

## Layout

```
run-mac.sh          launcher and VM runner
iso-downloader.sh   software/ROM downloader
mount-shared.sh     host access to the shared disk
install-deps.sh     QEMU and dependency installer
lib/                shared shell code
tests/              behavioural test suite
vms/                VM configs and disk images
iso/  roms/         media and ROMs (gitignored); roms/radeon/ is the Radeon firmware
shared/             the shared disk (gitignored)
```

## License

GPL-2.0-only. See [LICENSE](LICENSE). The bundled Radeon firmware in `roms/radeon/`
carries its own license — see `roms/radeon/README.md`.
