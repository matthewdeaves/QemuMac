//! One QemuMac start at a time for each disk. `flock` on a file beside the disk:
//! the kernel drops it when the holder ends, and it stays held across `exec`,
//! so it lasts exactly as long as the QEMU that the starter becomes.

use crate::files::{link_target, parent};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

/// Why there is no lock. The two call for different advice, so no caller may
/// take one for the other.
pub enum Refused {
    /// Somebody has it: who, as far as that is known.
    Held(String),
    /// The lock file cannot be used, so who has the disk cannot be told.
    Unusable(String),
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

impl DiskLock {
    pub fn take(disk: &Path) -> Result<DiskLock, Refused> {
        let disk = link_target(disk);
        let path = beside(&disk, ".qemumac.lock");
        // Still a link: following it went round and round.
        if fs::symlink_metadata(&disk).is_ok_and(|m| m.is_symlink()) {
            return Err(Refused::Unusable(format!(
                "Too many levels of symbolic links at {}.",
                disk.display()
            )));
        }
        let cannot = |e: std::io::Error| {
            Refused::Unusable(format!(
                "Cannot use the lock file {}: {e}. Check that you may write it and its folder (ls -l).",
                path.display()
            ))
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
        // Only says who has it; the lock is the flock.
        let _ = file
            .set_len(0)
            .and_then(|()| file.rewind())
            .and_then(|()| writeln!(file, "{}", std::process::id()));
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
    match text.trim().parse::<u32>() {
        Ok(pid) => format!("Process {pid} has it."),
        Err(_) => format!("Something else has it (lock {}).", path.display()),
    }
}

#[cfg(test)]
#[path = "../tests/unit/lock.rs"]
mod tests;
