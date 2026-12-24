//! What is there and what is missing. Reads only.

use crate::fail::Result;
use crate::host::Host;
use crate::proc::{capture, which};
use crate::{qemu, run};
use std::io::Write;
use std::path::Path;

pub fn doctor(host: &Host) -> Result<()> {
    let mut out = std::io::stdout();
    let mut problems = 0;
    let mut say = |ok: bool, text: String| {
        problems += usize::from(!ok);
        let _ = writeln!(out, "{} {text}", if ok { "ok     " } else { "missing" });
    };
    say(true, format!("QemuMac folder: {}", host.home.display()));
    for name in ["qemu-system-m68k", "qemu-system-ppc", "qemu-img"] {
        let local = host.qemu_install_dir.join("bin").join(name);
        let found = which(&local.to_string_lossy()).or_else(|| which(name));
        match found {
            Some(path) => {
                let banner = capture(&path, ["--version"])
                    .map(|o| o.stdout)
                    .unwrap_or_default();
                let version = qemu::version_of(&banner);
                let old = name != "qemu-img"
                    && version
                        .as_deref()
                        .is_some_and(|v| !qemu::version_supported(v));
                let note = if old {
                    " (too old: 8.2 or later is needed)"
                } else {
                    ""
                };
                say(
                    !old,
                    format!(
                        "{name} {} {}{note}",
                        version.unwrap_or_default(),
                        path.display()
                    ),
                );
            }
            None => say(false, format!("{name} (run: {} install)", crate::ui::me())),
        }
    }
    let tools: &[&str] = if host.macos {
        &[
            "curl", "hmount", "hpwd", "humount", "hls", "hcopy", "hdel", "hrename",
        ]
    } else {
        &["curl", "sudo", "mount", "umount", "mountpoint"]
    };
    for tool in tools {
        say(which(tool).is_some(), tool.to_string());
    }
    let found = which("lsof").is_some() || which("fuser").is_some();
    let mut line = "lsof or fuser (to tell whether a disk is in use)".to_string();
    if !found {
        line = format!("{line}. {}.", crate::inuse::NEEDS_LSOF);
    }
    say(found, line);
    for (name, path) in run::vms() {
        match run::load_config(&path.to_string_lossy()) {
            Ok(_) => say(true, format!("VM {name}")),
            Err(e) => say(false, format!("VM {name}: {e}")),
        }
    }
    if Path::new(qemu::M68K_ROM).is_file() {
        say(true, "Quadra 800 ROM".into());
    } else {
        say(
            true,
            "Quadra 800 ROM (downloaded when a 68k VM first runs)".into(),
        );
    }
    if problems > 0 {
        return Err(crate::fail::Fail::quiet(1));
    }
    Ok(())
}
