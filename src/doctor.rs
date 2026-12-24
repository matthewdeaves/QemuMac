//! What is there, what is missing and what to do next. Reads only.

use crate::fail::{Fail, Result};
use crate::host::Host;
use crate::proc::{capture, which};
use crate::{qemu, run, shared, ui};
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

    fn ok(&mut self, text: &str) {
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
        report.ok(&format!("QemuMac folder: {home}"));
    } else {
        report.ok(&format!("QemuMac folder: {home} (made by the first run)"));
    }
    qemu_tools(host, &mut report, &install);
    host_tools(host, &mut report, &install);
    let vms = if inside { run::vms() } else { Vec::new() };
    for (name, path) in &vms {
        match run::start_problem(host, &path.to_string_lossy()) {
            Ok(None) => report.ok(&format!("VM {name}")),
            // Not a fault of this computer's setup, so not counted as one.
            Ok(Some(why)) => Report::line("n/a", &format!("VM {name}: not available here. {why}")),
            Err(e) => report.problem(
                "broken",
                &format!("VM {name}: {e}"),
                format!("put right what is said above about VM {name}"),
            ),
        }
    }
    let rom = inside && Path::new(qemu::M68K_ROM).is_file();
    report.ok(if rom {
        "Quadra 800 ROM"
    } else {
        "Quadra 800 ROM (downloaded when a 68k VM first runs)"
    });
    verdict(&report, inside && vms.is_empty())
}

fn verdict(report: &Report, no_vms: bool) -> Result<()> {
    let me = ui::me();
    let Some(next) = &report.next else {
        let next = if no_vms {
            format!("make a Mac with: {me} new NAME")
        } else {
            format!("{me} run")
        };
        Report::line("", &format!("\nAll is ready. Next: {next}"));
        return Ok(());
    };
    let count = report.problems;
    let word = if count == 1 { "problem" } else { "problems" };
    Report::line("", &format!("\n{count} {word}. Next: {next}"));
    Err(Fail::quiet(1))
}

fn qemu_tools(host: &Host, report: &mut Report, install: &str) {
    let (major, minor) = qemu::MIN_VERSION;
    for name in ["qemu-system-m68k", "qemu-system-ppc", "qemu-img"] {
        let Some(path) = run::local_or_path(host, name) else {
            report.problem("missing", name, format!("run: {install}"));
            continue;
        };
        let banner = capture(&path, ["--version"])
            .map(|o| o.stdout)
            .unwrap_or_default();
        let version = qemu::version_of(&banner);
        let old = name != "qemu-img"
            && version
                .as_deref()
                .is_some_and(|v| !qemu::version_supported(v));
        let path = which(&path).unwrap_or_default();
        let found = format!("{name} {} {}", version.unwrap_or_default(), path.display());
        if old {
            report.problem(
                "old",
                &format!("{found} (too old: {major}.{minor} or later is needed)"),
                format!("run: {install} --method stable --location local"),
            );
        } else {
            report.ok(&found);
        }
    }
}

fn host_tools(host: &Host, report: &mut Report, install: &str) {
    let mut tools = vec!["curl"];
    if host.macos {
        tools.extend(shared::HFS_TOOLS);
    } else {
        tools.extend(["sudo", "mount", "umount", "mountpoint"]);
    }
    for tool in tools {
        if which(tool).is_some() {
            report.ok(tool);
        } else {
            report.problem("missing", tool, format!("run: {install}"));
        }
    }
    let line = "lsof or fuser (to tell whether a disk is in use)";
    if which("lsof").is_some() || which("fuser").is_some() {
        report.ok(line);
    } else {
        let needs = crate::inuse::NEEDS_LSOF;
        report.problem("missing", &format!("{line}. {needs}."), needs.to_string());
    }
}
