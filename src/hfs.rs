//! Reading what hfsutils and HFS volumes say, and the names they take. Pure.

use crate::fail::Result;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// A classic HFS name: no folders, at most 31 characters.
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.chars().any(char::is_control) {
        crate::fail!("'{name}' is not a file name on the shared disk");
    }
    if name.contains(['/', ':']) {
        crate::fail!("'{name}' is not a file name that can be copied: a Mac name has no ':', and a file on this computer has no '/'. list, put and get reach only the top of the disk, not inside folders: move a file out of its folder inside a VM, then give its name alone. If the Mac shows it with a slash, rename it inside a VM.");
    }
    if crate::macroman::composed(name).chars().count() > 31 {
        crate::fail!(
            "'{name}' is longer than the 31 characters Mac OS Standard (HFS) allows. Rename it."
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

/// The sizes of the resource and data forks in what `hls -ld` printed about a
/// file: "f  TYPE/CRTR  resource  data  date name". Type and creator are any
/// bytes.
pub fn fork_sizes(line: &[u8]) -> Option<(u64, u64)> {
    let sizes = std::str::from_utf8(line.get(12..)?.split(|b| *b == b':').next()?).ok()?;
    let mut sizes = sizes.split_whitespace().map(str::parse);
    Some((sizes.next()?.ok()?, sizes.next()?.ok()?))
}

/// One volume hfsutils has open.
#[derive(Debug, PartialEq, Eq)]
pub struct Open {
    pub path: PathBuf,
    pub current: bool,
}

/// ~/.hcwd: the number of the current volume, then a line for each, with
/// "name<tab>date<tab>path<tab>partition<tab>folder". The names are Mac OS
/// Roman and the path is the host's bytes, so it is read as bytes. None when it
/// is not in that form.
pub fn open_volumes(text: &[u8]) -> Option<Vec<Open>> {
    let number = |s: &[u8]| {
        let d = s.strip_prefix(b"-").unwrap_or(s);
        !d.is_empty() && d.iter().all(u8::is_ascii_digit)
    };
    let mut lines = text
        .strip_suffix(b"\n")
        .unwrap_or(text)
        .split(|&b| b == b'\n');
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
            let f: Vec<&[u8]> = line.split(|&b| b == b'\t').collect();
            let good = f.len() == 5
                && number(f[1])
                && !f[2].is_empty()
                && !f[3].is_empty()
                && f[3].iter().all(u8::is_ascii_digit);
            good.then(|| Open {
                path: OsStr::from_bytes(f[2]).into(),
                current: i.to_string().as_bytes() == current,
            })
        })
        .collect()
}

/// How much of a volume, from its start, the readers here look at.
const START: u64 = 1536;

/// The start of a disk or of a volume on it: as much as the readers here need,
/// less only where the disk ends.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VolumeStart(Vec<u8>);

impl VolumeStart {
    /// `read` is told how many bytes to give.
    pub fn read(read: impl FnOnce(u64) -> Result<Vec<u8>>) -> Result<Self> {
        read(START).map(Self)
    }
}

/// A volume of Mac OS, or a disk partitioned by one.
pub fn is_mac_disk(VolumeStart(start): &VolumeStart) -> bool {
    start.starts_with(b"ER") || matches!(start.get(1024..1026), Some(b"BD" | b"H+" | b"HX"))
}

/// A Mac OS Standard volume, and where hfsutils finds it.
#[derive(Debug, PartialEq, Eq)]
pub struct Standard {
    /// The number hmount takes, on a disk with a partition map.
    pub partition: Option<u32>,
    /// How many HFS partitions the disk has.
    pub partitions: u32,
    /// The start of the volume.
    pub start: VolumeStart,
}

/// What a volume is, by the Mac's own names for the two file systems.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Kind {
    /// Mac OS Standard (HFS).
    Standard,
    /// Mac OS Extended (HFS+).
    Extended,
    /// Mac OS Extended inside a Mac OS Standard volume that holds only a note
    /// for Macs too old to read it.
    Wrapped,
    Other,
}

/// From the start of the volume.
fn kind_of(VolumeStart(start): &VolumeStart) -> Kind {
    match (start.get(1024..1026), start.get(1148..1150)) {
        (Some(b"BD"), Some(b"H+")) => Kind::Wrapped,
        (Some(b"BD"), _) => Kind::Standard,
        (Some(b"H+" | b"HX"), _) => Kind::Extended,
        _ => Kind::Other,
    }
}

/// The volume a command would mean: a Mac OS Standard one where the disk has
/// it, else the first of another kind, whole disk or partition.
pub fn volume_kind(read: impl Fn(u64) -> VolumeStart) -> Kind {
    if standard_volume(&read).is_some() {
        return Kind::Standard;
    }
    let mut starts = hfs_partitions(&read, b"Apple_HFS");
    starts.push(0);
    let mut kinds = starts.into_iter().map(|at| kind_of(&read(at)));
    kinds.find(|k| *k != Kind::Other).unwrap_or(Kind::Other)
}

/// The volume that is the whole disk, or else the first such partition of an
/// Apple partition map, which Drive Setup writes. `read` gives the start of
/// what is
/// at an offset of the disk.
pub fn standard_volume(read: impl Fn(u64) -> VolumeStart) -> Option<Standard> {
    let first = read(0);
    if kind_of(&first) == Kind::Standard {
        return Some(Standard {
            partition: None,
            partitions: 1,
            start: first,
        });
    }
    // hmount counts the Apple_HFS entries, from 1.
    let starts = hfs_partitions(&read, b"Apple_HFS\0");
    let (partition, start) = (1..)
        .zip(&starts)
        .map(|(n, &at)| (n, read(at)))
        .find(|(_, start)| kind_of(start) == Kind::Standard)?;
    Some(Standard {
        partition: Some(partition),
        partitions: u32::try_from(starts.len()).unwrap_or(u32::MAX),
        start,
    })
}

/// Where each partition of an Apple partition map starts whose type begins as
/// `kind` does. Linux and hfsutils both count this map in blocks of 512.
fn hfs_partitions(read: impl Fn(u64) -> VolumeStart, kind: &[u8]) -> Vec<u64> {
    const BLOCK: u64 = 512;
    let mut starts = Vec::new();
    if !read(0).0.starts_with(b"ER") {
        return starts;
    }
    let mut entries = 1;
    let mut block = 1;
    while block <= entries.min(64) {
        let VolumeStart(entry) = read(block * BLOCK);
        if !entry.starts_with(b"PM") {
            break;
        }
        entries = u64::from(long(&entry, 4).unwrap_or(0));
        if entry.get(48..48 + kind.len()) == Some(kind) {
            starts.extend(long(&entry, 8).map(|b| u64::from(b) * BLOCK));
        }
        block += 1;
    }
    starts
}

fn long(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn short(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

/// The start of the volume that Linux mounts from a disk: the whole
/// disk or its first Apple_HFS partition, and inside an HFS wrapper the HFS+
/// volume.
pub fn linux_volume(read: impl Fn(u64) -> VolumeStart) -> Option<VolumeStart> {
    let at = if read(0).0.starts_with(b"ER") {
        // Linux takes Apple_HFSX too.
        *hfs_partitions(&read, b"Apple_HFS").first()?
    } else {
        0
    };
    let start = read(at);
    Some(match embedded(&start) {
        Some(inside) => read(at + inside),
        None => start,
    })
}

/// How far into a wrapper its HFS+ volume starts: drAlBlSt, in sectors, and
/// then the first block of drEmbedExtent, in blocks of drAlBlkSiz.
fn embedded(VolumeStart(start): &VolumeStart) -> Option<u64> {
    let v = start.get(1024..1536)?;
    if &v[..2] != b"BD" || &v[124..126] != b"H+" {
        return None;
    }
    Some(u64::from(short(v, 28)?) * 512 + u64::from(short(v, 126)?) * u64::from(long(v, 20)?))
}

/// Why Linux mounts an HFS+ volume read-only, as its header says.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ReadOnly {
    Unclean { journaled: bool },
    Locked,
    Journaled,
}

/// The attributes of an HFS+ volume header, in the order Linux looks at them.
pub fn read_only_reason(VolumeStart(start): &VolumeStart) -> Option<ReadOnly> {
    const UNMOUNTED: u32 = 1 << 8;
    const INCONSISTENT: u32 = 1 << 11;
    const JOURNALED: u32 = 1 << 13;
    const LOCKED: u32 = 1 << 15;
    let v = start.get(1024..1536)?;
    if !matches!(&v[..2], b"H+" | b"HX") {
        return None;
    }
    let attributes = long(v, 4)?;
    let has = |bit| attributes & bit != 0;
    if !has(UNMOUNTED) || has(INCONSISTENT) {
        Some(ReadOnly::Unclean {
            journaled: has(JOURNALED),
        })
    } else if has(LOCKED) {
        Some(ReadOnly::Locked)
    } else {
        has(JOURNALED).then_some(ReadOnly::Journaled)
    }
}

/// Free bytes of an HFS or HFS+ volume, from the start of the volume. None for
/// anything else.
pub fn free_bytes(VolumeStart(start): &VolumeStart) -> Option<u64> {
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
