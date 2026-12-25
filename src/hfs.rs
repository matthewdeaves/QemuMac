//! Reading what hfsutils and HFS volumes say, and the names they take. Pure.

use crate::fail::Result;

/// A classic HFS name: no folders, at most 31 characters.
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', ':'])
        || name.chars().any(char::is_control)
    {
        crate::fail!("'{name}' is not a file name on the shared disk");
    }
    if crate::macroman::composed(name).chars().count() > 31 {
        crate::fail!(
            "'{name}' is longer than the 31 characters Mac OS Standard allows. Rename it."
        );
    }
    Ok(())
}

/// A name, as the disk holds it, as hfsutils must be given it: it reads
/// * ? [ ] { } and \ as patterns.
pub fn path_of(name: &[u8]) -> Vec<u8> {
    let mut out = vec![b':'];
    for &b in name {
        if b"[]*?{}\\".contains(&b) {
            out.push(b'\\');
        }
        out.push(b);
    }
    out
}

#[derive(PartialEq, Eq, Debug)]
pub enum Entry {
    File,
    Folder,
    None,
}

/// What `hls -1dF` printed. It exits 0 for a name that is not there.
pub fn entry_of(output: &str) -> Option<Entry> {
    let out = output.trim_end_matches('\n');
    if out.starts_with(':') {
        Some(if out.len() > 1 && out.ends_with(':') {
            Entry::Folder
        } else {
            Entry::File
        })
    } else {
        out.contains("no such file or directory")
            .then_some(Entry::None)
    }
}

/// The resource fork's size in what `hls -ld` printed about a file:
/// "f  TYPE/CRTR  resource  data  date name". Type and creator are any bytes.
pub fn resource_fork(line: &[u8]) -> Option<u64> {
    let sizes = std::str::from_utf8(line.get(12..)?.split(|b| *b == b':').next()?).ok()?;
    sizes.split_whitespace().next()?.parse().ok()
}

/// One volume hfsutils has open.
#[derive(Debug, PartialEq, Eq)]
pub struct Open {
    pub path: String,
    pub current: bool,
}

/// ~/.hcwd: the number of the current volume, then a line for each, with
/// "name<tab>date<tab>path<tab>partition<tab>folder". None when the text is not
/// in that form.
pub fn open_volumes(text: &str) -> Option<Vec<Open>> {
    let number = |s: &str| {
        let d = s.strip_prefix('-').unwrap_or(s);
        !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
    };
    let mut lines = text.strip_suffix('\n').unwrap_or(text).split('\n');
    if text.is_empty() {
        return Some(Vec::new());
    }
    let current = lines.next()?;
    if !number(current) {
        return None;
    }
    lines
        .enumerate()
        .map(|(i, line)| {
            let f: Vec<&str> = line.split('\t').collect();
            let good = f.len() == 5
                && number(f[1])
                && !f[2].is_empty()
                && !f[3].is_empty()
                && f[3].bytes().all(|b| b.is_ascii_digit());
            good.then(|| Open {
                path: f[2].to_string(),
                current: i.to_string() == current,
            })
        })
        .collect()
}

/// A volume of Mac OS, or a disk partitioned by one, from its first 1536 bytes.
pub fn is_mac_disk(start: &[u8]) -> bool {
    start.starts_with(b"ER") || matches!(start.get(1024..1026), Some(b"BD" | b"H+" | b"HX"))
}

/// A Mac OS Standard volume, the kind hfsutils reads: not HFS+, nor HFS
/// wrapped round it.
pub fn is_standard(start: &[u8]) -> bool {
    start.get(1024..1026) == Some(b"BD") && start.get(1148..1150) != Some(b"H+")
}

/// Free bytes of an HFS or HFS+ volume, from the start of the disk (at least
/// 1536 bytes). None for anything else, such as a partitioned disk.
pub fn free_bytes(start: &[u8]) -> Option<u64> {
    let v = start.get(1024..1536)?;
    let be16 = |at: usize| u64::from(u16::from_be_bytes([v[at], v[at + 1]]));
    let be32 = |at: usize| u64::from(u32::from_be_bytes([v[at], v[at + 1], v[at + 2], v[at + 3]]));
    match &v[0..2] {
        // An HFS wrapper round an HFS+ volume (drEmbedSigWord): its own free
        // count says nothing about the room inside.
        b"BD" if &v[124..126] == b"H+" => None,
        // drAlBlkSiz and drFreeBks of the Master Directory Block.
        b"BD" => Some(be32(20) * be16(34)),
        // blockSize and freeBlocks of the HFS+ volume header.
        b"H+" | b"HX" => Some(be32(40) * be32(48)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../tests/unit/hfs.rs"]
mod tests;
