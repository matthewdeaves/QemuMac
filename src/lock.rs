//! One QemuMac start at a time for each disk. `flock` on a file beside the disk:
//! the kernel drops it when the holder ends, and it stays held across `exec`,
//! so it lasts exactly as long as the QEMU that the starter becomes.

use crate::files::{link_target, parent, same_file};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

pub enum Refused {
    /// Someone has it; the text says who, as far as that is known.
    Held(String),
    /// The lock could not be taken or looked at.
    Unknown(String),
}

impl Refused {
    pub fn why(&self) -> &str {
        match self {
            Refused::Held(w) | Refused::Unknown(w) => w,
        }
    }
}

#[derive(Debug)]
pub struct DiskLock {
    file: File,
}

fn beside(disk: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = disk.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer and its length are passed together.
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) } == 0;
    let end = buf.iter().position(|b| *b == 0).unwrap_or(0);
    if ok {
        String::from_utf8_lossy(&buf[..end]).into_owned()
    } else {
        String::new()
    }
}

/// What tells one life of a process id from another, as the shell version
/// wrote it. None when there is no such process.
fn identity(pid: u32) -> Option<String> {
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("ps")
            .args(["-o", "lstart=", "-p", &pid.to_string()])
            .env("TZ", "UTC0")
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
        (!text.is_empty()).then_some(text)
    } else {
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // Field 22 of stat; the name before ")" may hold spaces.
        let started = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
        Some(format!("{} {started}", boot.trim()))
    }
}

/// Unless the process is certainly gone. Another user's cannot be signalled,
/// which also means it is there.
fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    // SAFETY: signal 0 only asks.
    let gone = unsafe { libc::kill(pid, 0) } != 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
    !gone
}

/// An entry the shell version wrote, "<disk>.lock.<pid>-<random>", holding the
/// computer's name, the process's identity and "held": a VM it started keeps it
/// for as long as it runs. It is stale only when its process is certainly gone,
/// or its number certainly belongs to another now; then it is cleared away.
/// Anything that cannot be told counts as held.
fn legacy_holder(disk: &Path) -> Result<(), Refused> {
    let dir = parent(disk);
    let cannot =
        |e: std::io::Error| Refused::Unknown(format!("Cannot look in {}: {e}", dir.display()));
    for entry in fs::read_dir(dir).map_err(cannot)? {
        let path = entry.map_err(cannot)?.path();
        let Some((base, pid)) = path
            .to_str()
            .and_then(|p| p.rsplit_once(".lock."))
            .and_then(|(base, owner)| {
                let (pid, random) = owner.split_once('-')?;
                random.parse::<u32>().ok()?;
                Some((Path::new(base), pid.parse::<u32>().ok()?))
            })
        else {
            continue;
        };
        // The same disk may have been named by another spelling.
        let ours = base.file_name() == disk.file_name() || same_file(base, disk);
        if !ours || !path.is_file() {
            continue;
        }
        let held = Refused::Held(format!(
            "Process {pid} has it (lock file {}). If you are sure nothing is using the disk, delete that file.",
            path.display()
        ));
        let Ok(text) = fs::read_to_string(&path) else {
            return Err(held);
        };
        let mut lines = text.lines();
        let host = lines.next().unwrap_or_default();
        let was = lines.next().unwrap_or_default();
        // Its processes cannot be seen from another computer.
        let here = host_name();
        if host.is_empty() {
            return Err(held);
        }
        if host != here {
            return Err(Refused::Held(format!(
                "Process {pid} on a computer called '{host}' has it, by the shell version's lock file {}. This computer is called '{here}'. If it was only renamed, or no VM there uses this disk, delete that file.",
                path.display()
            )));
        }
        let reused = !was.is_empty() && identity(pid).is_some_and(|now| now != was);
        if alive(pid) && !reused {
            return Err(held);
        }
        let _ = fs::remove_file(&path);
    }
    Ok(())
}

impl DiskLock {
    pub fn take(disk: &Path) -> Result<DiskLock, Refused> {
        let disk = link_target(disk);
        let path = beside(&disk, ".qemumac.lock");
        let cannot = |e: std::io::Error| {
            Refused::Unknown(format!("Cannot use the lock file {}: {e}", path.display()))
        };
        fs::create_dir_all(parent(&disk)).map_err(cannot)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(cannot)?;
        // SAFETY: flock on a descriptor that is open here.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::WouldBlock {
                return Err(cannot(e));
            }
            let mut text = String::new();
            let _ = file.read_to_string(&mut text);
            return Err(Refused::Held(holder(&text, &path)));
        }
        legacy_holder(&disk)?;
        // Only says who has it; the lock is the flock.
        let _ = file
            .set_len(0)
            .and_then(|()| file.rewind())
            .and_then(|()| writeln!(file, "{} {}", std::process::id(), host_name()));
        Ok(DiskLock { file })
    }

    /// Let the program this one becomes keep the lock.
    pub fn keep_across_exec(&self) -> std::io::Result<()> {
        // SAFETY: clearing close-on-exec on our own descriptor.
        match unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_SETFD, 0) } {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

fn holder(text: &str, path: &Path) -> String {
    match text.split_once(' ') {
        Some((pid, host)) if host.trim_end() == host_name() && pid.parse::<u32>().is_ok() => {
            format!("Process {pid} has it.")
        }
        _ => format!("Something else has it (lock {}).", path.display()),
    }
}
