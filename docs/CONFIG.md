# VM config reference

A VM config is a file at `vms/<name>/<name>.conf`. Each line is blank, a `#` comment or
one `NAME="value"` of a setting below, with no spaces around `=`. Anything else is
refused with its line number. `./qemumac new <name>` writes one for you.

The file is read, never run: a value may be in double or single quotes, a line may start
with `export` or end with a comment, and the only expansions are `$HOME`, `${HOME}` and a
leading `~/`.

`ARCH` and `HD_IMAGE` are required. Everything else has a default. Relative paths are
taken from the QemuMac folder, wherever you run `qemumac` from.

QemuMac reads these settings from the config only. A variable of the same name in
your environment is ignored. A value QEMU would not accept stops the run before any disk
is made, with a message naming the file and the setting.

## Settings

| Setting | Default | Values and meaning |
|---|---|---|
| `ARCH` | required | `m68k` or `ppc` |
| `HD_IMAGE` | required | The hard disk file, qcow2 (made on the first run) |
| `MACHINE_TYPE` | `q800` (m68k), `mac99` (ppc) | QEMU machine; no other value works |
| `RAM_SIZE` | `128M` (m68k), `512M` (ppc) | Memory: a number, then `M` or `G`. At most `1024M` (m68k), `2048M` (ppc) |
| `HD_SIZE` | `2G` (m68k), `10G` (ppc) | Size of the hard disk when it is made: a number, such as `10G` or `1.5G`, then `K`, `M`, `G` or `T`; 1M to 2T |
| `PRAM_FILE` | see below | m68k only; one running VM at a time |
| `HD_SCSI_ID` | `6` | m68k only. The three SCSI IDs are 0 to 6 and all different |
| `CD_SCSI_ID` | `3` | m68k only |
| `SHARED_SCSI_ID` | `4` | m68k only |
| `MAC_ADDRESS` | `08:00:07:12:34:56` (m68k), none (ppc) | Network address. Give each VM its own. The second digit must be even |
| `DEFAULT_INSTALLER` | none | Database key of the CD used on the first run |
| `DESCRIPTION` | none | Shown in the VM menu |
| `SHARED_DISK` | `shared/shared-disk.img` | A shared disk for this VM alone |
| `SHARED_DISK_SIZE` | `512M` | Size when it is made: a whole number, then `K`, `M` or `G`; 1M to 2T (2048G) |
| `DISPLAY_RES` | `1152x870x8` (m68k), `1024x768x32` (ppc) | Width x height x colour depth; width and height up to 8192 (ppc depths: 1, 2, 4, 8, 15, 16, 24 or 32) |
| `DISPLAY_ZOOM` | `true` | `true` or `false`. Resizable window that scales the guest (macOS) |
| `DISPLAY_SMOOTH` | `false` | Smooth scaling (macOS, QEMU 9.0 or later) |
| `DISPLAY_FULLSCREEN` | `false` | Start full screen |
| `DISPLAY_GPU` | `std` | ppc only: `std` or `radeon9700` |
| `SSH_PORT` | none | ppc only: 1 to 65535. Forwards `127.0.0.1:SSH_PORT` to the guest's SSH (Mac OS X Remote Login) |
| `KEYBOARD_SWAP_OPT_CMD` | `false` | macOS: swap Option and Command, for a PC keyboard |
| `AUDIO_BACKEND` | chosen for you | `coreaudio` on macOS; PulseAudio or PipeWire, ALSA or `none` on Linux |

Without `PRAM_FILE` a 68k Mac keeps its PRAM in `<HD_IMAGE>.pram`. A `pram.img` that is
already beside the disk is used instead, unless a running VM has it; then this VM gets
its own and keeps it. QEMU's monitor socket is `<HD_IMAGE>.sock`.

The host tools work on `shared/shared-disk.img` unless told otherwise. For a VM with its
own `SHARED_DISK`, name that file with `--disk` (or in the `SHARED_DISK` environment
variable). A relative path you type, or set in your shell, is taken from the folder you are
in; one written in a config file is taken from the QemuMac folder:

```bash
./qemumac shared mount --disk vms/my_mac/shared.img
```

## Display

The Quadra accepts a fixed set of modes:

| Resolution | Colour depths |
|---|---|
| 640x480 | 1, 2, 4, 8, 24 |
| 800x600 | 1, 2, 4, 8, 24 |
| 1152x870 | 1, 2, 4, 8 |

So millions of colours (24) work only at the two smaller sizes. `800x600x24` also makes
Mac OS look larger. A Power Mac can change resolution once it has started;
`DISPLAY_RES` only sets the first mode.

On macOS the Radeon build opens a window at one guest pixel per point. Stock QEMU opens
it at 640x480 points, or without `DISPLAY_ZOOM` at one guest pixel per screen pixel, which
is half size on a Retina screen. With `DISPLAY_ZOOM=true` you can resize it and the guest
scales to fit. On Linux the window always resizes and scales, so `DISPLAY_ZOOM` does
nothing there.

## Sound

QemuMac picks a sound backend your QEMU has. Set `AUDIO_BACKEND="none"` for silence.
