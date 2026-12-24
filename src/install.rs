//! Installing QEMU and the few tools QemuMac uses, on macOS (Homebrew) and
//! Ubuntu/Debian (apt). Every command is shown before it runs.

use crate::fail::{Context, Fail, Result};
use crate::files::{self, Temp};
use crate::host::Host;
use crate::proc::{self, capture, which};
use crate::qemu::{self, Version};
use crate::ui::{self, Choice};
use crate::{run, ui::confirm};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

const STABLE_REPO: &str = "https://gitlab.com/qemu-project/qemu.git";
const STABLE_TAG: &str = "v11.2.0";
/// What STABLE_TAG named when it was tested; a moved tag is refused.
const STABLE_COMMIT: &str = "88504569ca0b866453260fbc01f7990bbbf40b47";
// The radeon-9700 branch of matthewdeaves/qemu: QEMU 11.2 with the Radeon 9700
// and Screamer sound. Pinned: what was tested is in docs/QEMU-BUILDS.md.
const RADEON_REPO: &str = "https://github.com/matthewdeaves/qemu.git";
const RADEON_COMMIT: &str = "623dde310df5666b3673222b0f1710b44ed8e2ba";
const SOURCE: &str = "qemu-source";

const MAC_BUILD: &str = "libffi gettext glib pkg-config pixman ninja meson";
const MAC_OPTIONAL: &str = "sdl2 sdl2_image libusb gnutls libssh libslirp jpeg libpng";
const APT_BUILD: &str = "git build-essential python3 python3-venv python3-dev ninja-build meson \
     pkg-config libglib2.0-dev libfdt-dev libpixman-1-dev zlib1g-dev";
const APT_OPTIONAL: &str = "libsdl2-dev libsdl2-image-dev libgtk-3-dev libncurses-dev \
     libusb-1.0-0-dev libusbredirhost-dev libusbredirparser-dev libpulse-dev libasound2-dev \
     libpipewire-0.3-dev libslirp-dev libgnutls28-dev nettle-dev libssh-dev libjpeg-dev libpng-dev";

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
        crate::fail!("install knows Homebrew and apt. On this system, install QEMU {major}.{minor} or later, curl and lsof yourself.");
    }
    ui::info("The next commands need your password (sudo).");
    ui::require_yes("Run them?", true, o.yes, "Nothing installed.")?;
    step(Command::new("sudo").args(["apt-get", "update"]))?;
    apt("curl lsof")?;
    if method == Method::Packages {
        apt("qemu-system-misc qemu-system-ppc qemu-utils")?;
    }
    Ok(())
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
        optional(brew(MAC_OPTIONAL))
    } else {
        apt(APT_BUILD)?;
        optional(apt(APT_OPTIONAL))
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
    let earlier = files::occupied(Path::new(SOURCE));
    if earlier {
        ui::info("qemu-source/ is from an earlier build. It will be deleted, with any changes made in it.");
        // --yes answers questions, but never deletes.
        if !(o.replace || (!o.yes && confirm("Delete it and download again?", false, false))) {
            crate::fail!("Kept qemu-source/. Move it away, or pass --replace to replace it.");
        }
    }
    let _guard = proc::interruptible();
    let temp = Temp::folder(Path::new("."))?;
    let head = clone_source(method, &temp.path.to_string_lossy())?;
    // The earlier one goes only now that its successor is here.
    if earlier {
        fs::remove_dir_all(SOURCE).context(|| "Could not delete qemu-source/".into())?;
    }
    fs::rename(&temp.path, SOURCE).context(|| "Could not put qemu-source/ in place".into())?;
    Ok(head)
}

/// Clone into the empty folder `into` and check what arrived.
fn clone_source(method: Method, into: &str) -> Result<String> {
    let clone =
        |branch: &str, repo: &str| git(&["clone", "--depth", "1", "--branch", branch, repo, into]);
    let expected = if method == Method::Radeon {
        if let Ok(branch) = std::env::var("RADEON_QEMU_BRANCH") {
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
        let chosen = std::env::var("QEMU_STABLE_TAG")
            .ok()
            .filter(|t| !t.is_empty());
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
    let mut add = |a: &str| args.push(a.into());
    if macos {
        add("--enable-cocoa");
    }
    for (libs, flag) in [
        (&["sdl2"][..], "--enable-sdl"),
        (&["SDL2_image"], "--enable-sdl-image"),
        (&["gtk+-3.0"], "--enable-gtk"),
        (&["ncursesw", "ncurses"], "--enable-curses"),
    ] {
        if has(libs) {
            add(flag);
        }
    }
    let mut audio = if macos { "coreaudio" } else { "alsa" }.to_string();
    if !macos {
        if has(&["libpulse"]) {
            audio += ",pa";
        }
        if has(&["libpipewire-0.3"]) {
            audio += ",pipewire";
        }
    }
    add(&format!("--audio-drv-list={audio}"));
    add("--enable-slirp");
    add("--disable-nettle");
    for (libs, flag) in [
        (&["gnutls"][..], "--enable-gnutls"),
        (&["libpng", "libpng16"], "--enable-png"),
        (&["libusb-1.0"], "--enable-libusb"),
        (&["libusbredirparser-0.5"], "--enable-usb-redir"),
        (&["libssh"], "--enable-libssh"),
    ] {
        if has(libs) {
            add(flag);
        }
    }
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

fn build(host: &Host, o: &Options, method: Method, local: bool) -> Result<()> {
    ui::info("A source build takes 20-40 minutes and needs a few GB of disk.");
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
    fs::write(host.qemu_install_dir.join("BUILD_INFO"), info)
        .context(|| "Could not write BUILD_INFO".into())
}

/// What the finished installation has, and whether QemuMac can use it.
fn verify(host: &Host, method: Method, local: bool) -> Result<()> {
    let bin = |name: &str| {
        if local {
            host.qemu_install_dir
                .join("bin")
                .join(name)
                .to_string_lossy()
                .into_owned()
        } else {
            name.to_string()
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
        match which(tool) {
            Some(_) => ui::success(&format!("Found {tool}")),
            None => {
                complete = false;
                ui::error(&format!("Missing {tool}"));
            }
        }
    }
    complete &= verify_qemu(&bin("qemu-system-m68k"), &bin("qemu-system-ppc"), method);
    if !complete {
        crate::fail!("Installation is incomplete - see the errors above");
    }
    Ok(())
}

/// Whether the QEMU that is there is one QemuMac can use.
fn verify_qemu(m68k: &str, ppc: &str, method: Method) -> bool {
    let probe = |b: &str, a: &[&str]| capture(b, a).map(|o| o.all()).unwrap_or_default();
    let mut complete = true;
    match run::qemu_version(ppc) {
        Version::Unreadable => ui::info(&format!("Could not read the QEMU version from '{ppc}'")),
        Version::TooOld(v) => {
            complete = false;
            ui::error(&format!(
                "{}: 'run' will refuse to launch with it",
                qemu::too_old(&v)
            ));
        }
        Version::Fits(_) => {}
    }
    if probe(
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
    if method == Method::Radeon {
        if qemu::has_radeon(&probe(ppc, &["-device", "help"])) {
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
            None => match ui::menu("How should QEMU be installed?", &methods, false)? {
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
            None => match ui::menu("Where should it go?", &places, o.method.is_none())? {
                Choice::Item(i) => i == 0,
                Choice::Back => continue,
            },
        };
        return Ok((method, local));
    }
}

pub fn install(host: &Host, o: &Options) -> Result<()> {
    let (method, local) = choose(host, o)?;
    if method == Method::Packages {
        if o.local.is_some() || o.replace {
            crate::fail!("--location and --replace go with a source build, not with packages");
        }
        install_packages(host, o, method)?;
    } else {
        build(host, o, method, local)?;
    }
    verify(host, method, local)?;
    ui::header("Installation Complete");
    ui::info(&format!("Next: {} run", ui::me()));
    Ok(())
}
