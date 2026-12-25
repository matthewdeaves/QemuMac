//! The command line. Parsing is pure; `list` is here because it is only output.

use crate::fail::{Fail, Result};
use crate::host::mount_point;
use crate::{download, install, new, run};
use std::io::Write;

/// An option: `short` may be "", and so is `value` for one that takes none.
struct Opt {
    short: &'static str,
    long: &'static str,
    value: &'static str,
    help: &'static str,
}

const fn opt(
    short: &'static str,
    long: &'static str,
    value: &'static str,
    help: &'static str,
) -> Opt {
    Opt {
        short,
        long,
        value,
        help,
    }
}

/// A command: what it is called, what `--help` says, the options it takes and
/// how its words are read. The help and the parser both come from here.
struct Spec {
    name: &'static str,
    /// The words after the name, as help shows them.
    words: &'static str,
    summary: &'static str,
    about: &'static str,
    options: &'static [Opt],
    after: &'static str,
    build: fn(&Args) -> Result<Command>,
}

const COMMANDS: &[Spec] = &[
    Spec {
        name: "run",
        words: "[NAME]",
        summary: "start a VM",
        about: "Start a VM by its name or its config file. Without one, menus ask.\n",
        options: &[
            opt("-c", "--config", "<name|file>", "the same as giving NAME"),
            opt("-i", "--iso", "<file>", "a CD or disk image to attach"),
            opt(
                "",
                "--boot-from-cd",
                "",
                "boot from it, not from the hard disk",
            ),
            opt("-y", "--yes", "", "do not ask before downloading"),
        ],
        after: "",
        build: build_run,
    },
    Spec {
        name: "new",
        words: "NAME",
        summary: "create a VM",
        about: "Create a VM. With --arch nothing is asked.\n",
        options: &[
            opt(
                "",
                "--arch",
                "<m68k|ppc>",
                "Macintosh Quadra or PowerMac G4",
            ),
            opt(
                "",
                "--installer",
                "<key|none>",
                "default installer (see 'qemumac list software')",
            ),
            opt("", "--gpu", "<std|radeon9700>", "display card (ppc)"),
            opt("", "--description", "<text>", "text shown in the VM menu"),
        ],
        after: "",
        build: build_new,
    },
    Spec {
        name: "list",
        words: "[software]",
        summary: "the VMs, or what can be downloaded",
        about: "vms (the default): name, architecture and description of every VM.
software: key, category, name, Macs and the Mac OS needed, of everything that can be downloaded.
",
        options: &[],
        after: "",
        build: build_list,
    },
    Spec {
        name: "download",
        words: "[KEY]",
        summary: "download an operating system, game, utility or the ROM",
        about: "Without KEY, menus ask. 'qemumac list software' shows the keys.\n",
        options: &[
            opt("-y", "--yes", "", "do not ask before downloading"),
            opt(
                "",
                "--replace",
                "",
                "replace a different file of the same name on the shared disk",
            ),
            opt("", "--disk", "<file>", "the shared disk to use"),
        ],
        after: "",
        build: build_download,
    },
    Spec {
        name: "shared",
        words: "<what>",
        summary: "the shared disk: list, put FILE..., get NAME, mount, release",
        about: "  list        the files on the shared disk
  put FILE... copy files of yours onto it, one after another
  get NAME [FOLDER]
              copy a file from it into FOLDER, or the current folder
  mount       mount it (Linux) or open it with hfsutils (macOS)
  release     unmount or close it

list, put and get reach the files at the top of the disk, not those inside
folders: move those to the top inside a VM, or use mount.
",
        options: &[
            opt(
                "",
                "--disk",
                "<file>",
                "another shared disk (also: SHARED_DISK, as in a config)",
            ),
            opt(
                "",
                "--replace",
                "",
                "with put: replace a different file of the same name",
            ),
            opt(
                "-y",
                "--yes",
                "",
                "as elsewhere, never answers whether to replace: that is --replace",
            ),
        ],
        after: concat!(
            "\nIt is refused while a VM has the disk open. A name that starts with '-' goes
after '--'. Linux mounts it at ",
            mount_point!(),
            " (QEMUMAC_MOUNT_POINT).\n"
        ),
        build: build_shared,
    },
    Spec {
        name: "install",
        words: "",
        summary: "install QEMU and the tools QemuMac needs",
        about: "Install QEMU and the tools QemuMac needs, on macOS or Ubuntu/Debian. Each
command is shown before it runs, and sudo is asked about first.
",
        options: &[
            opt(
                "",
                "--method",
                "<packages|stable|radeon>",
                "packages: QEMU from Homebrew or apt
stable:   build a QEMU release from source
radeon:   build with the ATI Radeon 9700 (macOS)",
            ),
            opt(
                "",
                "--location",
                "<local|global>",
                "where a source build goes: qemu-install/ or /usr/local",
            ),
            opt(
                "-y",
                "--yes",
                "",
                "go ahead without asking; never answers whether to replace",
            ),
            opt(
                "",
                "--replace",
                "",
                "replace an earlier qemu-source/ and build in qemu-install/",
            ),
        ],
        after: "",
        build: build_install,
    },
    Spec {
        name: "doctor",
        words: "",
        summary: "check this computer and the QemuMac folder",
        about: "Say what is there and what is missing. Nothing is changed.\n",
        options: &[],
        after: "",
        build: build_doctor,
    },
];

fn spec(name: &str) -> Option<&'static Spec> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// What `qemumac --help` says.
pub fn usage() -> String {
    let mut out = String::from(
        "QemuMac: run classic Macs in QEMU.

Usage: qemumac [command]

With no command, menus choose a VM and start it.

",
    );
    for c in COMMANDS {
        let called = format!("{} {}", c.name, c.words);
        out += &format!("  {called:<20}{}\n", c.summary);
    }
    out + "
  qemumac <command> --help   the options of a command
  qemumac --version

-y, --yes goes ahead without asking: install, download, start. It never answers
whether to replace or delete something: that takes --replace (without it you are
still asked at a terminal). Without a terminal, CDs and other downloads of
hundreds of MB need --yes.
"
}

fn option_lines(options: &[Opt]) -> String {
    let named = |o: &Opt| format!("{} {}", o.long, o.value);
    // A long value does not push every description to the right.
    let width = options
        .iter()
        .map(|o| named(o).len())
        .filter(|n| *n <= 24)
        .max()
        .unwrap_or(0)
        + 2;
    let mut out = String::new();
    for o in options {
        let short = match o.short {
            "" => String::from("    "),
            short => format!("{short}, "),
        };
        let indent = " ".repeat(width + 6);
        let help = o.help.replace('\n', &format!("\n{indent}"));
        let long = named(o);
        if long.len() < width {
            out += &format!("  {short}{long:<width$}{help}\n");
        } else {
            out += &format!("  {short}{long}\n{indent}{help}\n");
        }
    }
    out
}

fn help_for(command: &str) -> String {
    let Some(c) = spec(command) else {
        return usage();
    };
    let called = format!("qemumac {} {}", c.name, c.words);
    let (flag, options) = match c.options {
        [] => ("", String::new()),
        some => (" [options]", format!("\n{}", option_lines(some))),
    };
    format!(
        "Usage: {}{flag}\n\n{}{options}{}",
        called.trim_end(),
        c.about,
        c.after
    )
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Listing {
    Vms,
    Software,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    List,
    Put(Vec<String>),
    /// The name, and the folder for the copy if one was given.
    Get(String, Option<String>),
    Mount,
    Release,
}

pub struct SharedOptions {
    pub action: Action,
    pub disk: Option<String>,
    pub replace: bool,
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
    fn read(rest: &[String], options: &'static [Opt]) -> Result<Args> {
        let mut out = Args::default();
        let mut rest = rest.iter();
        while let Some(arg) = rest.next() {
            // Everything after "--" is a word, such as a file called "-x".
            if arg == "--" {
                out.words.extend(rest.cloned());
                break;
            }
            if !arg.starts_with('-') || arg == "-" {
                out.words.push(arg.into());
                continue;
            }
            out.option(arg, options, &mut rest)?;
        }
        Ok(out)
    }

    /// `arg` is an option; its value is in it after "=" or is the next one.
    fn option(
        &mut self,
        arg: &str,
        options: &'static [Opt],
        rest: &mut std::slice::Iter<String>,
    ) -> Result<()> {
        let (name, attached) = match arg.split_once('=') {
            Some((n, v)) if arg.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg, None),
        };
        let found = options
            .iter()
            .find(|o| name == o.long || (!o.short.is_empty() && name == o.short));
        match found {
            Some(o) if o.value.is_empty() && attached.is_none() => self.flags.push(o.long),
            Some(o) if !o.value.is_empty() => {
                let value = attached
                    .or_else(|| rest.next().cloned())
                    .unwrap_or_default();
                if value.is_empty() {
                    return Err(Fail::new(format!("{name} needs a value (see --help)")));
                }
                self.values.push((o.long, value));
            }
            _ => return Err(Fail::new(format!("Unknown option: {arg} (see --help)"))),
        }
        Ok(())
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

fn build_run(a: &Args) -> Result<Command> {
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

fn build_new(a: &Args) -> Result<Command> {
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

fn build_list(a: &Args) -> Result<Command> {
    a.at_most(1)?;
    match a.words.first().map(String::as_str) {
        None | Some("vms") => Ok(Command::List(Listing::Vms)),
        Some("software") => Ok(Command::List(Listing::Software)),
        Some(other) => Err(Fail::new(format!(
            "list takes vms or software, not '{other}'"
        ))),
    }
}

fn build_download(a: &Args) -> Result<Command> {
    a.at_most(1)?;
    Ok(Command::Download(download::Options {
        key: a.words.first().cloned(),
        yes: a.flag("--yes"),
        replace: a.flag("--replace"),
        disk: a.value("--disk"),
    }))
}

fn build_shared(a: &Args) -> Result<Command> {
    let words: Vec<&str> = a.words.iter().map(String::as_str).collect();
    let action = match words.as_slice() {
        ["list"] => Action::List,
        ["mount"] => Action::Mount,
        ["release"] => Action::Release,
        ["put", _, ..] => Action::Put(a.words[1..].to_vec()),
        ["get", name] => Action::Get((*name).into(), None),
        ["get", name, folder] => Action::Get((*name).into(), Some((*folder).into())),
        _ => return Err(Fail::new(
            "shared needs one of: list, put FILE..., get NAME [FOLDER], mount, release (see --help)",
        )),
    };
    // An option that would do nothing is refused, not passed over.
    if !matches!(action, Action::Put(_)) && (a.flag("--replace") || a.flag("--yes")) {
        return Err(Fail::new("--replace and --yes go with 'shared put' only"));
    }
    Ok(Command::Shared(SharedOptions {
        action,
        disk: a.value("--disk"),
        replace: a.flag("--replace"),
    }))
}

fn build_install(a: &Args) -> Result<Command> {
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

fn build_doctor(a: &Args) -> Result<Command> {
    a.at_most(0)?;
    Ok(Command::Doctor)
}

fn asks_for_help(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "-h" || a == "--help")
}

pub fn parse(args: &[String]) -> Result<Command> {
    let Some(first) = args.first() else {
        return Ok(Command::Run(run::Options::default()));
    };
    let rest = &args[1..];
    // Help for a word that is no command would hide that it is none.
    if asks_for_help(args) && (spec(first).is_some() || first == "help" || first.starts_with('-')) {
        return Ok(Command::Help(help_for(first)));
    }
    if let Some(command) = spec(first) {
        return (command.build)(&Args::read(rest, command.options)?);
    }
    match first.as_str() {
        "help" => help_about(rest.first().map_or("help", String::as_str)),
        "--version" => Ok(Command::Help(format!(
            "qemumac {}\n",
            env!("CARGO_PKG_VERSION")
        ))),
        // Only --yes, as with no command at all: the menus.
        "-y" | "--yes" if rest.is_empty() => Ok(Command::Run(run::Options {
            yes: true,
            ..Default::default()
        })),
        other if other.starts_with('-') => {
            Err(Fail::new(format!("Unknown option: {other} (see --help)")))
        }
        other => Err(unknown_command(other)),
    }
}

fn unknown_command(word: &str) -> Fail {
    Fail::new(format!("Unknown command: {word} (see --help)"))
}

/// `help WORD`. "help" itself, or an option such as --help, is the whole list.
fn help_about(word: &str) -> Result<Command> {
    if word != "help" && !word.starts_with('-') && spec(word).is_none() {
        return Err(unknown_command(word));
    }
    Ok(Command::Help(help_for(word)))
}

pub fn list(what: Listing) -> Result<()> {
    let mut out = std::io::stdout();
    let mut line = |text: String| {
        let _ = writeln!(out, "{text}");
    };
    match what {
        Listing::Software => {
            for item in crate::catalog::database()?.items() {
                line(format!(
                    "{}\t{}\t{}\t{}\t{}",
                    item.key,
                    item.category,
                    item.name,
                    item.macs(),
                    item.needs
                ));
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
