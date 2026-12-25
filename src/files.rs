//! Files. Nothing here ever replaces or removes a file that this run did not
//! make.

use crate::fail::{Context, Fail, Result};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Something is at the path, if only a link that goes nowhere.
pub fn occupied(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (fs::metadata(a), fs::metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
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
    let parent = match at.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    match (parent.canonicalize(), at.file_name()) {
        (Ok(dir), Some(name)) => dir.join(name),
        _ => at,
    }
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
        Err(_) => claim_and_move(from, to).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => taken(),
            _ => Fail::new(format!("Could not write {}: {e}", to.display())),
        }),
    }
}

/// Without hard links: claim the name first, so that the rename then replaces
/// only that claim and never a file another program made.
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
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = file.read(&mut buf).context(cannot)?;
        if n == 0 || buf[..n].iter().any(|b| *b != 0) {
            return Ok(n == 0);
        }
    }
}

/// The same bytes in both.
pub fn same_contents(a: &Path, b: &Path) -> bool {
    let (Ok(mut left), Ok(mut right)) = (File::open(a), File::open(b)) else {
        return false;
    };
    let (mut ours, mut theirs) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let Ok(n) = left.read(&mut ours) else {
            return false;
        };
        if n == 0 {
            return right.read(&mut theirs).is_ok_and(|more| more == 0);
        }
        if right.read_exact(&mut theirs[..n]).is_err() || ours[..n] != theirs[..n] {
            return false;
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/files.rs"]
mod tests;
