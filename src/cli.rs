//! The command line. Parsing is pure; `list` is here because it is only output.

use crate::fail::{Fail, Result};
use crate::host::mount_point;
use crate::{download, install, new, run};
use std::io::Write;

pub const USAGE: &str = "\
QemuMac: run classic Macs in QEMU.

Usage: qemumac [command]

With no command, menus choose a VM and start it.

  run [NAME]          start a VM
  new NAME            create a VM
  list [software]     the VMs, or what can be downloaded
  download [KEY]      download an operating system, game, utility or the ROM
  shared <what>       the shared disk: list, put FILE, get NAME, mount, release
  install             install QEMU and the tools QemuMac needs
  doctor              check this computer and the QemuMac folder

  qemumac <command> --help   the options of a command
  qemumac --version

-y, --yes answers yes to every question. It never replaces or deletes a file:
that takes --replace.
";

const RUN: &str = "\
Usage: qemumac run [NAME|CONFIG] [options]

Start a VM by its name or its config file. Without one, menus ask.

  -c, --config <name|file>  the same as giving NAME
  -i, --iso <file>          a CD or disk image to attach
      --boot-from-cd        boot from it, not from the hard disk
  -y, --yes                 do not ask before downloading
";

const NEW: &str = "\
Usage: qemumac new NAME [options]

Create a VM. With --arch nothing is asked.

      --arch <m68k|ppc>       Macintosh Quadra or PowerMac G4
      --installer <key|none>  default installer (see 'qemumac list software')
      --gpu <std|radeon9700>  display card (ppc)
      --description <text>    text shown in the VM menu
";

const LIST: &str = "\
Usage: qemumac list [vms|software]

vms (the default): name, architecture and description of every VM.
software: key, category and name of everything that can be downloaded.
";

const DOWNLOAD: &str = "\
Usage: qemumac download [KEY] [options]

Without KEY, menus ask. 'qemumac list software' shows the keys.

  -y, --yes          do not ask before downloading
      --replace      replace a different file of the same name on the shared disk
      --disk <file>  the shared disk to use
";

const SHARED: &str = concat!(
    "\
Usage: qemumac shared <list|put FILE|get NAME|mount|release> [options]

  list        the files on the shared disk
  put FILE    copy a file of yours onto it
  get NAME    copy a file from it into the current folder
  mount       mount it (Linux) or open it with hfsutils (macOS)
  release     unmount or close it

      --disk <file>  another shared disk (also: SHARED_DISK, as in a config)
      --replace      with put: replace a different file of the same name
  -y, --yes          answer yes to questions (never replaces a file)

It is refused while a VM has the disk open. A name that starts with '-' goes
after '--'. Linux mounts it at ",
    mount_point!(),
    " (QEMUMAC_MOUNT_POINT).
"
);

const INSTALL: &str = "\
Usage: qemumac install [options]

Install QEMU and the tools QemuMac needs, on macOS or Ubuntu/Debian. Each
command is shown before it runs, and sudo is asked about first.

  --method <packages|stable|radeon>
             packages: QEMU from Homebrew or apt
             stable:   build a QEMU release from source
             radeon:   build with the ATI Radeon 9700 (macOS)
  --location <local|global>
             where a source build goes: qemu-install/ or /usr/local
  -y, --yes  answer yes to questions (never deletes qemu-source/)
  --replace  delete an earlier qemu-source/ and download again
";

const DOCTOR: &str = "\
Usage: qemumac doctor

Say what is there and what is missing. Nothing is changed.
";

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Listing {
    Vms,
    Software,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    List,
    Put(String),
    Get(String),
    Mount,
    Release,
}

pub struct SharedOptions {
    pub action: Action,
    pub disk: Option<String>,
    pub replace: bool,
    pub yes: bool,
}

pub enum Command {
    Help(String),
    Run(run::Options),
    New(new::Options),
    List(Listing),
    Download(download::Options),
    Shared(SharedOptions),
    Install(install::Options),
    Doctor,
}

/// The options and words after a command.
#[derive(Default)]
struct Args {
    words: Vec<String>,
    values: Vec<(&'static str, String)>,
    flags: Vec<&'static str>,
}

impl Args {
    /// `flags` and `valued` are (short, long) pairs; short may be "".
    fn read(
        rest: &[String],
        flags: &[(&str, &'static str)],
        valued: &[(&str, &'static str)],
    ) -> Result<Args> {
        let mut out = Args::default();
        let mut i = 0;
        while i < rest.len() {
            let arg = rest[i].as_str();
            i += 1;
            // Everything after "--" is a word, such as a file called "-x".
            if arg == "--" {
                out.words.extend_from_slice(&rest[i..]);
                break;
            }
            if !arg.starts_with('-') || arg == "-" {
                out.words.push(arg.into());
                continue;
            }
            let (name, attached) = match arg.split_once('=') {
                Some((n, v)) if arg.starts_with("--") => (n, Some(v.to_string())),
                _ => (arg, None),
            };
            let is = |p: &&(&str, &str)| name == p.1 || (!p.0.is_empty() && name == p.0);
            if let (Some(flag), None) = (flags.iter().find(is), &attached) {
                out.flags.push(flag.1);
            } else if let Some(option) = valued.iter().find(is) {
                let value = match attached {
                    Some(v) => v,
                    None => {
                        i += 1;
                        rest.get(i - 1).cloned().unwrap_or_default()
                    }
                };
                if value.is_empty() {
                    return Err(Fail::new(format!("{name} needs a value (see --help)")));
                }
                out.values.push((option.1, value));
            } else {
                return Err(Fail::new(format!("Unknown option: {arg} (see --help)")));
            }
        }
        Ok(out)
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }

    fn value(&self, name: &str) -> Option<String> {
        self.values
            .iter()
            .rev()
            .find(|v| v.0 == name)
            .map(|v| v.1.clone())
    }

    /// At most `n` words.
    fn at_most(&self, n: usize) -> Result<()> {
        match self.words.get(n) {
            Some(extra) => Err(Fail::new(format!("Unknown argument: {extra} (see --help)"))),
            None => Ok(()),
        }
    }
}

const YES: (&str, &str) = ("-y", "--yes");

fn parse_run(rest: &[String]) -> Result<Command> {
    let a = Args::read(
        rest,
        &[YES, ("", "--boot-from-cd")],
        &[("-c", "--config"), ("-i", "--iso")],
    )?;
    a.at_most(1)?;
    if a.value("--config").is_some() && !a.words.is_empty() {
        return Err(Fail::new("Name the VM once: NAME or --config (see --help)"));
    }
    Ok(Command::Run(run::Options {
        vm: a.value("--config").or_else(|| a.words.first().cloned()),
        iso: a.value("--iso"),
        boot_cd: a.flag("--boot-from-cd"),
        yes: a.flag("--yes"),
    }))
}

fn parse_new(rest: &[String]) -> Result<Command> {
    let valued = [
        ("", "--arch"),
        ("", "--installer"),
        ("", "--gpu"),
        ("", "--description"),
    ];
    let a = Args::read(rest, &[], &valued)?;
    a.at_most(1)?;
    let Some(name) = a.words.first().cloned() else {
        return Err(Fail::new("new needs a name: qemumac new NAME (see --help)"));
    };
    Ok(Command::New(new::Options {
        name,
        arch: a.value("--arch"),
        installer: a.value("--installer"),
        gpu: a.value("--gpu"),
        description: a.value("--description"),
    }))
}

fn parse_shared(rest: &[String]) -> Result<Command> {
    let a = Args::read(rest, &[YES, ("", "--replace")], &[("", "--disk")])?;
    let words: Vec<&str> = a.words.iter().map(String::as_str).collect();
    let action = match words.as_slice() {
        ["list"] => Action::List,
        ["mount"] => Action::Mount,
        ["release"] => Action::Release,
        ["put", file] => Action::Put((*file).into()),
        ["get", name] => Action::Get((*name).into()),
        _ => {
            return Err(Fail::new(
                "shared needs one of: list, put FILE, get NAME, mount, release (see --help)",
            ))
        }
    };
    // An option that would do nothing is refused, not passed over.
    if !matches!(action, Action::Put(_)) && (a.flag("--replace") || a.flag("--yes")) {
        return Err(Fail::new("--replace and --yes go with 'shared put' only"));
    }
    Ok(Command::Shared(SharedOptions {
        action,
        disk: a.value("--disk"),
        replace: a.flag("--replace"),
        yes: a.flag("--yes"),
    }))
}

fn parse_install(rest: &[String]) -> Result<Command> {
    let a = Args::read(
        rest,
        &[YES, ("", "--replace")],
        &[("", "--method"), ("", "--location")],
    )?;
    a.at_most(0)?;
    let method = match a.value("--method").as_deref() {
        None => None,
        Some(v) => Some(
            install::Method::parse(v)
                .ok_or_else(|| Fail::new("--method needs packages, stable or radeon"))?,
        ),
    };
    let local = match a.value("--location").as_deref() {
        None => None,
        Some("local") => Some(true),
        Some("global") => Some(false),
        Some(_) => return Err(Fail::new("--location needs local or global")),
    };
    Ok(Command::Install(install::Options {
        method,
        local,
        yes: a.flag("--yes"),
        replace: a.flag("--replace"),
    }))
}

fn help_for(command: &str) -> &'static str {
    match command {
        "run" => RUN,
        "new" => NEW,
        "list" => LIST,
        "download" => DOWNLOAD,
        "shared" => SHARED,
        "install" => INSTALL,
        "doctor" => DOCTOR,
        _ => USAGE,
    }
}

pub fn parse(args: &[String]) -> Result<Command> {
    let Some(first) = args.first() else {
        return Ok(Command::Run(run::Options::default()));
    };
    let rest = &args[1..];
    if args
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "-h" || a == "--help")
    {
        return Ok(Command::Help(help_for(first).into()));
    }
    match first.as_str() {
        "help" => Ok(Command::Help(
            help_for(rest.first().map_or("", String::as_str)).into(),
        )),
        "--version" => Ok(Command::Help(format!(
            "qemumac {}\n",
            env!("CARGO_PKG_VERSION")
        ))),
        "run" => parse_run(rest),
        // Only --yes, as with no command at all: the menus.
        "-y" | "--yes" if rest.is_empty() => Ok(Command::Run(run::Options {
            yes: true,
            ..Default::default()
        })),
        "new" => parse_new(rest),
        "list" => {
            let a = Args::read(rest, &[], &[])?;
            a.at_most(1)?;
            match a.words.first().map(String::as_str) {
                None | Some("vms") => Ok(Command::List(Listing::Vms)),
                Some("software") => Ok(Command::List(Listing::Software)),
                Some(other) => Err(Fail::new(format!(
                    "list takes vms or software, not '{other}'"
                ))),
            }
        }
        "download" => {
            let a = Args::read(rest, &[YES, ("", "--replace")], &[("", "--disk")])?;
            a.at_most(1)?;
            Ok(Command::Download(download::Options {
                key: a.words.first().cloned(),
                yes: a.flag("--yes"),
                replace: a.flag("--replace"),
                disk: a.value("--disk"),
            }))
        }
        "shared" => parse_shared(rest),
        "install" => parse_install(rest),
        "doctor" => {
            Args::read(rest, &[], &[])?.at_most(0)?;
            Ok(Command::Doctor)
        }
        other if other.starts_with('-') => {
            Err(Fail::new(format!("Unknown option: {other} (see --help)")))
        }
        other => Err(Fail::new(format!("Unknown command: {other} (see --help)"))),
    }
}

pub fn list(what: Listing) -> Result<()> {
    let mut out = std::io::stdout();
    let mut line = |text: String| {
        let _ = writeln!(out, "{text}");
    };
    match what {
        Listing::Software => {
            for item in crate::catalog::database()?.items() {
                line(format!("{}\t{}\t{}", item.key, item.category, item.name));
            }
        }
        Listing::Vms => {
            for (name, path) in run::vms() {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                match run::load_config(&path.to_string_lossy()) {
                    Ok(c) => line(format!(
                        "{name}\t{}\t{}",
                        c.arch.name(),
                        crate::config::description(&text)
                    )),
                    Err(e) => line(format!("{name}\t?\t{e}")),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/cli.rs"]
mod tests;
