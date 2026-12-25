//! Installing QEMU and the few tools QemuMac uses, on macOS (Homebrew) and
//! Ubuntu/Debian (apt). Every command is shown before it runs.

use crate::fail::{Context, Fail, Result};
use crate::files::{self, Temp};
use crate::host::Host;
use crate::lock::{DiskLock, Refused};
use crate::proc::{self, capture, which};
use crate::qemu::{self, Version};
use crate::ui::{self, Choice};
use crate::{run, ui::confirm};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const STABLE_REPO: &str = "https://gitlab.com/qemu-project/qemu.git";
const STABLE_TAG: &str = "v11.2.0";
/// What STABLE_TAG named when it was tested; a moved tag is refused.
const STABLE_COMMIT: &str = "88504569ca0b866453260fbc01f7990bbbf40b47";
// The radeon-9700 branch of matthewdeaves/qemu: QEMU 11.2 with the Radeon 9700
// and Screamer sound. Pinned: what was tested is in docs/QEMU-BUILDS.md.
const RADEON_REPO: &str = "https://github.com/matthewdeaves/qemu.git";
const RADEON_COMMIT: &str = "fdee9661df40f34f573cd774cf73cb94f839406b";
const SOURCE: &str = "qemu-source";

/// What configure cannot do without: slirp for the network, and on Linux
/// ALSA, the audio driver that is always asked for, and SDL, for the window.
const MAC_BUILD: &str = "libffi gettext glib pkg-config pixman ninja meson libslirp";
const APT_BUILD: &str = "git build-essential python3 python3-venv python3-dev ninja-build meson \
     pkg-config libglib2.0-dev libfdt-dev libpixman-1-dev zlib1g-dev libslirp-dev libasound2-dev \
     libsdl2-dev";

/// A feature a source build can have: the names pkg-config knows its library
/// by, what configure is then told, and the brew and apt packages that bring
/// it ("" where the system already has it, or cannot). Never required.
type Feature = (
    &'static [&'static str],
    &'static str,
    &'static str,
    &'static str,
);
// The window (gui) and the VGA firmware (seabios): apt only recommends them, and
// some systems skip what is recommended.
const QEMU_APT: &str = "qemu-system-gui qemu-system-misc qemu-system-ppc qemu-utils seabios";
const FEATURES: [Feature; 5] = [
    // On Linux the window is drawn with it, so it is in APT_BUILD.
    (&["sdl2"], "--enable-sdl", "sdl2", ""),
    (
        &["SDL2_image"],
        "--enable-sdl-image",
        "sdl2_image",
        "libsdl2-image-dev",
    ),
    (&["gnutls"], "--enable-gnutls", "gnutls", "libgnutls28-dev"),
    (
        &["libpng", "libpng16"],
        "--enable-png",
        "libpng",
        "libpng-dev",
    ),
    (
        &["libusb-1.0"],
        "--enable-libusb",
        "libusb",
        "libusb-1.0-0-dev",
    ),
];
/// Linux audio drivers beside ALSA: the library, QEMU's name, the apt package.
const AUDIO: [(&str, &str, &str); 2] = [
    ("libpulse", "pa", "libpulse-dev"),
    ("libpipewire-0.3", "pipewire", "libpipewire-0.3-dev"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Packages,
    Stable,
    Radeon,
}

impl Method {
    pub fn parse(s: &str) -> Option<Method> {
        match s {
            "packages" => Some(Method::Packages),
            "stable" => Some(Method::Stable),
            "radeon" => Some(Method::Radeon),
            _ => None,
        }
    }
}

pub struct Options {
    pub method: Option<Method>,
    pub local: Option<bool>,
    pub yes: bool,
    pub replace: bool,
}

/// Show a command, then run it; a failure ends the installation.
fn step(command: &mut Command) -> Result<()> {
    let words: Vec<String> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|w| ui::shell_word(&w.to_string_lossy()))
        .collect();
    ui::plain(&format!("+ {}", words.join(" ")));
    let status = proc::run(command)?;
    if !status.success() {
        return Err(Fail::new(format!(
            "This command failed: {}\nThe messages above say why. Fix that, then run install again.",
            words.join(" ")
        )));
    }
    Ok(())
}

fn words(list: &str) -> std::str::SplitWhitespace<'_> {
    list.split_whitespace()
}

fn brew(packages: &str) -> Result<()> {
    // Nothing is read from the terminal, so no answer is taken for another.
    step(
        Command::new("brew")
            .arg("install")
            .args(words(packages))
            .stdin(Stdio::null()),
    )
}

fn apt(packages: &str) -> Result<()> {
    step(
        Command::new("sudo")
            .args(["apt-get", "install", "-y"])
            .args(words(packages)),
    )
}

/// The tools every installation needs, and QEMU itself for `packages`.
fn install_packages(host: &Host, o: &Options, method: Method) -> Result<()> {
    if host.macos {
        if which("brew").is_none() {
            crate::fail!(
                "Homebrew is not installed. Install it first:\n  /bin/bash -c \"$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)\""
            );
        }
        brew("hfsutils")?;
        if method == Method::Packages {
            brew("qemu")?;
        }
        return Ok(());
    }
    if which("apt-get").is_none() {
        let (major, minor) = qemu::MIN_VERSION;
        crate::fail!("install knows Homebrew and apt. On this system, install QEMU {major}.{minor} or later, curl and lsof yourself (hfsutils too, where there is a package).");
    }
    proc::require_sudo()?;
    let tools = "curl lsof";
    let mut named = format!("{tools} hfsutils");
    if method == Method::Packages {
        named = format!("{named} {QEMU_APT}");
    } else {
        named = format!("{named} {APT_BUILD} {}", optional_packages(false));
    }
    ui::info(&format!(
        "The next commands need your password (sudo). They install, with apt: {named}"
    ));
    ui::require_yes("Run them?", true, o.yes, "Nothing installed.")?;
    step(Command::new("sudo").args(["apt-get", "update"]))?;
    apt(tools)?;
    if method == Method::Packages {
        apt(QEMU_APT)?;
    }
    // Apart and last: Debian 13 has no such package, and all else works.
    if apt("hfsutils").is_err() {
        proc::check_interrupt()?;
        ui::info(
            "hfsutils was not installed, so the shared disk is mounted with sudo, which carries no resource forks.",
        );
    }
    Ok(())
}

/// The packages of the features, for brew or for apt.
fn optional_packages(macos: bool) -> String {
    let mut packages: Vec<&str> = FEATURES
        .iter()
        .map(|&(_, _, brew, apt)| if macos { brew } else { apt })
        .collect();
    if !macos {
        packages.extend(AUDIO.iter().map(|a| a.2));
    }
    packages.retain(|p| !p.is_empty());
    packages.join(" ")
}

fn build_dependencies(host: &Host) -> Result<()> {
    let optional = |result: Result<()>| {
        if let Err(e) = result {
            proc::check_interrupt()?;
            // Not an error: the build and the installation can still succeed.
            ui::info(&format!("Some optional packages could not be installed; the build goes on without those features. {}", e.message));
        }
        Ok::<(), Fail>(())
    };
    if host.macos {
        brew(MAC_BUILD)?;
        optional(brew(&optional_packages(true)))
    } else {
        apt(APT_BUILD)?;
        optional(apt(&optional_packages(false)))
    }
}

fn head_of(dir: &str) -> String {
    capture("git", ["-C", dir, "rev-parse", "HEAD"])
        .filter(crate::proc::Output::ok)
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default()
}

fn git(args: &[&str]) -> Result<()> {
    step(Command::new("git").args(args))
}

/// Put the source in qemu-source/ and return its commit. It is fetched into a
/// folder of this run's own and renamed when complete, so a fetch that fails or
/// is interrupted leaves nothing in the way of the next one.
fn fetch_source(o: &Options, method: Method) -> Result<String> {
    let there = fs::symlink_metadata(SOURCE).ok();
    if there
        .as_ref()
        .is_some_and(|m| !m.is_dir() && !m.is_symlink())
    {
        crate::fail!("qemu-source is not a folder. Move it away, then retry.");
    }
    let earlier = there.is_some();
    if earlier {
        ui::info("qemu-source/ is from an earlier build. It will be deleted, with any changes made in it.");
        // --yes never answers this one.
        if !(o.replace || confirm("Delete it and download again?", false, false)) {
            crate::fail!("Kept qemu-source/. Move it away, or pass --replace to replace it.");
        }
    }
    let _guard = proc::interruptible();
    let temp = Temp::folder(Path::new("."))?;
    let head = clone_source(method, &temp.path.to_string_lossy())?;
    // The earlier one goes only now that its successor is here, and not once
    // Ctrl-C was pressed.
    proc::check_interrupt()?;
    if earlier {
        fs::remove_dir_all(SOURCE).context(|| "Could not delete qemu-source/".into())?;
    }
    fs::rename(&temp.path, SOURCE).context(|| "Could not put qemu-source/ in place".into())?;
    Ok(head)
}

/// An empty variable asks for nothing.
fn set_in_environment(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Clone into the empty folder `into` and check what arrived.
fn clone_source(method: Method, into: &str) -> Result<String> {
    let clone =
        |branch: &str, repo: &str| git(&["clone", "--depth", "1", "--branch", branch, repo, into]);
    let expected = if method == Method::Radeon {
        if let Some(branch) = set_in_environment("RADEON_QEMU_BRANCH") {
            clone(&branch, RADEON_REPO)?;
            None
        } else {
            git(&["init", "-q", into])?;
            git(&["-C", into, "remote", "add", "origin", RADEON_REPO])?;
            git(&["-C", into, "fetch", "--depth", "1", "origin", RADEON_COMMIT])?;
            git(&["-C", into, "checkout", "-q", "FETCH_HEAD"])?;
            Some(RADEON_COMMIT)
        }
    } else {
        let chosen = set_in_environment("QEMU_STABLE_TAG");
        let tag = chosen.as_deref().unwrap_or(STABLE_TAG);
        clone(tag, STABLE_REPO)?;
        chosen.is_none().then_some(STABLE_COMMIT)
    };
    let head = head_of(into);
    if let Some(expected) = expected {
        if head != expected {
            crate::fail!("QEMU source is at commit '{head}', not {expected}. The tag moved; nothing was built.");
        }
    }
    Ok(head)
}

fn has_library(names: &[&str]) -> bool {
    names
        .iter()
        .any(|n| capture("pkg-config", ["--exists", n]).is_some_and(|o| o.ok()))
}

/// The configure line. Each feature is asked for only when its library is there.
pub fn configure_args(prefix: &str, macos: bool, has: &dyn Fn(&[&str]) -> bool) -> Vec<String> {
    let mut args: Vec<String> = vec![
        format!("--prefix={prefix}"),
        "--target-list=m68k-softmmu,ppc-softmmu".into(),
        "--disable-docs".into(),
        "--disable-guest-agent".into(),
    ];
    args.push("--enable-slirp".into());
    args.push("--disable-nettle".into());
    if macos {
        args.push("--enable-cocoa".into());
    }
    // Linux asks for SDL whatever is found: without it there is no window.
    let wanted = FEATURES
        .iter()
        .filter(|(libs, flag, ..)| (!macos && *flag == "--enable-sdl") || has(libs));
    args.extend(wanted.map(|&(_, flag, ..)| flag.to_string()));
    let mut audio = if macos { "coreaudio" } else { "alsa" }.to_string();
    for (lib, driver, _) in AUDIO {
        if !macos && has(&[lib]) {
            audio = audio + "," + driver;
        }
    }
    args.push(format!("--audio-drv-list={audio}"));
    args
}

fn sha256(path: &Path) -> Result<String> {
    let p = path.to_string_lossy().into_owned();
    let out = capture("sha256sum", [p.as_str()])
        .or_else(|| capture("shasum", ["-a", "256", p.as_str()]))
        .filter(crate::proc::Output::ok);
    out.and_then(|o| o.stdout.split_whitespace().next().map(String::from))
        .ok_or_else(|| Fail::new(format!("Could not checksum {p}")))
}

/// UTC time as 2026-01-31T12:00:00Z.
fn now() -> String {
    capture("date", ["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default()
}

/// The build in `dir`, in words; None when there is none.
fn build_there(dir: &Path) -> Option<String> {
    let info = fs::read_to_string(dir.join("BUILD_INFO")).unwrap_or_default();
    let field = |name: &str| info.lines().find_map(|l| l.strip_prefix(name));
    if let (Some(commit), Some(built)) = (field("commit="), field("built=")) {
        return Some(format!("commit {commit}, built {built}"));
    }
    ["bin/qemu-system-m68k", "bin/qemu-system-ppc"]
        .iter()
        .any(|bin| files::occupied(&dir.join(bin)))
        .then(|| "which commit is not recorded".into())
}

/// Said, and agreed to, before a build goes over another.
fn replace_build(host: &Host, o: &Options) -> Result<()> {
    let Some(there) = build_there(&host.qemu_install_dir) else {
        return Ok(());
    };
    let dir = std::path::absolute(&host.qemu_install_dir).unwrap_or_default();
    ui::info(&format!(
        "{} holds a build already ({there}). This build replaces it.",
        dir.display()
    ));
    let agreed = o.replace || confirm("Replace it?", false, false);
    proc::check_interrupt()?;
    if agreed {
        Ok(())
    } else {
        Err(Fail::new(
            "Kept the build that is there. Pass --replace to replace it.",
        ))
    }
}

fn build(host: &Host, o: &Options, method: Method, local: bool) -> Result<()> {
    ui::info("A source build takes 20-40 minutes and needs a few GB of disk.");
    if !local {
        ui::info("Its last step, into /usr/local, needs your password (sudo).");
    }
    if local {
        replace_build(host, o)?;
    }
    ui::require_yes("Start it?", true, o.yes, "Nothing installed.")?;
    install_packages(host, o, method)?;
    build_dependencies(host)?;
    let commit = fetch_source(o, method)?;
    let prefix = if local {
        std::path::absolute(&host.qemu_install_dir)
            .context(|| "Cannot resolve the install folder".into())?
            .to_string_lossy()
            .into_owned()
    } else {
        "/usr/local".into()
    };
    let path = std::env::var("PATH").unwrap_or_default();
    // Homebrew's binutils break the build on macOS: Apple's come first.
    let path = if host.macos {
        format!("{}:{path}", host.system_bin.display())
    } else {
        path
    };
    step(
        Command::new("./configure")
            .env("PATH", &path)
            .args(configure_args(&prefix, host.macos, &has_library))
            .current_dir(SOURCE),
    )?;
    let jobs = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    make(&[&format!("-j{jobs}")], &path)?;
    if !local {
        return step(
            Command::new("sudo")
                .arg("env")
                .arg(format!("PATH={path}"))
                .args(["make", "install"])
                .current_dir(SOURCE),
        );
    }
    make(&["install"], &path)?;
    record_build(host, &commit)
}

fn make(args: &[&str], path: &str) -> Result<()> {
    step(
        Command::new("make")
            .args(args)
            .env("PATH", path)
            .current_dir(SOURCE),
    )
}

/// What was built, beside the build, so that it can be told later.
fn record_build(host: &Host, commit: &str) -> Result<()> {
    if commit.is_empty() {
        crate::fail!("Cannot tell which commit was built, so BUILD_INFO was not written");
    }
    let sum = sha256(&host.qemu_install_dir.join("bin/qemu-system-ppc"))?;
    let info = format!("commit={commit}\nsha256={sum}\nbuilt={}\n", now());
    let path = host.qemu_install_dir.join("BUILD_INFO");
    fs::write(&path, info).context(|| "Could not write BUILD_INFO".into())?;
    ui::success(&format!(
        "Built commit {commit}, recorded in {}",
        path.display()
    ));
    Ok(())
}

/// What the finished installation has, and whether QemuMac can use it.
fn verify(host: &Host, method: Method, local: bool) -> Result<()> {
    // Judged is what `run` will use: a build in qemu-install/ comes before
    // the installed QEMU, whichever was just installed.
    let bin = |name: &str| {
        if local {
            host.qemu_install_dir
                .join("bin")
                .join(name)
                .to_string_lossy()
                .into_owned()
        } else {
            run::local_or_path(host, name).unwrap_or_else(|| name.to_string())
        }
    };
    let mut complete = true;
    let mut tools = vec![
        bin("qemu-system-m68k"),
        bin("qemu-system-ppc"),
        bin("qemu-img"),
        "curl".into(),
    ];
    if !host.macos {
        tools.push("lsof".into());
    }
    for tool in &tools {
        match crate::proc::which_admin(tool) {
            Some(_) => ui::success(&format!("Found {tool}")),
            None => {
                complete = false;
                ui::error(&format!("Missing {tool}"));
            }
        }
    }
    complete &= verify_qemu(
        host.macos,
        [
            &bin("qemu-system-m68k"),
            &bin("qemu-system-ppc"),
            &bin("qemu-img"),
        ],
        method,
    );
    if !complete {
        let shadow = run::set_aside(host, &bin("qemu-system-ppc"));
        if !local && !shadow.is_empty() {
            ui::error(shadow.trim_start());
        }
        crate::fail!("Installation is incomplete - see the errors above");
    }
    Ok(())
}

/// Whether the QEMU that is there is one QemuMac can use.
fn verify_qemu(macos: bool, [m68k, ppc, img]: [&str; 3], method: Method) -> bool {
    let mut complete = true;
    if let Version::Broken(why) = run::qemu_version(img) {
        complete = false;
        ui::error(&format!("'{img}' does not run: {why}"));
    }
    for bin in [m68k, ppc] {
        match run::qemu_version(bin) {
            Version::Broken(why) => {
                complete = false;
                ui::error(&format!("'{bin}' does not run: {why}"));
            }
            Version::Unreadable => {
                ui::info(&format!("Could not read the QEMU version from '{bin}'"));
            }
            Version::TooOld(v) => {
                complete = false;
                ui::error(&format!(
                    "{}: 'run' will refuse to launch with it",
                    qemu::too_old(&v)
                ));
            }
            Version::Fits(_) => {}
        }
    }
    if run::probe(
        m68k,
        &[
            "-M",
            "q800",
            "-g",
            "800x600x24",
            "-display",
            "none",
            "-bios",
            "/nonexistent",
        ],
    )
    .contains("unknown display mode")
    {
        complete = false;
        ui::error("This QEMU does not know the display modes QemuMac uses");
    }
    let no_window = |bin| qemu::lacks_window(&run::probe(bin, &["-display", "help"]), macos);
    if [m68k, ppc].into_iter().any(no_window) {
        complete = false;
        ui::error(&format!(
            "This QEMU cannot open a window: it has no {} display",
            qemu::window_display(macos)
        ));
    }
    if method == Method::Radeon {
        if qemu::has_radeon(&run::probe(ppc, &["-device", "help"])) {
            ui::success(&format!("Found the {} device", qemu::RADEON_DEVICE));
        } else {
            complete = false;
            ui::error(&format!(
                "The build does not have the {} device",
                qemu::RADEON_DEVICE
            ));
        }
    }
    complete
}

fn choose(host: &Host, o: &Options) -> Result<(Method, bool)> {
    let mut methods = vec![
        "Package manager - fast, uses the version your OS ships".to_string(),
        format!("Build from source - QEMU {STABLE_TAG}, takes 20-40 minutes"),
    ];
    if host.macos {
        methods.push("Build from source with the ATI Radeon 9700 - adds Mac OS X 3D and G4 sound, takes 20-40 minutes".into());
    }
    let places = [
        "Local - in ./qemu-install/".to_string(),
        "Global - system-wide in /usr/local".to_string(),
    ];
    loop {
        let method = match o.method {
            Some(m) => m,
            None => match ui::menu(
                "How should QEMU be installed?",
                &methods,
                false,
                "pass --method packages, stable or radeon",
            )? {
                Choice::Item(0) => Method::Packages,
                Choice::Item(1) => Method::Stable,
                Choice::Item(_) => Method::Radeon,
                Choice::Back => continue,
            },
        };
        if method == Method::Radeon && !host.macos {
            crate::fail!("The Radeon build is for macOS");
        }
        if method == Method::Packages {
            return Ok((method, false));
        }
        let local = match o.local {
            Some(local) => local,
            None => match ui::menu(
                "Where should it go?",
                &places,
                o.method.is_none(),
                "pass --location local or --location global",
            )? {
                Choice::Item(i) => i == 0,
                Choice::Back => continue,
            },
        };
        return Ok((method, local));
    }
}

/// One build at a time: a second would delete the first one's source, and write
/// over what it builds. Held until the build has been looked at.
fn lock_build_folders(host: &Host, local: bool) -> Result<Vec<DiskLock>> {
    let mut folders = vec![PathBuf::from(SOURCE)];
    if local {
        // Without a "/" at the end, the lock file is beside the folder.
        folders.push(host.qemu_install_dir.components().collect());
    }
    let lock = |folder: &PathBuf| {
        DiskLock::take(folder).map_err(|r| match r {
            Refused::Held(who) => Fail::new(format!(
                "Another install is using {}/. {who} Wait for it to end, then retry.",
                folder.display()
            )),
            Refused::Unusable(why) => Fail::new(why),
        })
    };
    folders.iter().map(lock).collect()
}

pub fn install(host: &Host, o: &Options) -> Result<()> {
    let (method, local) = choose(host, o)?;
    let _locks;
    if method == Method::Packages {
        if o.local.is_some() || o.replace {
            crate::fail!("--location and --replace go with a source build, not with packages");
        }
        install_packages(host, o, method)?;
    } else {
        _locks = lock_build_folders(host, local)?;
        build(host, o, method, local)?;
    }
    verify(host, method, local)?;
    ui::header("Installation Complete");
    ui::info(&format!("Next: {} run", ui::me()));
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/install.rs"]
mod tests;
