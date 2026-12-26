//! Downloading with the system's curl, checking, unpacking, and putting the
//! result in place. The destination only ever appears complete.

use crate::db::{Checked, Item};
use crate::fail::{Context, Fail, Result};
use crate::files::{self, Temp};
use crate::proc;
use crate::ui;
use md5::{Digest, Md5};
use sha2::Sha256;
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::sync::{Mutex, PoisonError};

pub fn digest_of<D: Digest + Write>(path: &Path) -> Result<String> {
    let cannot = || format!("Could not read {}", path.display());
    let mut file = File::open(path).context(cannot)?;
    let mut hash = D::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        // A gigabyte takes a while: Ctrl-C must not be answered by going on.
        proc::check_interrupt()?;
        let n = file.read(&mut buf).context(cannot)?;
        if n == 0 {
            break;
        }
        hash.write_all(&buf[..n]).context(cannot)?;
    }
    Ok(files::hex(&hash.finalize()))
}

type DigestOf = fn(&Path) -> Result<String>;

/// What a file of this item is held to: the SHA-256 where the list has one,
/// else the MD5.
fn checksum(item: &Item) -> Option<(&str, DigestOf)> {
    if !item.sha256.is_empty() {
        Some((&item.sha256, digest_of::<Sha256>))
    } else if !item.md5.is_empty() {
        Some((&item.md5, digest_of::<Md5>))
    } else {
        None
    }
}

/// Bytes an ordinary user can still write in `dir`, when the system says.
// The fields are narrower on macOS than on Linux.
#[allow(clippy::useless_conversion)]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a NUL-terminated path, and room for one statvfs.
    if unsafe { libc::statvfs(path.as_ptr(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so it filled the structure.
    let st = unsafe { st.assume_init() };
    Some(u64::from(st.f_bavail).saturating_mul(u64::from(st.f_frsize)))
}

/// Said before a large download, not by curl half way through it.
pub fn require_room(dir: &Path, size: Option<u64>) -> Result<()> {
    if let (Some(size), Some(free)) = (size, free_bytes(dir)) {
        if size > free {
            crate::fail!(
                "Not enough free space in {}: the download is {} MB and {} MB are free. Nothing was downloaded. Only the download is checked: unpacking it takes more on top. Free space (df -h), then run the command again.",
                std::path::absolute(dir).unwrap_or_default().display(),
                size.div_ceil(1 << 20),
                free >> 20
            );
        }
    }
    Ok(())
}

/// Fetch with curl, going on from what has arrived when a connection breaks.
fn curl(url: &str, file: &Path) -> Result<ExitStatus> {
    let mut had = 0;
    let mut resumed = 0;
    loop {
        let mut command = Command::new("curl");
        // --retry covers timeouts and 5xx; archive.org answers 500 under load.
        command.args([
            // Brackets and braces in an address are themselves.
            "--globoff",
            "--fail",
            "-L",
            "--progress-bar",
            "--retry",
            "3",
            "--retry-delay",
            "2",
        ]);
        if had > 0 {
            command.args(["-C", "-"]);
        }
        command.arg("-o").arg(file).args(["--url", url]);
        let status = proc::run(&mut command)?;
        let have = std::fs::metadata(file).map_or(0, |m| m.len());
        // Cut short, timed out, receive error, HTTP/2 stream error.
        let broke = matches!(status.code(), Some(18 | 28 | 56 | 92));
        if !broke || have <= had || resumed == 5 {
            return Ok(status);
        }
        had = have;
        resumed += 1;
        ui::info(&format!(
            "The connection broke; going on from {} MB...",
            have >> 20
        ));
    }
}

/// Download to `file` (ours) and verify.
pub fn to_file(item: &Item, file: &Path) -> Result<()> {
    let url = &item.url;
    proc::require(&["curl"])?;
    ui::info(&format!("Downloading from: {url}"));
    let status = curl(url, file)?;
    // 23 is curl's "write error": nothing is wrong with the address.
    if status.code() == Some(23) {
        crate::fail!(
            "Download failed: {url}\ncurl could not write it in {}: the disk is full, or the folder cannot be written. Free space (df -h) or fix the folder, then run the command again.",
            std::path::absolute(files::parent(file)).unwrap_or_default().display()
        );
    }
    if !status.success() {
        crate::fail!("Download failed: {url}\nCheck the connection and run the command again. If it keeps failing, the address in the software database may be gone.");
    }
    let Some((expected, digest)) = checksum(item) else {
        // Said, not skipped quietly; the digest lets the user contribute one.
        ui::error("No checksum in the database for this item - integrity NOT verified");
        ui::info(&format!("Computed md5: {}", digest_of::<Md5>(file)?));
        return Ok(());
    };
    ui::info("Verifying checksum...");
    let actual = digest(file)?;
    if !actual.eq_ignore_ascii_case(expected) {
        crate::fail!("Checksum mismatch! Expected {expected}, got {actual}. Nothing was kept; run the command again.");
    }
    ui::success("Checksum verified.");
    Ok(())
}

/// Take the one entry called `name` out of a zip into `to` (ours).
fn extract(archive: &Path, name: &str, to: &Path, what: &str) -> Result<()> {
    let broken = || "Failed to extract zip file".to_string();
    let mut zip = zip::ZipArchive::new(File::open(archive).context(broken)?).context(broken)?;
    if zip.by_name(name).map_or(true, |e| !e.is_file()) {
        ui::error(&format!("Archive does not contain '{name}'. It holds:"));
        for held in zip.file_names().filter(|n| !n.ends_with('/')) {
            ui::plain(&format!("  {held}"));
        }
        crate::fail!("Cannot install {what} - fix 'filename' in the software database");
    }
    let mut entry = zip.by_name(name).context(broken)?;
    // The download's size said nothing about what comes out of it.
    let size = entry.size();
    let dir = files::parent(to);
    if let Some(free) = free_bytes(dir).filter(|free| size > *free) {
        crate::fail!(
            "Not enough free space in {}: '{name}' unpacks to {} MB and {} MB are free.",
            std::path::absolute(dir).unwrap_or_default().display(),
            size.div_ceil(1 << 20),
            free >> 20
        );
    }
    let mut written = 0;
    let mut out = File::create(to).context(broken)?;
    let mut buf = vec![0; 1 << 16];
    loop {
        proc::check_interrupt()?;
        let n = entry.read(&mut buf).context(broken)?;
        if n == 0 {
            return out.sync_all().context(broken);
        }
        written += n as u64;
        if written > size {
            crate::fail!("Failed to extract zip file: '{name}' holds more than it says");
        }
        out.write_all(&buf[..n]).context(broken)?;
    }
}

fn is_zip(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// The file that was asked for: taken out of the download if that is a zip.
pub fn unpacked(item: &Item, download: Temp, what: &str) -> Result<Temp> {
    if !is_zip(&item.url) {
        return Ok(download);
    }
    ui::info("Extracting zip archive...");
    let extracted = Temp::file(files::parent(&download.path))?;
    extract(&download.path, &item.filename, &extracted.path, what)?;
    Ok(extracted)
}

/// A file that is already there is checked when the database's checksum is of
/// the file itself (not of a zip around it). It is never deleted.
fn check_existing(item: &Item, path: &Path) -> Result<()> {
    let shown = path.display();
    let Some((expected, digest)) = checksum(item).filter(|_| !is_zip(&item.url)) else {
        ui::info(&format!(
            "{shown} is already there (not verified: the database has no checksum of this file)"
        ));
        return Ok(());
    };
    ui::info(&format!("Checking the existing {shown}..."));
    if !digest(path)?.eq_ignore_ascii_case(expected) {
        crate::fail!(
            "{shown} does not match the database checksum. Delete it to download it again."
        );
    }
    ui::success(&format!(
        "{shown} is already there and its checksum matches"
    ));
    Ok(())
}

/// Download an item to its place, unpacking a zip.
pub fn item_to(item: Checked, dest: &Path) -> Result<()> {
    let dir = files::parent(dest);
    files::ensure_directory(dir)?;
    if dest.is_file() {
        return check_existing(&item, dest);
    }
    if files::occupied(dest) {
        return Err(Fail::new(format!(
            "{} is there and is not a file. Move it away and run again.",
            dest.display()
        )));
    }
    require_room(dir, size_of(&item.url))?;
    let _guard = proc::interruptible();
    let download = Temp::file(dir)?;
    to_file(&item, &download.path)?;
    let name = dest
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let file = unpacked(&item, download, &name)?;
    files::place_new(&file.path, dest)?;
    ui::success(&format!("File ready: {}", dest.display()));
    Ok(())
}

/// Ask before fetching something as large as a CD.
pub fn confirm_cd(url: &str, question: &str, yes: bool, refused: &str) -> Result<()> {
    match (!yes).then(|| size_of(url)).flatten() {
        Some(n) => ui::info(&format!("This download is {} MB.", n.div_ceil(1 << 20))),
        None => ui::info("CD images range from a few hundred MB to several GB."),
    }
    no_terminal_no_download(yes, refused)?;
    ui::require_yes(question, true, yes, refused)
}

/// A script or a pipe has nobody to ask, so nothing large is fetched for it
/// unless it says --yes.
pub fn no_terminal_no_download(yes: bool, refused: &str) -> Result<()> {
    if yes || ui::stdin_is_terminal() {
        return Ok(());
    }
    Err(Fail::new(format!(
        "{refused}\nThere is no terminal to ask at: pass --yes to download it."
    )))
}

/// The size the server says the download is, asked once for each address:
/// an unreachable server takes twenty seconds to say nothing.
pub fn size_of(url: &str) -> Option<u64> {
    static ASKED: Mutex<Vec<(String, Option<u64>)>> = Mutex::new(Vec::new());
    let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, size)) = asked.iter().find(|(u, _)| u == url) {
        return *size;
    }
    ui::info("Asking the server how big the download is...");
    let size = probe_size(url);
    asked.push((url.to_string(), size));
    size
}

fn probe_size(url: &str) -> Option<u64> {
    let args = [
        "-sIL",
        "--fail",
        "--globoff",
        "--max-time",
        "20",
        "--url",
        url,
    ];
    let out = proc::capture("curl", args).filter(proc::Output::ok)?;
    let mut size = None;
    for line in out.stdout.lines() {
        if line.starts_with("HTTP/") {
            // What an earlier answer said, such as a redirect, is not the file's.
            size = None;
        } else if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                size = value.trim().parse().ok();
            }
        }
    }
    size.filter(|n| *n > 0)
}

#[cfg(test)]
#[path = "../tests/unit/fetch.rs"]
mod tests;
