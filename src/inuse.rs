//! Is a disk image in use: open in a process (usually a VM), or attached or
//! mounted on the host? "Cannot tell" is never treated as free.

use crate::files::same_file;
use crate::hfs;
use crate::host::Host;
use crate::proc::{capture, which, which_admin};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum Use {
    /// Who has it, where lsof could say; else empty.
    Busy(String),
    Free,
    /// Why, and what to do about it.
    Unknown(String),
}

/// What to install when neither lsof nor fuser is there.
pub const NEEDS_LSOF: &str = "Install the lsof package (sudo apt install lsof; psmisc has fuser)";

fn lsof_hint() -> String {
    format!("{NEEDS_LSOF}, then retry.")
}

/// lsof ships with macOS; on Linux either tool may be absent. Both exit 1 for
/// "nobody has it" and for errors, so an error message means "cannot tell".
/// Without root they only see your own processes.
fn open_by_process(disk: &Path) -> Use {
    let (out, fuser) = if let Some(lsof) = which_admin("lsof") {
        let args = ["-w", "-F", "pc", "--"].map(AsRef::as_ref);
        let args = args.into_iter().chain([disk.as_os_str()]);
        (capture(lsof, args), false)
    } else if let Some(fuser) = which_admin("fuser") {
        (capture(fuser, [disk.as_os_str()]), true)
    } else {
        return Use::Unknown(lsof_hint());
    };
    match out {
        Some(o) if o.status == Some(0) => Use::Busy(holders(&o.stdout)),
        // fuser prints the file's name on stderr even when it finds users.
        Some(o) if o.status == Some(1) && o.stderr.trim().is_empty() => Use::Free,
        Some(o) => {
            let tool = if fuser { "fuser" } else { "lsof" };
            Use::Unknown(format!("{tool} could not say: {}", o.stderr.trim()))
        }
        None => Use::Unknown(lsof_hint()),
    }
}

/// The processes in `lsof -F pc`: a line `p` with the number, then `c` with
/// the name. A person can close only what they can find.
fn holders(listed: &str) -> String {
    let mut pid = "";
    let mut found = Vec::new();
    for line in listed.lines() {
        if let Some(number) = line.strip_prefix('p') {
            pid = number;
        } else if let Some(name) = line.strip_prefix('c') {
            found.push(format!("{name} (pid {pid})"));
        }
    }
    found.join(" and ")
}

/// A Linux loop device over the disk. A mount does not show up in lsof.
fn loop_attached(host: &Host, disk: &Path) -> Use {
    let unknown = || Use::Unknown(format!("Cannot read {}.", host.sys_block.display()));
    let Ok(entries) = fs::read_dir(&host.sys_block) else {
        return unknown();
    };
    for entry in entries {
        let Ok(entry) = entry else { return unknown() };
        if !entry.file_name().to_string_lossy().starts_with("loop") {
            continue;
        }
        let file = entry.path().join("loop/backing_file");
        match fs::read_to_string(&file) {
            Ok(backing) => {
                let backing = backing.trim_end_matches('\n');
                if backing.is_empty() {
                    return unknown();
                }
                if same_file(Path::new(backing), disk) {
                    return Use::Busy(String::new());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return unknown(),
        }
    }
    Use::Free
}

fn hcwd() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".hcwd"))
}

/// The volumes hfsutils lists as open (it keeps no file open itself). Err when
/// that cannot be told.
pub fn hfs_volumes() -> Result<Vec<hfs::Open>, String> {
    let unclear = || {
        "~/.hcwd is not as hfsutils writes it. Move it away with: mv ~/.hcwd ~/.hcwd.old"
            .to_string()
    };
    let path = hcwd().ok_or_else(|| "HOME is not set.".to_string())?;
    if !crate::files::occupied(&path) {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&path).map_err(|_| unclear())?;
    hfs::open_volumes(&text).ok_or_else(unclear)
}

/// A volume hfsutils has open. It keeps no file open itself, and is the same
/// on macOS and Linux.
fn open_in_hfsutils(disk: &Path) -> Use {
    match hfs_volumes() {
        Ok(v) if v.iter().any(|v| same_file(Path::new(&v.path), disk)) => Use::Busy(String::new()),
        Ok(_) => Use::Free,
        Err(why) => Use::Unknown(why),
    }
}

/// A macOS disk image attachment.
fn attached_macos(disk: &Path) -> Use {
    let info = match which("hdiutil").and_then(|_| capture("hdiutil", ["info"])) {
        Some(o) if o.ok() => o.stdout,
        _ => return Use::Unknown("hdiutil could not list the attached images.".into()),
    };
    let attached = info
        .lines()
        .filter(|l| l.starts_with("image-path"))
        .any(|l| {
            l.split_once(": ")
                .is_some_and(|(_, p)| same_file(Path::new(p), disk))
        });
    if attached {
        Use::Busy(String::new())
    } else {
        Use::Free
    }
}

pub fn disk_use(host: &Host, disk: &Path) -> Use {
    match fs::metadata(disk) {
        Ok(m) if m.is_file() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Use::Free,
        Err(e) => return Use::Unknown(format!("Cannot look at {}: {e}", disk.display())),
        Ok(_) => return Use::Unknown(format!("{} is not a file.", disk.display())),
    }
    let attached = if host.macos {
        attached_macos(disk)
    } else {
        loop_attached(host, disk)
    };
    let all = [open_by_process(disk), open_in_hfsutils(disk), attached];
    // Busy before unknown; lsof's answer, which names the holder, comes first.
    let busy = all.iter().position(|u| matches!(u, Use::Busy(_)));
    let first = busy.or_else(|| all.iter().position(|u| *u != Use::Free));
    let answer = first.and_then(|i| all.into_iter().nth(i));
    answer.unwrap_or(Use::Free)
}

#[cfg(test)]
#[path = "../tests/unit/inuse.rs"]
mod tests;
