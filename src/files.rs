//! Files. Nothing here ever replaces or removes a file that this run did not
//! make.

use crate::fail::{Context, Fail, Result};
use std::ffi::CString;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Something is at the path, if only a link that goes nowhere.
pub fn occupied(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// One file, however each path spells it, whether or not it is there yet.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => a == b || link_target(a) == link_target(b),
    }
}

/// Where a path leads once links are followed, whether or not the file is
/// there yet.
pub fn link_target(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        match fs::read_link(&at) {
            Ok(to) => at = at.parent().unwrap_or(Path::new("")).join(to),
            Err(_) => break,
        }
    }
    // The nearest folder that is there settles the rest.
    let at = std::path::absolute(&at).unwrap_or(at);
    at.ancestors()
        .skip(1)
        .find_map(|dir| Some(dir.canonicalize().ok()?.join(at.strip_prefix(dir).ok()?)))
        .unwrap_or(at)
}

pub fn parent(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

pub fn ensure_directory(dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        crate::ui::info(&format!("Creating directory: {}", dir.display()));
        fs::create_dir_all(dir)
            .context(|| format!("Failed to create directory {}", dir.display()))?;
    }
    Ok(())
}

pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .context(|| "Could not read /dev/urandom".into())?;
    Ok(bytes)
}

/// A file or folder of this run's own, removed when dropped.
pub struct Temp {
    pub path: PathBuf,
    folder: bool,
}

impl Temp {
    fn make(dir: &Path, folder: bool) -> Result<Temp> {
        let random = random_bytes::<6>()?;
        let tag = hex(&random);
        let path = dir.join(format!(".qemumac.{tag}"));
        let made = if folder {
            fs::create_dir(&path)
        } else {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map(drop)
        };
        made.context(|| format!("Could not create a temporary file in {}", dir.display()))?;
        Ok(Temp { path, folder })
    }

    pub fn file(dir: &Path) -> Result<Temp> {
        Temp::make(dir, false)
    }

    pub fn folder(dir: &Path) -> Result<Temp> {
        Temp::make(dir, true)
    }
}

impl Temp {
    /// What to say if it cannot be removed. Gone already is as good.
    fn remove(&self) -> Option<String> {
        let removed = if self.folder {
            fs::remove_dir_all(&self.path)
        } else {
            fs::remove_file(&self.path)
        };
        removed
            .err()
            .filter(|e| e.kind() != std::io::ErrorKind::NotFound)
            .map(|e| format!("Could not remove {}: {e}", self.path.display()))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(left) = self.remove() {
            crate::ui::error(&left);
        }
    }
}

/// Put `from` (ours) at `to` only if nothing is there. Both must be on one
/// filesystem. Not every filesystem has hard links.
pub fn place_new(from: &Path, to: &Path) -> Result<()> {
    let taken = || {
        Fail::new(format!(
            "Could not put the new file at '{}'. If something else made that file meanwhile, it was left alone. Run again.",
            to.display()
        ))
    };
    if occupied(to) {
        return Err(taken());
    }
    match fs::hard_link(from, to) {
        Ok(()) => {
            let _ = fs::remove_file(from);
            Ok(())
        }
        Err(_) => without_hard_links(from, to, move_unless_there).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => taken(),
            _ => Fail::new(format!("Could not write {}: {e}", to.display())),
        }),
    }
}

/// Move without replacing, in one step where the filesystem can.
fn without_hard_links(
    from: &Path,
    to: &Path,
    in_one_step: fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    match in_one_step(from, to) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => claim_and_move(from, to),
        done => done,
    }
}

fn move_unless_there(from: &Path, to: &Path) -> std::io::Result<()> {
    let name = |p: &Path| CString::new(p.as_os_str().as_bytes());
    let (from, to) = (name(from)?, name(to)?);
    // SAFETY: two paths that end in NUL, only read.
    #[cfg(target_os = "linux")]
    let done = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    // SAFETY: two paths that end in NUL, only read.
    #[cfg(target_os = "macos")]
    let done = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if done == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Where that cannot be done either: claim the name first, so that the rename
/// then replaces only that claim and never a file another program made.
fn claim_and_move(from: &Path, to: &Path) -> std::io::Result<()> {
    OpenOptions::new().write(true).create_new(true).open(to)?;
    // An empty claim left behind would pass for the file.
    fs::rename(from, to).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The first `n` bytes, fewer if the file is shorter.
pub fn head(path: &Path, n: u64) -> Result<Vec<u8>> {
    part(path, 0, n)
}

/// `n` bytes from `start` on, fewer if the file ends before.
pub fn part(path: &Path, start: u64, n: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|mut f| {
            f.seek(SeekFrom::Start(start))?;
            f.take(n).read_to_end(&mut bytes)
        })
        .context(|| format!("Could not read {}", path.display()))?;
    Ok(bytes)
}

/// Nothing but zeros in the whole file: it has never been written to.
pub fn all_zero(path: &Path) -> Result<bool> {
    let cannot = || format!("Could not read {}", path.display());
    let mut file = File::open(path).context(cannot)?;
    if holds_no_data(&file) {
        return Ok(true);
    }
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = file.read(&mut buf).context(cannot)?;
        if n == 0 || buf[..n].iter().any(|b| *b != 0) {
            return Ok(n == 0);
        }
    }
}

/// All one hole, so there is nothing to read. Both have to say so; else, and
/// where they cannot, the file is read through.
fn holds_no_data(file: &File) -> bool {
    // SAFETY: asking where the data of our own open file starts.
    let data = unsafe { libc::lseek(file.as_raw_fd(), 0, libc::SEEK_DATA) };
    data == -1
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENXIO)
        && file.metadata().is_ok_and(|m| m.blocks() == 0)
}

/// The same bytes in both.
pub fn same_contents(a: &Path, b: &Path) -> bool {
    let (Ok(a), Ok(b)) = (File::open(a), File::open(b)) else {
        return false;
    };
    compare(a, b) == Compared::Same
}

/// What reading one stream beside another showed.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Compared {
    Same,
    /// A byte that is not in the other, or more bytes than it has.
    Differ,
    /// The first ended, or could not be read, with the other not at its end.
    EndedEarly,
}

/// Stops at the first difference.
pub fn compare(mut first: impl Read, mut other: impl Read) -> Compared {
    let (mut ours, mut theirs) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let Ok(n) = first.read(&mut ours) else {
            return Compared::EndedEarly;
        };
        if n == 0 {
            let ended = other.read(&mut theirs).is_ok_and(|more| more == 0);
            return if ended {
                Compared::Same
            } else {
                Compared::EndedEarly
            };
        }
        if other.read_exact(&mut theirs[..n]).is_err() || ours[..n] != theirs[..n] {
            return Compared::Differ;
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/files.rs"]
mod tests;
