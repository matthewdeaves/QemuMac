# The qemu-tiger3d VM: config, numbers and ownership

Guest configuration, shared ownership and runtime caveats for the `vms/power_mac_g4_tiger_3d`
guest. Recorded performance is in `docs/VM-EVIDENCE.md`; current acceptance belongs on the
tickets. Sections: VM, Latest numbers, Rules.

## VM: vms/power_mac_g4_tiger_3d

2 GB RAM, `SSH_PORT=2222`, `DISPLAY_GPU="radeon9700"`, Mac OS X 10.4.6.
Guest user `macvm`/`macvm`, passwordless sudo, auto-login, Remote Login on.
Reports `hw.model PowerMac3,1` (ports apply their "sawtooth" per-machine
config). Games installed: `/Applications/QuakeSpasm`, `/Applications/Quake2`
(v2.15.0), `/Applications/Quake3` (v0.6.20).

SSH: key `~/.ssh/qemumac_rsa` (RSA — Tiger has no ed25519). Alias
`qemu-tiger3d` (also `tiger3d`) needs `HostKeyAlgorithms +ssh-rsa`,
`PubkeyAcceptedAlgorithms +ssh-rsa`, and legacy `KexAlgorithms` — see
`~/.ssh/config`.

VM control: `old-mac-build-host/scripts/qemu-vm.sh up|down|status|doctor`. It
still boots through the removed `run-mac.sh`; until it is changed, start the VM
with `./qemumac run power_mac_g4_tiger_3d`. That script
is now the canonical copy (build-host#120, adopted from
old-mac-quakespasm which owned it first); edit it there, never a port's
copy. Claim `qemu-tiger3d` first with
`old-mac-build-host/scripts/pick-bench-host.sh --acquire qemu-tiger3d
<label>` (status with `--status qemu-tiger3d`), release with
`--release qemu-tiger3d` when done.

The `qemu-install/` build these numbers come from (`6f0f80cd`, not the current pin; QEMU 11.1.1,
built by `qemumac install --method radeon`, CI green on that commit; includes the
qemu#1 fix, qemu#24 GPU vertex programs and qemu#26 AltiVec on NEON; BUILD_INFO
records commit and sha):

```
qemu-system-ppc  sha256=4c39fd42994f68075d29e27a3172da82dac0838f9045a83b35fa2a6c103db0be
qemu-system-m68k sha256=ddc20f06fca6c1fab1529914508127982442c78b00b2c7dad63fcfc6b744ddb0
```

`qemumac install` replaces `qemu-source/` with a fresh shallow clone, after asking
or with `--replace`: to keep local branches there, run it with `QEMUMAC_HOME` set to
a scratch folder and rsync its `qemu-install/` over the real one (under a claim, VM
down first).

## Latest numbers

See `docs/VM-EVIDENCE.md`.

## Rules

- Claim the VM before using it, and release only your own claim. Open no pull requests
  upstream.
- When the picture on the guest differs from real hardware, suspect the
  emulator first, not the game — two bugs so far (red water/lava from
  `COLOR_ENDIAN 0` handling, and Quake II's grey fog from inverted linear
  fog) looked like game bugs and weren't.
- For any measurement meant to be compared or cited, debug switches are off and
  nothing else is loading the host.
