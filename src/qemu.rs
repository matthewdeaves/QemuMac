//! The QEMU command line, and what QEMU's answers to probes mean. Pure: the
//! caller has already asked every question of the outside world.

use crate::config::{Arch, Card, Config};

pub const M68K_ROM: &str = "roms/800.ROM";
/// The oldest QEMU with everything passed here (q800 audiodev, Cocoa
/// zoom-to-fit). Ubuntu 24.04 ships 8.2.2.
pub const MIN_VERSION: (u32, u32) = (8, 2);
pub const RADEON_DEVICE: &str = "ati-radeon-9700";
pub const RADEON_DIR: &str = "roms/radeon";
pub const RADEON_FILES: [&str; 3] = ["openbios-ppc", "ppc-ndrvloader", "qemu_vga.ndrv"];
pub const RADEON_VRAM_MB: u64 = 128;

/// A value for a QEMU option string, where a comma separates settings.
pub fn value(path: &str) -> String {
    path.replace(',', ",,")
}

/// What `--version` says about a QEMU. `run`, `doctor` and `install` all judge
/// by this.
#[derive(Debug, PartialEq, Eq)]
pub enum Version {
    Fits(String),
    TooOld(String),
    Unreadable,
    /// It failed when asked, as with a library gone after an upgrade: why.
    Broken(String),
}

/// How a program that should have answered ended, and its first complaint.
pub fn failure(status: Option<i32>, stderr: &str) -> String {
    let ended = status.map_or("a signal ended it".into(), |s| {
        format!("it exited with {s}")
    });
    match stderr.lines().find(|l| !l.trim().is_empty()) {
        Some(said) => format!("{ended}, saying: {}", said.trim()),
        None => ended,
    }
}

pub fn version(banner: &str) -> Version {
    match number_in(banner) {
        None => Version::Unreadable,
        Some(v) if supported(&v) => Version::Fits(v),
        Some(v) => Version::TooOld(v),
    }
}

/// "QEMU 7.2 is too old - ..."
pub fn too_old(version: &str) -> String {
    let (major, minor) = MIN_VERSION;
    format!("QEMU {version} is too old - QemuMac needs {major}.{minor} or later")
}

/// "8.2.2" from the first line of `--version`, or None.
fn number_in(banner: &str) -> Option<String> {
    let first = banner.lines().next()?;
    let after = &first[first.find("version ")? + 8..];
    let v: String = after
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    v.starts_with(|c: char| c.is_ascii_digit()).then_some(v)
}

fn supported(version: &str) -> bool {
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= MIN_VERSION
}

/// The backends listed by `-audiodev help`, or None when it will not say.
pub fn audio_backends(help: &str) -> Option<Vec<String>> {
    help.contains("Available audio").then(|| {
        help.lines()
            .skip(1)
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    })
}

pub fn has_audiodev(help: &str, name: &str) -> bool {
    audio_backends(help).is_none_or(|list| list.iter().any(|b| b == name))
}

/// How every qcow2 image begins.
pub const QCOW2_MAGIC: &[u8] = b"QFI\xfb";

/// The display a Mac's window is drawn with.
pub fn window_display(macos: bool) -> &'static str {
    if macos {
        "cocoa"
    } else {
        "sdl"
    }
}

/// `-display help` lists what QEMU was built with. An answer that is no such
/// list says nothing.
pub fn lacks_window(help: &str, macos: bool) -> bool {
    help.contains("display backend types")
        && !help.lines().any(|l| l.trim() == window_display(macos))
}

pub fn has_radeon(device_help: &str) -> bool {
    device_help.contains(&format!("\"{RADEON_DEVICE}\""))
}

/// `-device screamer,help` lists the chip's properties where there is one.
pub fn has_screamer(screamer_help: &str) -> bool {
    screamer_help.contains("audiodev=")
}

/// What was learnt about this host and this QEMU.
pub struct Facts<'a> {
    pub macos: bool,
    /// The Cocoa display takes zoom-interpolation.
    pub smooth: bool,
    /// The audio backend to use.
    pub audio: &'a str,
    pub screamer: bool,
}

pub struct Start<'a> {
    pub config: &'a Config,
    pub facts: Facts<'a>,
    pub binary: &'a str,
    pub monitor_socket: &'a str,
    /// Attached only when it was found free.
    pub shared_disk: Option<&'a str>,
    pub cd: Option<&'a str>,
    pub boot_cd: bool,
}

fn push(args: &mut Vec<String>, items: &[&str]) {
    args.extend(items.iter().map(ToString::to_string));
}

/// The whole command line, the program first.
pub fn command(s: &Start) -> Vec<String> {
    let mut args = vec![s.binary.to_string()];
    let monitor = format!("unix:path={},server=on,wait=off", value(s.monitor_socket));
    push(&mut args, &["-monitor", &monitor, "-display", &display(s)]);
    match s.config.arch {
        Arch::M68k => m68k(&mut args, s),
        Arch::Ppc => ppc(&mut args, s),
    }
    args
}

fn display(s: &Start) -> String {
    let c = s.config;
    if !s.facts.macos {
        // SDL windows are resizable and scale by themselves.
        let full = if c.display_fullscreen {
            ",full-screen=on"
        } else {
            ""
        };
        return format!("sdl,grab-mod=rctrl{full}");
    }
    let mut opts = String::from("cocoa");
    if c.swap_opt_cmd {
        opts += ",swap-opt-cmd=on";
    }
    if c.display_zoom {
        opts += ",zoom-to-fit=on";
        if c.display_smooth && s.facts.smooth {
            opts += ",zoom-interpolation=on";
        }
    }
    if c.display_fullscreen {
        opts += ",full-screen=on";
    }
    opts
}

/// detect-zeroes is for size, not speed: zeros the guest writes take no room in
/// the image.
fn hard_disk(c: &Config) -> String {
    format!(
        "file={},format=qcow2,detect-zeroes=on,if=none,id=hd0",
        value(&c.hd_image)
    )
}

fn m68k(args: &mut Vec<String>, s: &Start) {
    let c = s.config;
    let machine = format!("{},audiodev=audio0", c.machine_type);
    let audio = format!("{},id=audio0", s.facts.audio);
    let nic = format!("user,model=dp83932,mac={}", c.mac_address);
    let pram = format!("file={},format=raw,if=mtd", value(&c.pram_file));
    let hd = format!("scsi-hd,scsi-id={},drive=hd0", c.hd_scsi_id);
    push(
        args,
        &["-M", &machine, "-audiodev", &audio, "-cpu", "m68040"],
    );
    push(
        args,
        &["-m", &c.ram_size, "-bios", M68K_ROM, "-g", &c.display_res],
    );
    push(
        args,
        &[
            "-nic",
            &nic,
            "-drive",
            &pram,
            "-device",
            &hd,
            "-drive",
            &hard_disk(c),
        ],
    );
    if let Some(shared) = s.shared_disk {
        let device = format!("scsi-hd,scsi-id={},drive=shared0", c.shared_scsi_id);
        let drive = format!("file={},format=raw,if=none,id=shared0", value(shared));
        push(args, &["-device", &device, "-drive", &drive]);
    }
    if let Some(cd) = s.cd {
        let device = format!("scsi-cd,scsi-id={},drive=cd0", c.cd_scsi_id);
        let drive = format!("file={},format=raw,if=none,media=cdrom,id=cd0", value(cd));
        push(args, &["-device", &device, "-drive", &drive]);
    }
}

/// What the Radeon's FCode ROM would have told Mac OS X about the card. The
/// node is found by the path of PCI slot 0x0E.
fn radeon_boot_command() -> String {
    let vram = format!("{:x}", RADEON_VRAM_MB * 1_048_576);
    format!(
        "\" /pci@f2000000/QEMU,VGA@e\" ['] find-device catch 0= if \
         h# {vram} encode-int \" VRAM,totalsize\" property \
         \" ATY,R300\" encode-string \" model\" property \
         \" 113-A06500-124\" encode-string \" ATY,Rom#\" property \
         \" 109-A06501-00\" encode-string \" ATY,Card#\" property \
         \" 1.88\" encode-string \" ATY,Fcode\" property \
         device-end then init-program go"
    )
}

/// The display card: QEMU's standard VGA, or the Radeon of the Radeon build.
/// It comes before every other PCI device, so none takes its slot.
fn card(args: &mut Vec<String>, c: &Config) {
    if c.card != Card::Radeon {
        push(args, &["-vga", "std", "-g", &c.display_res]);
        return;
    }
    let loader = format!("loader,addr=0x4000000,file={RADEON_DIR}/ppc-ndrvloader");
    let boot = format!("boot-command={}", radeon_boot_command());
    let device = format!("{RADEON_DEVICE},addr=0e.0,vgamem_mb={RADEON_VRAM_MB},romfile=");
    push(
        args,
        &[
            "-L",
            RADEON_DIR,
            "-vga",
            "none",
            "-device",
            &loader,
            "-prom-env",
            &boot,
        ],
    );
    push(
        args,
        &[
            "-global",
            "uni-north-pci.agp-capable=on",
            "-device",
            &device,
        ],
    );
    push(args, &["-g", &c.display_res]);
}

fn ppc(args: &mut Vec<String>, s: &Start) {
    let c = s.config;
    let machine = format!("{},via=pmu", c.machine_type);
    push(
        args,
        &["-M", &machine, "-cpu", "7400_v2.9", "-m", &c.ram_size],
    );
    card(args, c);
    if s.facts.screamer {
        let audio = format!("{},id=audio0", s.facts.audio);
        push(
            args,
            &["-audiodev", &audio, "-global", "screamer.audiodev=audio0"],
        );
    }
    let mut net = String::from("user,id=net0");
    if !c.ssh_port.is_empty() {
        net += &format!(",hostfwd=tcp:127.0.0.1:{}-:22", c.ssh_port);
    }
    let mut nic = String::from("sungem,netdev=net0");
    if !c.mac_address.is_empty() {
        nic += &format!(",mac={}", c.mac_address);
    }
    let (hd_index, cd_index) = if s.boot_cd { (2, 1) } else { (1, 2) };
    let hd = format!("ide-hd,bus=ide.0,unit=0,drive=hd0,bootindex={hd_index}");
    push(
        args,
        &[
            "-netdev",
            &net,
            "-device",
            &nic,
            "-device",
            "pci-ohci,id=ohci",
        ],
    );
    push(
        args,
        &[
            "-device",
            "usb-mouse,bus=ohci.0",
            "-device",
            "usb-kbd,bus=ohci.0",
        ],
    );
    push(args, &["-drive", &hard_disk(c), "-device", &hd]);
    if let Some(shared) = s.shared_disk {
        let drive = format!("file={},format=raw,if=none,id=shared0", value(shared));
        push(
            args,
            &[
                "-drive",
                &drive,
                "-device",
                "ide-hd,bus=ide.1,unit=0,drive=shared0",
            ],
        );
    }
    if let Some(cd) = s.cd {
        let drive = format!("file={},format=raw,if=none,id=cd0,media=cdrom", value(cd));
        let device = format!("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex={cd_index}");
        push(args, &["-drive", &drive, "-device", &device]);
    }
}

#[cfg(test)]
#[path = "../tests/unit/qemu.rs"]
mod tests;
