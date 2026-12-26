//! Starting a VM. The order matters: everything that can fail is checked before
//! anything is written, the hard disk is made last, and the VM's disk stays
//! locked from the first look until QEMU ends.

use crate::config::{self, Arch, Card, Config};
use crate::db::{Database, Item, Kind};
use crate::fail::{Context, Fail, Result};
use crate::files::{self, Temp};
use crate::host::Host;
use crate::inuse::{disk_use, Use};
use crate::lock::{DiskLock, Refused};
use crate::proc::{self, capture, which, Output};
use crate::qemu::Version;
use crate::shared::command_for;
use crate::ui::{self, Choice};
use crate::{catalog, fetch, pram, qemu};
use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

#[derive(Default)]
pub struct Options {
    /// A VM name or a config file, as typed.
    pub vm: Option<String>,
    pub iso: Option<String>,
    pub boot_cd: bool,
    pub yes: bool,
}

/// The shipped VM the README says to begin with.
const FIRST_VM: &str = "68k_quadra_800";
const NO_ISO: &str = "None (Boot from hard disk)";

/// A bare name means that VM in vms/; anything else is a path from where the
/// user stands.
fn config_path(host: &Host, vm: &str) -> String {
    let from_caller = host.caller_dir.join(vm);
    if !from_caller.is_file() {
        if let Some((_, path)) = vms().into_iter().find(|(name, _)| name == vm) {
            return path.to_string_lossy().into_owned();
        }
        if !vm.contains('/') && Path::new(vm).extension().is_none_or(|e| e != "conf") {
            return format!("vms/{vm}/{vm}.conf");
        }
    }
    from_caller.to_string_lossy().into_owned()
}

fn user_home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

pub fn load_config(path: &str) -> Result<Config> {
    if !Path::new(path).is_file() {
        crate::fail!(
            "Config file not found ({path}). See the VMs you have with: {} list",
            ui::me()
        );
    }
    let text = fs::read_to_string(path).context(|| format!("Could not read {path}"))?;
    let config = config::load(path, &text, &user_home())?;
    check_files_differ(path, &config)?;
    Ok(config)
}

/// The PRAM file is written to, and two disks cannot be one file.
fn check_files_differ(conf: &str, c: &Config) -> Result<()> {
    let same = |a: &str, b: &str| files::same_file(Path::new(a), Path::new(b));
    for (a, b, names) in [
        (&c.hd_image, &c.shared_disk, "HD_IMAGE and SHARED_DISK"),
        (&c.pram_file, &c.hd_image, "PRAM_FILE and HD_IMAGE"),
        (&c.pram_file, &c.shared_disk, "PRAM_FILE and SHARED_DISK"),
    ] {
        if same(a, b) {
            crate::fail!("Config '{conf}': {names} are the same file");
        }
    }
    Ok(())
}

/// Whether a name found in a folder can be used; says so when it cannot.
fn usable_name(path: &Path) -> bool {
    let usable = path.to_str().is_some();
    if !usable {
        ui::info(&format!(
            "Passed over, because its name is not UTF-8 text: {}. Rename it to use it.",
            path.display()
        ));
    }
    usable
}

/// Every VM: its name and config file, by name.
pub fn vms() -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for dir in fs::read_dir("vms").into_iter().flatten().flatten() {
        let folder = dir.file_name().to_string_lossy().into_owned();
        let confs: Vec<PathBuf> = fs::read_dir(dir.path())
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| file.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "conf"))
            .filter(|p| usable_name(p))
            .collect();
        for path in &confs {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            // A renamed folder keeps its old config's name and is still one VM.
            let name = if confs.len() == 1 || stem == folder.as_str() {
                folder.clone()
            } else {
                format!("{folder}/{stem}")
            };
            found.push((name, path.clone()));
        }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found
}

/// The local source build's tool if there is one, else the one on PATH.
pub fn local_or_path(host: &Host, name: &str) -> Option<String> {
    let local = host.qemu_install_dir.join("bin").join(name);
    let local = local.to_string_lossy();
    if which(&local).is_some() {
        return Some(local.into_owned());
    }
    which(name).map(|_| name.to_string())
}

/// The way out when `bin` is a local build that does not serve: it is used
/// before any installed QEMU, so installing one changes nothing by itself.
/// Nothing is said of an installed one.
pub fn set_aside(host: &Host, bin: &str) -> String {
    if !Path::new(bin).starts_with(&host.qemu_install_dir) {
        return String::new();
    }
    let dir = host.qemu_install_dir.to_string_lossy();
    // A folder the user named is not one to tell them to rename.
    let way = if host.qemu_install_dir.ends_with("qemu-install") {
        format!(
            "rename it: mv {} {}",
            ui::shell_word(&dir),
            ui::shell_word(&format!("{dir}.old"))
        )
    } else {
        "change QEMUMAC_QEMU_INSTALL_DIR".into()
    };
    format!("\nThis is the local build in {dir}, which is used before an installed QEMU. To use the installed one, {way}")
}

pub struct Qemu {
    pub bin: String,
    pub img: String,
}

fn find_qemu(host: &Host, arch: Arch) -> Result<Qemu> {
    let name = format!("qemu-system-{}", arch.name());
    let Some(bin) = local_or_path(host, &name) else {
        crate::fail!(
            "QEMU executable '{name}' not found. Run: {} install",
            ui::me()
        );
    };
    let img = if bin.contains('/') {
        ui::info(&format!(
            "Using the local QEMU build in {}",
            host.qemu_install_dir.display()
        ));
        local_or_path(host, "qemu-img")
    } else {
        Some("qemu-img".into())
    };
    Ok(Qemu {
        bin,
        img: img.unwrap_or_else(|| "qemu-img".into()),
    })
}

/// What QEMU answers to a question, on either stream.
pub fn probe(bin: &str, args: &[&str]) -> String {
    asked(bin, args).map(|o| o.all()).unwrap_or_default()
}

/// QEMU takes a moment to start, and its answers do not change while we run.
fn asked(bin: &str, args: &[&str]) -> Option<Output> {
    static SAID: Mutex<BTreeMap<String, Output>> = Mutex::new(BTreeMap::new());
    let question = format!("{bin}\0{}", args.join("\0"));
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(answer) = said.get(&question) {
        return Some(answer.clone());
    }
    let answer = capture(bin, args)?;
    said.insert(question, answer.clone());
    Some(answer)
}

/// Refuse a QEMU older than the floor with a message that says what to do; its
/// own complaint about an unknown property gives no hint.
fn require_version(host: &Host, bin: &str) -> Result<()> {
    match qemu_version(bin) {
        Version::Broken(why) => crate::fail!(
            "'{bin}' does not run: {why}\nPut it right, or reinstall with: {} install{}",
            ui::me(),
            set_aside(host, bin)
        ),
        Version::Unreadable => ui::info(&format!(
            "Could not read the QEMU version from '{bin}' - continuing anyway"
        )),
        Version::TooOld(v) => crate::fail!(
            "{}. Build a current one with:\n  {} install --method stable --location local{}",
            qemu::too_old(&v),
            ui::me(),
            set_aside(host, bin)
        ),
        Version::Fits(_) => {}
    }
    Ok(())
}

pub fn qemu_version(bin: &str) -> Version {
    match asked(bin, &["--version"]) {
        Some(o) if o.ok() => qemu::version(&o.stdout),
        Some(o) => Version::Broken(qemu::failure(o.status, &o.stderr)),
        None => Version::Broken("it could not be started".into()),
    }
}

/// The card's firmware, put in place if this folder does not have it yet.
fn require_radeon_firmware() -> Result<()> {
    catalog::radeon_firmware()?;
    for name in qemu::RADEON_FILES {
        let path = format!("{}/{name}", qemu::RADEON_DIR);
        if !Path::new(&path).is_file() {
            crate::fail!("Radeon firmware is missing ({path})");
        }
    }
    Ok(())
}

/// Why this QEMU cannot offer the card the config asks for, if it cannot.
fn radeon_missing(host: &Host, conf: &str, c: &Config, bin: &str) -> Option<String> {
    if c.card != Card::Radeon || qemu::has_radeon(&probe(bin, &["-device", "help"])) {
        return None;
    }
    let how = if host.macos {
        format!(
            "Build one with:\n  {} install --method radeon --location local",
            ui::me()
        )
    } else {
        format!("That build is for macOS: set DISPLAY_GPU=\"std\" in {conf}.")
    };
    Some(format!(
        "DISPLAY_GPU=\"radeon9700\" needs a QEMU with the {} device, and '{bin}' does not have it.\n{how}",
        qemu::RADEON_DEVICE
    ))
}

/// The hard disk is attached as qcow2, so anything else there is refused before
/// a pram file or a shared disk is made for it.
fn require_disk_file(host: &Host, conf: &str, c: &Config) -> Result<()> {
    // Making the disk there would write to wherever the link points.
    let shared = Path::new(&c.shared_disk);
    if shared.is_symlink() && !shared.exists() {
        crate::fail!(
            "Config '{conf}': SHARED_DISK=\"{}\" is a link to something that is not there. Plug in its drive, or remove the link.",
            c.shared_disk
        );
    }
    let hd = Path::new(&c.hd_image);
    if !files::occupied(hd) {
        return Ok(());
    }
    if !hd.is_file() {
        crate::fail!(
            "Config '{conf}': HD_IMAGE=\"{}\" is not a disk image file",
            c.hd_image
        );
    }
    if files::head(hd, 4)? == qemu::QCOW2_MAGIC {
        return Ok(());
    }
    let copy = format!("{}-copy.qcow2", c.hd_image.trim_end_matches(".qcow2"));
    crate::fail!(
        "Config '{conf}': HD_IMAGE=\"{}\" is not a qcow2 disk image, the only kind a VM starts from. Convert a copy, which leaves the file as it is:\n  qemu-img convert -O qcow2 {} {}\nThen set HD_IMAGE to the copy.",
        c.hd_image,
        host.typed_path(&c.hd_image),
        host.typed_path(&copy)
    )
}

/// A "~user", or a "~/" inside quotes, is not expanded: the disk would be made
/// blank in a folder of that name. One that is there already is used.
fn require_expanded(conf: &str, c: &Config) -> Result<()> {
    for (name, path) in [
        ("HD_IMAGE", &c.hd_image),
        ("PRAM_FILE", &c.pram_file),
        ("SHARED_DISK", &c.shared_disk),
    ] {
        if path.starts_with('~') && !files::occupied(Path::new(path)) {
            crate::fail!(
                "Config '{conf}': {name}=\"{path}\" is not expanded. Write the whole path, or $HOME/ and the rest."
            );
        }
    }
    Ok(())
}

/// Something that is not a PRAM file is never patched.
fn require_pram_file(conf: &str, path: &Path) -> Result<()> {
    if files::occupied(path)
        && !fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == pram::SIZE)
    {
        crate::fail!(
            "Config '{conf}': PRAM_FILE '{}' is not a PRAM file (it should be 256 bytes). Move it away and run again.",
            path.display()
        );
    }
    Ok(())
}

/// The PRAM file a start would read: the one named, else the disk's own, else
/// the pram.img beside it (see `claim_pram`).
fn require_pram(conf: &str, c: &Config) -> Result<()> {
    if c.arch != Arch::M68k {
        return Ok(());
    }
    if !c.pram_file.is_empty() {
        return require_pram_file(conf, Path::new(&c.pram_file));
    }
    let own = format!("{}.pram", c.hd_image);
    let beside = files::parent(Path::new(&c.hd_image)).join("pram.img");
    let used = if files::occupied(Path::new(&own)) {
        Path::new(&own)
    } else {
        &beside
    };
    require_pram_file(conf, used)
}

/// Why this QEMU could not open a window, however it is run.
pub fn window_unbuilt(host: &Host, bin: &str) -> Option<String> {
    qemu::lacks_window(&probe(bin, &["-display", "help"]), host.macos).then(|| {
        format!(
            "This QEMU cannot open a window: '{bin} -display help' does not list {}. Install one that can: {} install",
            qemu::window_display(host.macos),
            ui::me()
        )
    })
}

pub const NO_DESKTOP: &str = "There is no desktop session to open the Mac's window in (neither DISPLAY nor WAYLAND_DISPLAY is set). Run this from the desktop, not from a plain SSH login.";

fn window_missing(host: &Host, bin: &str) -> Option<String> {
    window_unbuilt(host, bin).or_else(|| (!host.desktop).then(|| NO_DESKTOP.into()))
}

/// QEMU's monitor, beside the hard disk and named for it, so that two disks in
/// one folder never share one.
fn monitor_socket(c: &Config) -> String {
    format!("{}.sock", c.hd_image)
}

/// The system holds a socket's path in a small fixed space, and QEMU gives up
/// on a longer one when the disks have already been made.
fn require_socket_path(host: &Host, conf: &str, c: &Config) -> Result<()> {
    let most = if host.macos { 103 } else { 107 };
    let socket = monitor_socket(c);
    if socket.len() > most {
        crate::fail!(
            "Config '{conf}': the path of HD_IMAGE is too long: '{socket}' has {} characters and may have {most}. Use a shorter path.",
            socket.len()
        );
    }
    Ok(())
}

/// Everything that would stop a start and can be seen without changing
/// anything. `run` and `doctor` both ask here. Some: the config is sound, but
/// this computer cannot show it: no window, or no such card in this QEMU.
fn preflight(host: &Host, conf: &str, c: &Config, bin: &str) -> Result<Option<String>> {
    require_version(host, bin)?;
    require_audiodev(conf, c, bin)?;
    require_disk_file(host, conf, c)?;
    require_expanded(conf, c)?;
    require_socket_path(host, conf, c)?;
    require_pram(conf, c)?;
    Ok(window_missing(host, bin).or_else(|| radeon_missing(host, conf, c, bin)))
}

/// What `doctor` says of a VM: broken, not available on this computer, or fine.
pub fn start_problem(host: &Host, conf: &str) -> Result<Option<String>> {
    let config = load_config(conf)?;
    let name = format!("qemu-system-{}", config.arch.name());
    if !config.default_installer.is_empty() {
        default_installer(conf, &config, &catalog::database()?)?;
    }
    // Not the VM's fault, and already counted where QEMU is looked at.
    let Some(bin) = local_or_path(host, &name) else {
        return Ok(Some(format!("It needs {name}, which is not installed.")));
    };
    preflight(host, conf, &config, &bin)
}

/// The database entry DEFAULT_INSTALLER names, if a Mac of this kind can boot
/// it. An entry of the user's own that names no processor is taken as it is.
fn default_installer(conf: &str, c: &Config, db: &Database) -> Result<Item> {
    let key = &c.default_installer;
    let named = format!("DEFAULT_INSTALLER=\"{key}\" in {conf}");
    let advice = "Fix or remove that line, or pass --iso.";
    let Some(item) = db.find(key, Kind::Cd) else {
        crate::fail!("{named} is not in the software database. {advice}");
    };
    let arch = c.arch.name();
    if !item.architectures.is_empty() && !item.architectures.iter().any(|a| a == arch) {
        crate::fail!(
            "{named} is for {}, not {arch}. {advice}",
            item.architectures.join(" and ")
        );
    }
    Ok(item)
}

/// A backend this QEMU was not built with stops it after the disks are made.
fn require_audiodev(conf: &str, c: &Config, bin: &str) -> Result<()> {
    let wanted = &c.audio_backend;
    // A PowerMac without the sound chip is given no audio backend at all.
    if wanted.is_empty() || (c.arch == Arch::Ppc && !screamer(bin)) {
        return Ok(());
    }
    let help = probe(bin, &["-audiodev", "help"]);
    if qemu::has_audiodev(&help, wanted) {
        return Ok(());
    }
    let has = qemu::audio_backends(&help).unwrap_or_default().join(" ");
    Err(Fail::new(format!(
        "{conf} sets AUDIO_BACKEND=\"{wanted}\", which this QEMU does not have. It has: {has}\n       Use one of those, or remove the line."
    )))
}

fn screamer(bin: &str) -> bool {
    qemu::has_screamer(&probe(bin, &["-device", "screamer,help"]))
}

/// QEMU defaults to ALSA on Linux, and with no sound card the Quadra's sound
/// chip then makes QEMU crash. So one is always chosen.
fn audio_backend(host: &Host, c: &Config, bin: &str) -> String {
    if !c.audio_backend.is_empty() {
        return c.audio_backend.clone();
    }
    if host.macos {
        return "coreaudio".into();
    }
    let has = |name: &str| qemu::has_audiodev(&probe(bin, &["-audiodev", "help"]), name);
    if capture("pactl", ["info"]).is_some_and(|o| o.ok()) && has("pa") {
        return "pa".into();
    }
    // Cards are listed as " 0 [name ...".
    let card = fs::read_to_string(&host.sound_cards).is_ok_and(|t| {
        t.lines().any(|l| {
            l.trim_start()
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .starts_with(" [")
        })
    });
    if card && has("alsa") {
        return "alsa".into();
    }
    "none".into()
}

/// Nothing is installed: there is no hard disk yet, or nothing was ever written
/// to it. A disk qemu-img will not report on counts as used.
fn needs_install(img: &str, disk: &str) -> bool {
    if !files::occupied(Path::new(disk)) {
        return true;
    }
    let Some(out) = capture(img, ["map", "--output=json", disk]).filter(crate::proc::Output::ok)
    else {
        return false;
    };
    let Ok(serde_json::Value::Array(extents)) = serde_json::from_str(&out.stdout) else {
        return false;
    };
    let data: Vec<Option<bool>> = extents
        .iter()
        .map(|e| e.get("data").and_then(serde_json::Value::as_bool))
        .collect();
    data.contains(&Some(false)) && !data.contains(&Some(true))
}

/// Held until this program, and then the QEMU it becomes, ends.
fn lock_vm(c: &Config) -> Result<DiskLock> {
    DiskLock::take(Path::new(&c.hd_image)).map_err(|r| match r {
        Refused::Held(who) => Fail::new(format!(
            "This VM is being started or is running already. {who} Shut down the Mac in it, then retry."
        )),
        Refused::Unusable(why) => Fail::new(why),
    })
}

fn refuse_if_running(host: &Host, c: &Config) -> Result<()> {
    match disk_use(host, Path::new(&c.hd_image)) {
        Use::Free => Ok(()),
        Use::Busy(who) => Err(Fail::new(format!(
            "This VM is already running ({} has {} open). Shut it down first.",
            if who.is_empty() { "something" } else { &who },
            c.hd_image
        ))),
        Use::Unknown(why) => Err(Fail::new(format!(
            "Cannot tell whether this VM is already running. {why}"
        ))),
    }
}

/// QEMU forwards the guest's SSH to this port, and says little when it cannot.
fn require_free_port(conf: &str, c: &Config) -> Result<()> {
    if c.arch != Arch::Ppc || c.ssh_port.is_empty() {
        return Ok(());
    }
    let port = &c.ssh_port;
    let tried = port
        .parse()
        .map(|p: u16| TcpListener::bind((Ipv4Addr::LOCALHOST, p)));
    match tried {
        Ok(Err(e)) => Err(Fail::new(format!(
            "Port {port} cannot be used ({e}): another VM or program may have it.\nChange SSH_PORT in {conf}, or remove the line to run without SSH."
        ))),
        _ => Ok(()),
    }
}

/// The CD to attach and what to boot, as far as the user has said.
struct Media {
    cd: Option<String>,
    boot_cd: bool,
}

/// The PRAM file beside a disk, used when the config names none: the disk's
/// own, or the pram.img that was there first, for one VM at a time.
fn claim_pram(conf: &str, c: &mut Config) -> Result<DiskLock> {
    let take = |path: &str| {
        files::ensure_directory(files::parent(Path::new(path)))?;
        Ok::<_, Fail>(DiskLock::take(Path::new(path)))
    };
    let named = !c.pram_file.is_empty();
    if !named {
        let own = format!("{}.pram", c.hd_image);
        let shared = files::parent(Path::new(&c.hd_image)).join("pram.img");
        let shared = shared.to_string_lossy().into_owned();
        c.pram_file.clone_from(&own);
        if !files::occupied(Path::new(&own)) && files::occupied(Path::new(&shared)) {
            match take(&shared)? {
                Ok(lock) => {
                    c.pram_file = shared;
                    check_files_differ(conf, c)?;
                    return Ok(lock);
                }
                Err(Refused::Held(_)) => ui::info(&format!(
                    "Another running VM has {shared}: this one gets its own."
                )),
                Err(Refused::Unusable(why)) => return Err(Fail::new(why)),
            }
        }
    }
    check_files_differ(conf, c)?;
    take(&c.pram_file)?.map_err(|r| match r {
        Refused::Held(who) => Fail::new(format!(
            "PRAM_FILE '{}' of {conf} is in use by another VM. {who} Give each VM its own.",
            c.pram_file
        )),
        Refused::Unusable(why) => Fail::new(why),
    })
}

/// A finished disk image that is not at its path yet. Dropped, it is removed.
struct NewImage {
    disk: PathBuf,
    path: PathBuf,
    _temp: Temp,
    _guard: proc::Interruptible,
}

impl NewImage {
    /// By a step that cannot overwrite.
    fn place(self) -> Result<()> {
        proc::check_interrupt()?;
        files::place_new(&self.disk, &self.path)
    }
}

struct Vm<'a> {
    host: &'a Host,
    conf: String,
    config: Config,
    qemu: Qemu,
    yes: bool,
}

impl Vm<'_> {
    fn installer(&self, db: &Database) -> Option<Item> {
        db.find(&self.config.default_installer, Kind::Cd)
    }

    /// Download the VM's default installer and boot from it.
    fn first_run_installer(&self, media: &mut Media) -> Result<()> {
        ui::header("Setting up first-run installer");
        ui::info("VM appears to be new - setting up installer media automatically");
        // Stop here, before any disk exists.
        let item = default_installer(&self.conf, &self.config, &catalog::database()?)?;
        let item = item.checked()?;
        let path = item.destination();
        if !Path::new(&path).is_file() {
            ui::info(&format!("'{}' will be downloaded to {path}.", item.name));
            let refused = "Nothing downloaded. Use --iso to supply your own installer.";
            fetch::confirm_cd(&item.url, "Download it now?", self.yes, refused)?;
        }
        fetch::item_to(item, Path::new(&path))?;
        media.cd = Some(path);
        ui::info("Configured to boot from installer media");
        Ok(())
    }

    fn fetch_rom() -> Result<()> {
        let path = Path::new(qemu::M68K_ROM);
        if path.is_file() {
            return Ok(());
        }
        ui::header("Setting up m68k ROM");
        ui::info("ROM file not found - downloading automatically");
        let Some(item) = catalog::database()?.find("quadra800", Kind::Rom) else {
            crate::fail!(
                "The software database has no Quadra 800 ROM. Put it at '{}' yourself.",
                qemu::M68K_ROM
            );
        };
        fetch::item_to(item.checked()?, path)
    }

    /// The CD and ROM this start needs, downloading what is missing.
    fn prepare_media(&self, media: &mut Media, new_vm: bool) -> Result<()> {
        if new_vm && !self.config.default_installer.is_empty() {
            // An explicit --iso wins over DEFAULT_INSTALLER.
            match media.cd {
                None => self.first_run_installer(media)?,
                Some(_) => ui::info(
                    "Using the ISO given on the command line instead of the default installer",
                ),
            }
        }
        // An empty disk has nothing to boot but a CD.
        if new_vm {
            if media.cd.is_none() {
                return Err(self.nothing_to_boot());
            }
            media.boot_cd = true;
        }
        if media.boot_cd && media.cd.is_none() {
            crate::fail!("--boot-from-cd needs a CD: pass --iso <file> too.");
        }
        if self.config.arch == Arch::M68k {
            Self::fetch_rom()?;
        }
        if let Some(cd) = &media.cd {
            if !Path::new(cd).is_file() {
                crate::fail!("ISO file '{cd}' is specified but not found.");
            }
        }
        Ok(())
    }

    /// Set the boot device, making the PRAM file if there is none.
    fn prepare_pram(&self, boot_cd: bool) -> Result<()> {
        let path = Path::new(&self.config.pram_file);
        let shown = path.display();
        require_pram_file(&self.conf, path)?;
        if !files::occupied(path) {
            ui::info(&format!("PRAM file not found. Creating '{shown}'."));
            let temp = Temp::file(files::parent(path))?;
            fs::write(&temp.path, [0u8; pram::SIZE as usize])
                .context(|| format!("Failed to create PRAM file '{shown}'"))?;
            files::place_new(&temp.path, path)?;
        }
        let (id, what) = if boot_cd {
            (self.config.cd_scsi_id, "CD-ROM")
        } else {
            (self.config.hd_scsi_id, "the hard disk")
        };
        ui::info(&format!(
            "Patching PRAM to boot from {what} (SCSI ID {id})..."
        ));
        pram::set_boot(path, id).context(|| format!("Could not set the boot device in {shown}"))
    }

    /// Make a disk image for `path`. QEMU writes it in a temporary folder
    /// beside it: nothing is at `path` until `NewImage::place`.
    fn make_image(&self, format: &str, path: &str, size: &str, setting: &str) -> Result<NewImage> {
        let path = Path::new(path);
        let dir = files::parent(path);
        let guard = proc::interruptible();
        let temp = Temp::folder(dir)?;
        let disk = temp.path.join("disk");
        let failed = || {
            format!(
                "Failed to create disk image '{}' of size {size} ({setting} in {})",
                path.display(),
                self.conf
            )
        };
        let mut create = Command::new(&self.qemu.img);
        create.args(["create", "-f", format]).arg(&disk).arg(size);
        let (status, said) = proc::run_keeping_errors(&mut create)?;
        if !status.success() {
            crate::fail!("{}: {}", failed(), said.trim_end());
        }
        Ok(NewImage {
            disk,
            path: path.to_path_buf(),
            _temp: temp,
            _guard: guard,
        })
    }

    /// Attach the shared disk only when it is known to be free: nothing
    /// arbitrates access, so two writers corrupt the volume. The lock is
    /// returned for QEMU to keep; else why it is left out.
    fn shared_disk(&self) -> Result<std::result::Result<DiskLock, String>> {
        let disk = &self.config.shared_disk;
        let not = format!("The shared disk {disk} is NOT attached:");
        let lock = match DiskLock::take(Path::new(disk)) {
            Ok(lock) => lock,
            Err(Refused::Held(who)) => {
                return Ok(Err(format!(
                    "{not} something else is opening or using it. {who}"
                )))
            }
            Err(Refused::Unusable(why)) => return Ok(Err(format!("{not} {why}"))),
        };
        match disk_use(self.host, Path::new(disk)) {
            Use::Free => {}
            Use::Busy(who) => {
                let by = if who.is_empty() {
                    who
                } else {
                    format!(" ({who})")
                };
                return Ok(Err(format!(
                    "{not} another VM or the host is using it{by}. Close that (or run {}) and restart this VM.",
                    command_for(self.host, disk, "release")
                )));
            }
            Use::Unknown(why) => {
                return Ok(Err(format!(
                    "{not} cannot tell whether it is in use. {why}"
                )))
            }
        }
        if !Path::new(disk).is_file() {
            let size = &self.config.shared_disk_size;
            ui::info(&format!("Creating the shared disk '{disk}' ({size})."));
            self.make_image("raw", disk, size, "SHARED_DISK_SIZE")?
                .place()?;
            ui::info("Initialise it as Mac OS Standard (HFS) inside a VM before using it.");
        }
        Ok(Ok(lock))
    }

    fn attached_installer(&self, cd: &str) -> Option<Item> {
        let item = self.installer(&catalog::database().ok()?)?;
        (Path::new(cd).file_name() == Path::new(&item.destination()).file_name()).then_some(item)
    }

    /// "qemumac run NAME" for this VM, as the user can type it.
    fn run_command(&self) -> String {
        let vm = vms()
            .into_iter()
            .find(|(_, path)| path == Path::new(&self.conf))
            .map_or(self.conf.clone(), |(n, _)| n);
        let vm = if vm == self.conf {
            self.host.typed_path(&vm)
        } else {
            ui::shell_word(&vm)
        };
        format!("{} run {vm}", ui::me())
    }

    /// The command that boots `cd`, from wherever the user is.
    fn boot_cd_command(&self, cd: &str) -> String {
        format!(
            "{} --iso {} --boot-from-cd",
            self.run_command(),
            self.host.typed_path(cd)
        )
    }

    /// The one refusal of the menu and of `run NAME`: an empty disk and no CD.
    fn nothing_to_boot(&self) -> Fail {
        Fail::new(format!(
            "The hard disk is empty and there is no CD to start from. Get an installer with: {} download\nThen, or with a CD image of your own in place of CD.iso, run: {} --iso CD.iso --boot-from-cd",
            ui::me(),
            self.run_command()
        ))
    }

    fn first_boot_help(&self, cd: &str, shared: bool) {
        ui::header("First boot");
        ui::info("The hard disk is empty.");
        if shared {
            self.which_disk_is_which();
        }
        ui::info("In the window that opens:");
        let installer = self.attached_installer(cd);
        let run = self.run_command();
        for step in first_boot_steps(installer.as_ref(), &run) {
            ui::info(&step);
        }
        let again = self.boot_cd_command(cd);
        if installer.is_some() {
            ui::info(&format!("If you stop before initialising the hard disk, run {run} again: the installer starts by itself."));
            ui::info(&format!("After that, start the installer with: {again}"));
        } else {
            ui::info(&format!(
                "If you stop before installing, start the CD again with: {again}"
            ));
        }
    }

    /// An installer shows two blank disks; only the sizes tell them apart.
    fn which_disk_is_which(&self) {
        let size = fs::metadata(&self.config.shared_disk).map_or(0, |m| m.len() / 1_048_576);
        ui::info(&format!(
            "Two disks are offered: the hard disk is the {} one, the {size}M one is the shared disk.",
            self.config.hd_size
        ));
        ui::info("Do not install onto the shared disk. Initialise it only while it is blank, as Mac OS Standard (HFS).");
    }

    /// The VM's disks and port, taken for this start. The locks, to be kept.
    fn claim(&mut self) -> Result<Vec<DiskLock>> {
        let mut locks = vec![lock_vm(&self.config)?];
        refuse_if_running(self.host, &self.config)?;
        require_free_port(&self.conf, &self.config)?;
        if self.config.arch == Arch::M68k {
            locks.push(claim_pram(&self.conf, &mut self.config)?);
        }
        Ok(locks)
    }

    /// The hard disk is still as it was before the questions and downloads.
    fn look_again(&self, create: bool, new_vm: bool) -> Result<()> {
        let c = &self.config;
        refuse_if_running(self.host, c)?;
        if create && files::occupied(Path::new(&c.hd_image)) {
            crate::fail!(
                "'{}' appeared while QemuMac was waiting. Run it again.",
                c.hd_image
            );
        }
        if !create && new_vm && !needs_install(&self.qemu.img, &c.hd_image) {
            crate::fail!(
                "'{}' was written to while QemuMac was waiting. Run it again.",
                c.hd_image
            );
        }
        Ok(())
    }

    /// Whether QEMU's window can smooth a zoomed picture. The option is newer
    /// than the oldest QEMU accepted, so asked. An unloadable -bios makes QEMU
    /// exit right after reading -display.
    fn smooth_zoom(&self) -> bool {
        let c = &self.config;
        let asked = [
            "-M",
            &c.machine_type,
            "-display",
            "cocoa,zoom-interpolation=on",
            "-bios",
            "/nonexistent",
        ];
        self.host.macos
            && c.display_zoom
            && c.display_smooth
            && !probe(&self.qemu.bin, &asked).contains("is unexpected")
    }

    /// What the user should know before the window opens.
    fn announce(&self) {
        let c = &self.config;
        if !self.host.macos {
            ui::info("Right-Ctrl + G releases the mouse.");
        }
        if c.card == Card::Radeon {
            ui::info(&format!(
                "Display card: ATI Radeon 9700 PRO ({} MB)",
                qemu::RADEON_VRAM_MB
            ));
        }
        if c.arch == Arch::Ppc && !c.ssh_port.is_empty() {
            ui::info(&format!(
                "SSH: ssh -p {} <user>@127.0.0.1 (turn on Remote Login in the guest)",
                c.ssh_port
            ));
        }
    }

    /// Check, prepare, and become QEMU. Returns only on failure.
    fn start(mut self, mut media: Media) -> Result<()> {
        if let Some(why) = preflight(self.host, &self.conf, &self.config, &self.qemu.bin)? {
            return Err(Fail::new(why));
        }
        // Before anything is downloaded for a disk that could not be made. A
        // local build brings its own.
        if self.qemu.img == "qemu-img" {
            proc::require(&["qemu-img"])?;
        }
        if self.config.card == Card::Radeon {
            require_radeon_firmware()?;
        }

        let locks = self.claim()?;
        let c = &self.config;
        let hd = Path::new(&c.hd_image);
        let create = !files::occupied(hd);
        let new_vm = needs_install(&self.qemu.img, &c.hd_image);
        // Nothing is put at HD_IMAGE before everything that can fail has
        // been done, so a failed start leaves no hard disk behind.
        self.prepare_media(&mut media, new_vm)?;

        // Prompts and downloads take a long time: look again.
        self.look_again(create, new_vm)?;
        if c.arch == Arch::M68k {
            self.prepare_pram(media.boot_cd)?;
        }
        // Made before the shared disk, so that a size qemu-img will not make
        // stops the start first. Put in place after it, so that a shared disk
        // that cannot be made leaves no blank hard disk.
        let new_disk = if create {
            ui::info(&format!(
                "Hard disk not found. Creating '{}' ({}).",
                c.hd_image, c.hd_size
            ));
            Some(self.make_image("qcow2", &c.hd_image, &c.hd_size, "HD_SIZE")?)
        } else {
            None
        };
        let shared = self.shared_disk()?;
        if let Some(disk) = new_disk {
            disk.place()?;
        }
        self.exec(&media, new_vm, locks, shared)
    }

    /// Start QEMU on what is ready. Returns only on failure.
    fn exec(
        &self,
        media: &Media,
        new_vm: bool,
        mut locks: Vec<DiskLock>,
        shared: std::result::Result<DiskLock, String>,
    ) -> Result<()> {
        let c = &self.config;
        let bin = &self.qemu.bin;
        // One of this name is left by an earlier run of this disk, which is
        // locked: nothing else is listening on it.
        let socket = monitor_socket(c);
        if fs::symlink_metadata(&socket).is_ok_and(|m| m.file_type().is_socket()) {
            let _ = fs::remove_file(&socket);
        }
        let smooth = self.smooth_zoom();
        let screamer = c.arch == Arch::Ppc && screamer(bin);
        let audio = if c.arch == Arch::M68k || screamer {
            audio_backend(self.host, c, bin)
        } else {
            String::new()
        };
        self.announce();
        let line = qemu::command(&qemu::Start {
            config: c,
            facts: qemu::Facts {
                macos: self.host.macos,
                smooth,
                audio: &audio,
                screamer,
            },
            binary: bin,
            monitor_socket: &socket,
            shared_disk: shared.is_ok().then_some(c.shared_disk.as_str()),
            cd: media.cd.as_deref(),
            boot_cd: media.boot_cd,
        });
        // Last, so that nothing scrolls it away.
        if let (true, Some(cd)) = (new_vm, &media.cd) {
            self.first_boot_help(cd, shared.is_ok());
        }
        match shared {
            Ok(lock) => locks.push(lock),
            Err(warning) => ui::error(&warning),
        }
        become_qemu(&line, &locks)
    }
}

/// Replace this program with QEMU, which keeps the locks. Returns on failure.
fn become_qemu(line: &[String], locks: &[DiskLock]) -> Result<()> {
    proc::check_interrupt()?;
    ui::info("Starting QEMU...");
    ui::plain("---");
    for lock in locks {
        let keep = || "Could not hand the disk lock to QEMU".to_string();
        lock.keep_across_exec().context(keep)?;
    }
    let error = Command::new(&line[0]).args(&line[1..]).exec();
    Err(Fail::new(format!("Could not start {}: {error}", line[0])))
}

/// What to do in the window: the installer's own steps from the database, else
/// the usual ones. `run` is the command that starts this VM from its hard disk.
fn first_boot_steps(installer: Option<&Item>, run: &str) -> Vec<String> {
    let steps: Vec<&str> = match installer {
        Some(item) if !item.first_boot.is_empty() => {
            item.first_boot.iter().map(String::as_str).collect()
        }
        _ => vec![
            "Initialise the hard disk (Drive Setup; Disk Utility on Mac OS X)",
            "Run the installer onto it",
            "Shut down, then start it from its hard disk with: {run}",
        ],
    };
    let mut out: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| format!("  {}. {}", i + 1, s.replace("{run}", run)))
        .collect();
    let note = installer.map(|i| &i.first_boot_note);
    out.extend(note.filter(|n| !n.is_empty()).cloned());
    out
}

/// What the menu takes for a CD image, in either case.
const CD_EXTENSIONS: [&str; 6] = ["iso", "toast", "cdr", "dmg", "img", "dsk"];

/// The disk images in iso/, by kind and then name.
fn iso_files() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir("iso")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file() && usable_name(&e.path()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    CD_EXTENSIONS
        .iter()
        .flat_map(|ext| {
            names.iter().filter(move |n| {
                Path::new(n)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            })
        })
        .cloned()
        .collect()
}

/// The ISO and boot menus. None means "Back".
fn choose_iso(vm: &Vm) -> Result<Option<Media>> {
    let files = iso_files();
    // An empty disk has nothing to boot, so only a CD is offered.
    let empty = needs_install(&vm.qemu.img, &vm.config.hd_image);
    if empty && files.is_empty() {
        return Err(vm.nothing_to_boot());
    }
    let mut options = files.clone();
    if !empty {
        options.insert(0, NO_ISO.to_string());
    }
    loop {
        ui::header(if empty {
            "Select an ISO file to start from"
        } else {
            "Select an ISO file to attach (optional)"
        });
        ui::info(&format!(
            "Your own CD images appear here once they are in the iso/ folder (.{}).",
            CD_EXTENSIONS.join(", .")
        ));
        let Choice::Item(i) = ui::menu("Choose an ISO:", &options, true, "pass --iso FILE")? else {
            return Ok(None);
        };
        if options[i] == NO_ISO {
            return Ok(Some(Media {
                cd: None,
                boot_cd: false,
            }));
        }
        let cd = Some(format!("iso/{}", options[i]));
        // There is only one way to boot an empty disk's Mac.
        if empty {
            ui::info("The hard disk is empty, so this Mac boots from the CD.");
            return Ok(Some(Media { cd, boot_cd: true }));
        }
        let ways = [
            "Boot from hard disk (the CD appears on the desktop)".to_string(),
            "Boot from CD/ISO (for OS installation, etc.)".to_string(),
        ];
        match ui::menu(
            "How should the ISO be used?",
            &ways,
            true,
            "pass --iso FILE",
        )? {
            Choice::Item(way) => {
                return Ok(Some(Media {
                    cd,
                    boot_cd: way == 1,
                }))
            }
            Choice::Back => {}
        }
    }
}

fn interactive(host: &Host, yes: bool) -> Result<()> {
    loop {
        ui::header("Select a Virtual Machine to launch");
        let all = vms();
        if all.is_empty() {
            crate::fail!(
                "No VM configurations found in vms/. Create one with: {} new my_mac",
                ui::me()
            );
        }
        let entries: Vec<String> = all
            .iter()
            .map(|(name, path)| {
                let text = fs::read_to_string(path).unwrap_or_default();
                // The Radeon build is made and tested on macOS only.
                let needs_macos = !host.macos
                    && load_config(&path.to_string_lossy()).is_ok_and(|c| c.card == Card::Radeon);
                let entry = match config::description(&text).as_str() {
                    "" => name.clone(),
                    d => format!("{name} - {d}"),
                };
                if needs_macos {
                    format!("{entry} (needs macOS)")
                } else if name == FIRST_VM {
                    format!("{entry} (start here)")
                } else {
                    entry
                }
            })
            .collect();
        let instead = format!(
            "name the VM, as in {} run NAME ({} list shows the names)",
            ui::me(),
            ui::me()
        );
        let Choice::Item(i) = ui::menu("Choose a VM:", &entries, false, &instead)? else {
            continue;
        };
        let conf = all[i].1.to_string_lossy().into_owned();
        let config = load_config(&conf)?;
        let qemu = find_qemu(host, config.arch)?;
        let vm = Vm {
            host,
            conf,
            config,
            qemu,
            yes,
        };
        // A new VM with a default installer needs no ISO menu.
        if !vm.config.default_installer.is_empty()
            && needs_install(&vm.qemu.img, &vm.config.hd_image)
        {
            ui::header("First Run Detected");
            ui::info(&format!(
                "This VM will use its default installer: {}",
                vm.config.default_installer
            ));
            return vm.start(Media {
                cd: None,
                boot_cd: false,
            });
        }
        if let Some(media) = choose_iso(&vm)? {
            return vm.start(media);
        }
    }
}

pub fn run(host: &Host, options: &Options) -> Result<()> {
    let Some(name) = &options.vm else {
        if options.iso.is_some() || options.boot_cd {
            crate::fail!(
                "No VM named: '{} run NAME --iso FILE' (see '{} list')",
                ui::me(),
                ui::me()
            );
        }
        return interactive(host, options.yes);
    };
    let conf = config_path(host, name);
    let config = load_config(&conf)?;
    let qemu = find_qemu(host, config.arch)?;
    let cd = options
        .iso
        .as_ref()
        .map(|i| host.caller_dir.join(i).to_string_lossy().into_owned());
    let vm = Vm {
        host,
        conf,
        config,
        qemu,
        yes: options.yes,
    };
    vm.start(Media {
        cd,
        boot_cd: options.boot_cd,
    })
}
