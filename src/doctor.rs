//! What is there, what is missing and what to do next. Reads only.

use crate::fail::{Fail, Result};
use crate::host::Host;
use crate::proc::which;
use crate::qemu::{self, Version};
use crate::{run, shared, ui};
use std::io::Write;
use std::path::Path;

/// One line for each thing looked at, and the first thing to do about them.
#[derive(Default)]
struct Report {
    problems: usize,
    next: Option<String>,
}

impl Report {
    fn line(label: &str, text: &str) {
        // A closed stdout is not a reason to stop.
        let _ = writeln!(std::io::stdout(), "{label:<7} {text}");
    }

    fn ok(text: &str) {
        Report::line("ok", text);
    }

    fn problem(&mut self, label: &str, text: &str, next: String) {
        Report::line(label, text);
        self.problems += 1;
        self.next.get_or_insert(next);
    }
}

/// `inside` is whether the QemuMac folder exists, so that it could be entered.
pub fn doctor(host: &Host, inside: bool) -> Result<()> {
    let mut report = Report::default();
    let install = format!("{} install", ui::me());
    let home = host.home.display();
    if inside {
        Report::ok(&format!("QemuMac folder: {home}"));
    } else {
        Report::ok(&format!("QemuMac folder: {home} (made by the first run)"));
    }
    qemu_tools(host, &mut report, &install);
    host_tools(host, &mut report, &install);
    let vms = if inside { run::vms() } else { Vec::new() };
    let mut usable = 0;
    // One line a reason, however many VMs it holds back.
    let mut unavailable: Vec<(String, Vec<&str>)> = Vec::new();
    for (name, path) in &vms {
        match run::start_problem(host, &path.to_string_lossy()) {
            Ok(None) => {
                usable += 1;
                Report::ok(&format!("VM {name}"));
            }
            // Not a fault of this computer's setup, so not counted as one.
            Ok(Some(why)) => match unavailable.iter_mut().find(|(known, _)| *known == why) {
                Some((_, names)) => names.push(name),
                None => unavailable.push((why, vec![name])),
            },
            Err(e) => report.problem(
                "broken",
                &format!("VM {name}: {e}"),
                format!("put right what is said above about VM {name}"),
            ),
        }
    }
    for (why, names) in &unavailable {
        let word = if names.len() == 1 { "VM" } else { "VMs" };
        let names = names.join(", ");
        Report::line("n/a", &format!("{word} {names}: not available here. {why}"));
    }
    let rom = inside && Path::new(qemu::M68K_ROM).is_file();
    Report::ok(if rom {
        "Quadra 800 ROM"
    } else {
        "Quadra 800 ROM (downloaded when a 68k VM first runs)"
    });
    // A folder with no vms yet gets the shipped ones from the first run.
    let found = (inside && Path::new("vms").is_dir()).then_some((vms.len(), usable));
    verdict(&report, host, found)
}

fn verdict(report: &Report, host: &Host, vms: Option<(usize, usize)>) -> Result<()> {
    let me = ui::me();
    let Some(next) = &report.next else {
        let last = match vms {
            _ if !host.desktop => format!("Nothing is missing, but no window can be opened here. From a desktop session: {me} run"),
            Some((0, _)) => format!("All is ready. Next: make a Mac with: {me} new NAME"),
            Some((_, 0)) => "Nothing is missing, but none of your VMs can run here: see the n/a lines above.".into(),
            _ => format!("All is ready. Next: {me} run"),
        };
        Report::line("", &format!("\n{last}"));
        return Ok(());
    };
    let count = report.problems;
    let word = if count == 1 { "problem" } else { "problems" };
    Report::line("", &format!("\n{count} {word}. Next: {next}"));
    Err(Fail::quiet(1))
}

fn window(host: &Host, report: &mut Report, name: &str, install: &str) {
    let Some(bin) = run::local_or_path(host, name) else {
        return;
    };
    if let Some(why) = run::window_unbuilt(host, &bin) {
        report.problem("broken", &why, format!("run: {install}"));
    } else if !host.desktop {
        Report::line("n/a", run::NO_DESKTOP);
    }
}

fn qemu_tools(host: &Host, report: &mut Report, install: &str) {
    for name in ["qemu-system-m68k", "qemu-system-ppc", "qemu-img"] {
        let Some(path) = run::local_or_path(host, name) else {
            report.problem("missing", name, format!("run: {install}"));
            continue;
        };
        let version = run::qemu_version(&path);
        let runs = !matches!(version, Version::Broken(_));
        let path = which(&path).unwrap_or_default();
        let found = |v: &str| format!("{name} {v} {}", path.display());
        match version {
            // qemu-img makes the same disks at any age.
            Version::TooOld(v) if name != "qemu-img" => report.problem(
                "old",
                &format!("{} ({})", found(&v), qemu::too_old(&v)),
                format!("run: {install} --method stable --location local"),
            ),
            Version::TooOld(v) | Version::Fits(v) => Report::ok(&found(&v)),
            Version::Unreadable => Report::ok(&found("")),
            Version::Broken(why) => report.problem(
                "broken",
                &format!("{name} {} does not run: {why}", path.display()),
                format!(
                    "reinstall QEMU, for example with: {install}{}",
                    run::set_aside(host, &path.to_string_lossy())
                ),
            ),
        }
        if name == "qemu-system-ppc" && runs {
            window(host, report, name, install);
        }
    }
}

/// Linux can reach the shared disk by a mount, so these are no problem.
fn optional_hfsutils() {
    if shared::HFS_TOOLS.iter().all(|t| which(t).is_some()) {
        Report::ok("hfsutils");
    } else {
        Report::line("n/a", "hfsutils (optional): without it the shared disk is mounted with sudo, which carries no resource forks");
    }
}

fn host_tools(host: &Host, report: &mut Report, install: &str) {
    let mut tools = vec!["curl"];
    if host.macos {
        tools.extend(shared::HFS_TOOLS);
    } else {
        optional_hfsutils();
        tools.extend(["sudo", "mount", "umount", "mountpoint"]);
    }
    for tool in tools {
        if which(tool).is_some() {
            Report::ok(tool);
        } else {
            // What install does not bring, the system's own packages do.
            let fix = match tool {
                "sudo" => "install the package sudo".into(),
                "mount" | "umount" => "install the package mount".into(),
                "mountpoint" => "install the package util-linux".into(),
                _ => format!("run: {install}"),
            };
            report.problem("missing", tool, fix.clone());
            // Without sudo, `install` cannot do what an earlier line asks of it.
            if tool == "sudo" {
                report.next = Some(fix);
            }
        }
    }
    let line = "lsof or fuser (to tell whether a disk is in use)";
    if crate::proc::which_admin("lsof").is_some() || crate::proc::which_admin("fuser").is_some() {
        Report::ok(line);
    } else {
        let needs = crate::inuse::NEEDS_LSOF;
        report.problem("missing", &format!("{line}. {needs}."), needs.to_string());
    }
}
