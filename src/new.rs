//! Creating a VM: its folder and config. No disk is made until it first runs.

use crate::config::{self, Arch, Card, NewVm};
use crate::db::Database;
use crate::fail::{Context, Result};
use crate::files::{self, Temp};
use crate::host::Host;
use crate::ui::{self, Choice};
use std::fs;
use std::path::Path;

#[derive(Default)]
pub struct Options {
    pub name: String,
    pub arch: Option<String>,
    pub installer: Option<String>,
    pub gpu: Option<String>,
    pub description: Option<String>,
}

const NO_INSTALLER: &str = "None (manual setup)";

fn check_name(name: &str) -> Result<()> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._ -".contains(c);
    // "run" takes a name ending in .conf for a config file.
    let like_a_file = Path::new(name).extension().is_some_and(|e| e == "conf");
    if name.is_empty() || like_a_file || name.starts_with(['-', '.']) || !name.chars().all(allowed)
    {
        crate::fail!("A VM name may use letters, digits, spaces and . _ - (not starting with - or ., nor ending in .conf): '{name}'");
    }
    Ok(())
}

struct Answers {
    arch: Arch,
    installer: Option<String>,
    card: Card,
}

/// Everything from the options; with --arch nothing is asked.
fn from_options(db: &Database, o: &Options, arch: &str) -> Result<Answers> {
    let Some(arch) = Arch::parse(arch) else {
        crate::fail!("--arch must be m68k or ppc");
    };
    let card = match o.gpu.as_deref().map(Card::parse) {
        None => Card::Std,
        Some(Some(_)) if arch != Arch::Ppc => crate::fail!("--gpu needs --arch ppc"),
        Some(Some(card)) => card,
        Some(None) => crate::fail!(
            "--gpu must be {} or {}",
            Card::Std.name(),
            Card::Radeon.name()
        ),
    };
    let installer = match o.installer.as_deref() {
        None | Some("none") => None,
        Some(key) if db.installers(arch).iter().any(|i| i.key == key) => Some(key.to_string()),
        Some(key) => crate::fail!(
            "No {} installer called '{key}' in the software database (see '{} list software')",
            arch.name(),
            ui::me()
        ),
    };
    Ok(Answers {
        arch,
        installer,
        card,
    })
}

/// The menus, each with a way back to the one before.
fn from_menus(db: &Database, name: &str, macos: bool) -> Result<Answers> {
    let archs = [
        "m68k (Macintosh Quadra)".to_string(),
        "ppc (PowerMac G4)".to_string(),
    ];
    'arch: loop {
        let prompt = format!("Choose an architecture for '{name}':");
        let Choice::Item(a) = ui::menu(&prompt, &archs, false, "pass --arch m68k or --arch ppc")?
        else {
            continue;
        };
        let arch = if a == 0 { Arch::M68k } else { Arch::Ppc };
        let installers = db.installers(arch);
        let mut names = vec![NO_INSTALLER.to_string()];
        names.extend(installers.iter().map(|i| i.name.clone()));
        loop {
            ui::header("Select Default Installer (Optional)");
            ui::info("An installer chosen here is downloaded and used on the first run.");
            let Choice::Item(i) = ui::menu(
                "Choose a default installer:",
                &names,
                true,
                "pass --installer KEY",
            )?
            else {
                continue 'arch;
            };
            let installer = (i > 0).then(|| installers[i - 1].key.clone());
            // The Radeon build is made and tested on macOS only; --gpu still sets it.
            if arch != Arch::Ppc || !macos {
                return Ok(Answers {
                    arch,
                    installer,
                    card: Card::Std,
                });
            }
            let cards = [
                "Standard VGA (every Mac OS)".to_string(),
                "ATI Radeon 9700 (Mac OS X 3D; needs the Radeon QEMU build)".to_string(),
            ];
            if let Choice::Item(g) =
                ui::menu("Choose a display card:", &cards, true, "pass --gpu std")?
            {
                return Ok(Answers {
                    arch,
                    installer,
                    card: if g == 1 { Card::Radeon } else { Card::Std },
                });
            }
        }
    }
}

/// What was asked for on the command line can be done.
fn check_request(options: &Options, dir: &str) -> Result<()> {
    let name = options.name.as_str();
    check_name(name)?;
    if files::occupied(Path::new(dir)) {
        crate::fail!("VM '{name}' already exists ({dir}). Choose another name.");
    }
    let lines = |d: &str| d.contains(['\n', '\r']);
    if options.description.as_deref().is_some_and(lines) {
        crate::fail!("--description must be one line");
    }
    if options.arch.is_none() && (options.installer.is_some() || options.gpu.is_some()) {
        crate::fail!("--installer and --gpu need --arch");
    }
    Ok(())
}

/// The VM's folder and config, neither of which is there yet.
fn write_config(dir: &str, name: &str, text: &str) -> Result<String> {
    files::ensure_directory(Path::new(dir))?;
    let conf = format!("{dir}/{name}.conf");
    write_whole(&conf, text)
        .inspect_err(|_| {
            // Only the folder made just now, and only if it is empty.
            let _ = fs::remove_dir(dir);
        })
        .context(|| "Nothing was created".into())?;
    Ok(conf)
}

/// The whole file under its name, or nothing: a full disk must not leave the
/// start of a config, which would pass for a VM.
fn write_whole(path: &str, text: &str) -> Result<()> {
    let path = Path::new(path);
    let temp = Temp::file(files::parent(path))?;
    fs::write(&temp.path, text).context(|| format!("Could not write {}", path.display()))?;
    files::place_new(&temp.path, path)
}

pub fn new(host: &Host, options: Options) -> Result<()> {
    let name = options.name.as_str();
    let dir = format!("vms/{name}");
    check_request(&options, &dir)?;
    // A broken custom list is reported before any question.
    let db = crate::catalog::database()?;
    let answers = match &options.arch {
        Some(arch) => from_options(&db, &options, arch)?,
        None => from_menus(&db, name, host.macos)?,
    };
    let description = match options.description {
        Some(d) => d,
        None if options.arch.is_some() => name.to_string(),
        None => ui::ask_text("Description", name)?,
    };
    let text = config::write(&NewVm {
        name,
        arch: answers.arch,
        card: answers.card,
        installer: answers.installer.as_deref(),
        description: &description,
        mac_tail: files::random_bytes()?,
    });
    let conf = write_config(&dir, name, &text)?;
    ui::success(&format!("VM configuration created: {conf}"));
    let run = format!("{} run {}", ui::me(), ui::shell_word(name));
    if answers.installer.is_some() {
        ui::info(&format!("Start it with: {run}"));
    } else {
        // A new hard disk is empty: without a CD there is nothing to start.
        ui::info(&format!(
            "Start it with your CD image in place of CD.iso: {run} --iso CD.iso --boot-from-cd"
        ));
    }
    Ok(())
}
