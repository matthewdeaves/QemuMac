# QemuMac

Run classic Macintosh VMs under QEMU on macOS or Ubuntu: a 68k Quadra 800 and a PowerPC
Power Mac G4, with a shared disk for moving files between your computer and the VM.

Use it to run old software, or for classic Mac development: build on your own computer with
modern tools, put the result on the shared disk, and run it under Mac OS 7, 8, 9 or X.

![Development loop: build on the host, copy to the shared disk, run in the VM](docs/dev-loop.svg)

[Documentation index](docs/README.md)

## From nothing to a booted Mac

**You need**

- macOS with [Homebrew](https://brew.sh) installed, or Ubuntu/Debian with `sudo`.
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

1. Initialise the hard disk with Drive Setup. It is new and blank.
2. There is a second blank disk, the shared one. If Mac OS asks, or when you get to it,
   initialise it as **Mac OS Standard** so your computer can read it too.
3. Run the installer and choose the hard disk.
4. Shut down from the Finder's Special menu.
5. Run `./run-mac.sh` again, choose the VM, then **None (Boot from Hard Drive)**.

If you stop before installing, the empty hard disk is kept. Run again, choose the
installer in the ISO list and boot from it.

## The VMs

| VM | System | Download | Disk |
|---|---|---|---|
| `68k_quadra_800` | Mac OS 7.6.1 (start here) | 600 MB | 2 GB |
| `68k_quadra_800_os753` | Mac OS 7.5.3 | 600 MB, the same CD | 2 GB |
| `power_mac_g4_os9` | Mac OS 9.2.2 | 500 MB | 10 GB |
| `power_mac_g4_tiger` | Mac OS X 10.4 Tiger | 3.8 GB | 10 GB |
| `power_mac_g4_leopard` | Mac OS X 10.5.6 Leopard | 8 GB | 10 GB |
| `power_mac_g4_tiger_3d` | Tiger with 3D graphics and sound (macOS, [Radeon build](#3d-acceleration-mac-os-x)) | 3.8 GB | 20 GB |

The disk column is the largest the hard disk can grow to. It starts small.

## Words used here

- **Shared disk**: a disk image, `shared/shared-disk.img`, that your computer and every VM
  can read and write, one at a time.
- **ROM**: a copy of the Mac's built-in start-up chip. The Quadra needs one.
- **PRAM**: the small memory a Mac keeps settings in while switched off. For the Quadra,
  `run-mac.sh` writes into it which disk to boot.
- **ISO**: an image of a CD.
- **qcow2**: QEMU's disk image format. The file grows as the guest writes.

## Known limits

- Mac OS 9 and Mac OS X have no sound on the packaged QEMU. The Radeon build adds it.
- 3D graphics need macOS and Mac OS X. Mac OS 9 has no driver for the card.
- On the Quadra, millions of colours work only at 640x480 and 800x600.
- A plain copy to the shared disk loses resource forks (see below).
- Leopard needs a second installer pass (see below).
- The shared disk has one user at a time. `lsof` without `sudo` sees only your own
  programs, so do not use one shared disk from two accounts.
- Source builds take 20 to 40 minutes and several GB.

## Requirements

`./install-deps.sh` installs these:

- QEMU 8.2 or later with the `m68k` and `ppc` targets. `run-mac.sh` checks this.
- `jq`, `curl`, `unzip`
- `hfsutils` (macOS) or `hfsprogs` (Ubuntu), to reach the shared disk from your computer
- `lsof` or `fuser`, to tell whether a disk is in use

It offers your package manager or a source build of a fixed QEMU release, and on macOS a
build with the Radeon card. Homebrew's QEMU is usually current. Ubuntu's is older but
works. See [QEMU builds](docs/QEMU-BUILDS.md). Tested with Ubuntu 24.04, 26.04 and macOS.

## The shared disk

Every VM sees the shared disk. It is created blank; format it once from inside a VM
(Erase Disk, Mac OS Standard), then:

```bash
./run-mac.sh --config vms/68k_quadra_800/68k_quadra_800.conf   # format it, then shut down

./mount-shared.sh                 # mount on the host
cp build/MyApp /tmp/qemu-shared/  # Linux: a real mount point
./mount-shared.sh -u              # release before starting a VM
```

On macOS there is no HFS write support in the kernel, so `mount-shared.sh` uses
`hfsutils` instead of a mount point:

```bash
./mount-shared.sh          # hmount the image
hcopy build/MyApp :        # copy to the disk
hls                        # list
./mount-shared.sh -u       # humount
```

It works just as well in the other direction, and for anything at all — not only
build artifacts. Every VM mounts the same disk, so it is the general way to move
files on and off a guest: drop documents, fonts, System extensions or disk images
in from the host, and copy screenshots, saved games or a finished project back out.
It also moves files *between* VMs — mount it in the Quadra, copy something over,
shut down, boot the G4.

**Resource forks.** Classic Mac files carry a data fork *and* a resource fork, and a
plain `cp` or `hcopy` copies only the data. Applications, and anything with icons or
custom resources, arrive broken. Move them as a single-fork archive instead — `.sit`,
`.hqx`, `.bin` (MacBinary) or a disk image — and unpack inside the guest with StuffIt
Expander. `hcopy -m` writes MacBinary, `hcopy -b` BinHex. Plain data files (text,
source, JPEGs) copy fine as-is.

**Only one writer at a time.** HFS has no shared-write support — the guest caches
volume metadata, so a write from your computer underneath it corrupts the disk.
`mount-shared.sh` refuses a disk that a VM has open, and `run-mac.sh` starts without the
shared disk if a VM or your computer has it. If either cannot tell, it leaves the disk
alone. `run-mac.sh` also refuses to start a VM that is already running.

Point a VM at its own disk with `SHARED_DISK` in its config; pass the same value to
the mounter:

```bash
SHARED_DISK=vms/my-vm/shared.img ./mount-shared.sh
```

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

To start a VM without menus: `./run-mac.sh --config vms/my_mac/my_mac.conf`. Add `--yes`
to download without being asked. `--help` lists every option.

## Configuration reference

VM configs are bash files. `ARCH` and `HD_IMAGE` are required; the rest have defaults.

| Variable | Default | Meaning |
|---|---|---|
| `ARCH` | required | `m68k` or `ppc` |
| `HD_IMAGE` | required | Path to the hard disk image |
| `MACHINE_TYPE` | `q800` (m68k), `mac99` (ppc) | QEMU machine |
| `RAM_SIZE` | `128M` (m68k), `512M` (ppc) | Memory |
| `HD_SIZE` | `2G` (m68k), `10G` (ppc) | Disk size at creation |
| `PRAM_FILE` | `pram.img` beside `HD_IMAGE` | m68k only |
| `HD_SCSI_ID` / `CD_SCSI_ID` / `SHARED_SCSI_ID` | `6` / `3` / `4` | m68k only; 0 to 6, all different |
| `MAC_ADDRESS` | none | Must be unique per VM (`08:00:07:...`) |
| `DEFAULT_INSTALLER` | none | Database key downloaded and booted on first run |
| `DESCRIPTION` | none | Shown in the VM menu |
| `SHARED_DISK` | `shared/shared-disk.img` | Per-VM shared disk |
| `SHARED_DISK_SIZE` | `512M` | Size at creation |
| `DISPLAY_RES` | `1152x870x8` (m68k), `1024x768x32` (ppc) | Resolution and colour depth |
| `DISPLAY_ZOOM` | `true` | Resizable window that scales the guest (macOS only) |
| `DISPLAY_SMOOTH` | `false` | Smooth scaling (macOS only) |
| `DISPLAY_FULLSCREEN` | `false` | Start full screen |
| `DISPLAY_GPU` | `std` | ppc only: `std` or `radeon9700` |
| `SSH_PORT` | none | ppc only: forward `127.0.0.1:SSH_PORT` to the guest's SSH (Mac OS X Remote Login) |
| `KEYBOARD_SWAP_OPT_CMD` | `false` | macOS only: swap Option and Command, for a PC keyboard |
| `AUDIO_BACKEND` | chosen for you | `coreaudio` on macOS; PulseAudio/PipeWire, ALSA or `none` on Linux |

## Display

**Window too small?** With the Radeon build (recommended on macOS) the window opens at
one guest pixel per *point* — a 1024×768 guest gets a 1024×768 window, shrunk to fit the
screen. Stock QEMU opens it at 640×480 points, or at one guest pixel per *physical* pixel
without `DISPLAY_ZOOM`, which is half size on a Retina Mac. Either way, resize it: with
`DISPLAY_ZOOM=true` (the default) the guest scales to fill the window.

**Want a physically larger Mac OS UI?** Lower the resolution. The Quadra framebuffer
accepts a fixed set of modes:

```
640x480   depth 1, 2, 4, 8, 24
800x600   depth 1, 2, 4, 8, 24
1152x870  depth 1, 2, 4, 8          ← no 24-bit at this resolution
```

`DISPLAY_RES="800x600x24"` gives a chunkier UI *and* millions of colours instead of 256.
QEMU lists the valid modes if you pick an invalid one.

PPC guests can change resolution themselves once booted; `DISPLAY_RES` only sets the
initial mode.

On Linux the SDL window is resizable and scales on its own, so `DISPLAY_ZOOM` is a no-op
there. `DISPLAY_SMOOTH` needs QEMU 9.0; on an older build it is dropped and scaling stays
nearest-neighbour.

**No sound?** `run-mac.sh` picks a sound backend that your QEMU has. Set
`AUDIO_BACKEND="none"` for silence, or name another one.

## 3D acceleration (Mac OS X)

On macOS, `DISPLAY_GPU="radeon9700"` gives the Power Mac an ATI Radeon 9700 in place of
plain VGA. Mac OS X's own drivers run it, so OpenGL games, Quartz Extreme and Core Image
work. The same build adds Power Mac sound and opens the window at the guest's size.

```bash
./install-deps.sh     # choose the Radeon 9700 build, then Local
./run-mac.sh          # choose power_mac_g4_tiger_3d
```

It needs a source build (20 to 40 minutes). `run-mac.sh` will not start a Radeon VM on a
QEMU without the card. Details are in [QEMU builds](docs/QEMU-BUILDS.md).

## Installing an OS by hand

```bash
./run-mac.sh --config vms/my_mac/my_mac.conf --iso "iso/Apple Legacy Recovery.iso" --boot-from-cd
```

Initialise the hard disk in the installer, install, then start without `--boot-from-cd`.

**Leopard needs an extra pass.** Let the install finish. It reports "installation failed",
which is expected. Choose the hard disk as the startup disk. It boots from the CD again;
close the window at the language screen. Start the VM again and it boots from disk.

**Tip:** copy Disk Copy 6.3.3 from the Apple Legacy Recovery CD to your hard disk. It
opens disk images in classic Mac OS.

## Storage layout

![Storage layout for m68k SCSI and PowerPC IDE virtual machines](docs/storage.svg)

The Quadra uses SCSI disks and the Power Mac IDE disks.

## Tests

```bash
./tests/run-tests.sh            # everything, no network
./tests/run-tests.sh display    # filter by suite name
```

See [docs/TESTING.md](docs/TESTING.md).

## Troubleshooting

**Mouse is trapped (Linux).** Right-Ctrl + G.

**"The shared disk is in use".** A VM has it, or it is mounted on your computer. Shut the
VM down, or run `./mount-shared.sh -u`.

**"Cannot tell whether ... is in use".** Install `lsof`.

**"The shared disk is not formatted yet".** Start a VM and format it as Mac OS Standard.

**"... is already running".** Shut that VM down first.

**The VM boots to a flashing question mark.** The system is not installed yet. Start it
again, choose the installer and boot from it.

**"needs a QEMU with the ati-radeon-9700 device".** Run `./install-deps.sh` and choose the
Radeon build (Local), or set `DISPLAY_GPU="std"`.

**Building QEMU fails at the last step on macOS with a `Rez` error.** Another Mac toolchain
put its own `Rez` first on `PATH`. `install-deps.sh` handles this; for a hand build use
`PATH=/usr/bin:$PATH make`.

**Checksum mismatch.** The download is damaged or the file at the source has changed. Try
again. If it persists, do not use the file until you have checked where it comes from.

## Layout

```
run-mac.sh          launcher and VM runner
iso-downloader.sh   software/ROM downloader
mount-shared.sh     host access to the shared disk
install-deps.sh     QEMU and dependency installer
lib/common.sh       shared shell library
tests/              behavioural test suite
vms/                VM configs and disk images
iso/  roms/         media and ROMs (gitignored); roms/radeon/ is the Radeon firmware
shared/             the shared disk (gitignored)
```

## License

GPL-2.0-only. See [LICENSE](LICENSE). The bundled Radeon firmware in `roms/radeon/`
carries its own license — see `roms/radeon/README.md`.
