use super::*;

#[test]
fn names_the_shared_disk_takes() {
    for good in ["a", "Game?", "st*r", "-dash", "café", &"x".repeat(31)] {
        check_name(good).expect(good);
    }
    for bad in ["", ".", "..", "a/b", "a:b", "a\nb", &"x".repeat(32)] {
        assert!(check_name(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn patterns_are_escaped_for_hfsutils() {
    assert_eq!(path_of(b"a b"), b":a b");
    assert_eq!(path_of(b"br[1]{a}*?\\"), b":br\\[1\\]\\{a\\}\\*\\?\\\\");
}

#[test]
fn what_hls_says() {
    assert_eq!(entry_of(":name\n"), Some(Entry::File));
    assert_eq!(entry_of(":name:\n"), Some(Entry::Folder));
    assert_eq!(entry_of(":\n"), Some(Entry::File));
    assert_eq!(
        entry_of("hls: \":x\": no such file or directory\n"),
        Some(Entry::None)
    );
    assert_eq!(entry_of("hls: no volume is current\n"), None);
    assert_eq!(entry_of(""), None);
}

#[test]
fn the_list_of_open_volumes() {
    assert_eq!(open_volumes(b"").unwrap(), []);
    let text = b"1\nA\t12\t/a.img\t0\t:\nB\t-5\t/b c.img\t1\t:x:\n";
    let open = open_volumes(text).unwrap();
    assert_eq!(open.len(), 2);
    assert_eq!(
        open[1],
        Open {
            path: "/b c.img".into(),
            current: true
        }
    );
    assert!(!open[0].current);
    for bad in [
        "x\n",
        "0\nA\t1\t/a\t0\n",
        "0\nA\tx\t/a\t0\t:\n",
        "0\nA\t1\t\t0\t:\n",
    ] {
        assert_eq!(open_volumes(bad.as_bytes()), None, "{bad:?}");
    }
}

#[test]
fn free_space() {
    let mut disk = vec![0u8; 1536];
    assert_eq!(free_bytes(&start_of(&disk)), None);
    disk[1024..1026].copy_from_slice(b"BD");
    disk[1044..1048].copy_from_slice(&4096u32.to_be_bytes());
    disk[1058..1060].copy_from_slice(&100u16.to_be_bytes());
    assert_eq!(free_bytes(&start_of(&disk)), Some(409_600));
    // A wrapper round HFS+ says nothing about what is free inside.
    disk[1148..1150].copy_from_slice(b"H+");
    assert_eq!(free_bytes(&start_of(&disk)), None);
    disk[1024..1026].copy_from_slice(b"H+");
    disk[1064..1068].copy_from_slice(&512u32.to_be_bytes());
    disk[1072..1076].copy_from_slice(&3u32.to_be_bytes());
    assert_eq!(free_bytes(&start_of(&disk)), Some(1536));
    disk[1064..1068].copy_from_slice(&0x0102_0304u32.to_be_bytes());
    disk[1072..1076].copy_from_slice(&2u32.to_be_bytes());
    assert_eq!(free_bytes(&start_of(&disk)), Some(0x0204_0608));
    assert_eq!(free_bytes(&start_of(&disk[..1500])), None);
}

#[test]
fn the_fork_sizes_as_hls_prints_them() {
    let line = b"f  APPL/TEST       300         0 Jan  1  1904 :App\n";
    assert_eq!(fork_sizes(line), Some((300, 0)));
    // Type and creator are MacRoman, and may hold spaces.
    let odd = b"fi \xc4 AB/\xa5 7          0        12 Dec 25 01:49 :a: b\n";
    assert_eq!(fork_sizes(odd), Some((0, 12)));
    assert_eq!(fork_sizes(b"d         0 items  Jan  1  1904 :F:\n"), None);
    assert_eq!(
        fork_sizes(b"hls: \":x\": no such file or directory\n"),
        None
    );
    assert_eq!(fork_sizes(b""), None);
}

#[test]
fn the_four_kinds_of_volume() {
    let mut start = vec![0u8; 1536];
    let kind = |disk: &[u8]| volume_kind(reads(disk));
    assert_eq!(kind(&start), Kind::Other);
    for plus in [b"H+", b"HX"] {
        start[1024..1026].copy_from_slice(plus);
        assert_eq!(kind(&start), Kind::Extended);
    }
    start[1024..1026].copy_from_slice(b"BD");
    assert_eq!(kind(&start), Kind::Standard);
    start[1148..1150].copy_from_slice(b"H+");
    assert_eq!(kind(&start), Kind::Wrapped);
    assert_eq!(kind(&start[..1025]), Kind::Other);
    // In a partition too, and a Standard one is taken before the others.
    let map = ("Apple_partition_map", b"\0\0");
    let (hfs, plus) = (("Apple_HFS", b"BD"), ("Apple_HFS", b"H+"));
    let cased = ("Apple_HFSX", b"HX");
    assert_eq!(kind(&partitioned(&[map, plus])), Kind::Extended);
    assert_eq!(kind(&partitioned(&[map, cased])), Kind::Extended);
    assert_eq!(kind(&partitioned(&[map, plus, hfs])), Kind::Standard);
    assert_eq!(kind(&partitioned(&[map])), Kind::Other);
    let mut wrapped = partitioned(&[map, hfs]);
    set(&mut wrapped, 24 * 512 + 1148, b"H+");
    assert_eq!(kind(&wrapped), Kind::Wrapped);
}

fn start_of(bytes: &[u8]) -> VolumeStart {
    VolumeStart(bytes.to_vec())
}

/// A disk of 512-byte blocks, read the way the program reads one.
fn reads(disk: &[u8]) -> impl Fn(u64) -> VolumeStart + '_ {
    |at| {
        let at = usize::try_from(at).unwrap().min(disk.len());
        start_of(&disk[at..(at + 1536).min(disk.len())])
    }
}

/// A disk with a partition map: each entry's type, and what its volume starts
/// with.
fn partitioned(entries: &[(&str, &[u8; 2])]) -> Vec<u8> {
    let mut disk = vec![0u8; (16 + 8 * entries.len()) * 512];
    disk[..2].copy_from_slice(b"ER");
    for (i, (kind, signature)) in entries.iter().enumerate() {
        let start = 16 + 8 * i;
        let entry = &mut disk[(i + 1) * 512..];
        entry[..2].copy_from_slice(b"PM");
        let count = u32::try_from(entries.len()).unwrap();
        entry[4..8].copy_from_slice(&count.to_be_bytes());
        entry[8..12].copy_from_slice(&u32::try_from(start).unwrap().to_be_bytes());
        entry[48..48 + kind.len()].copy_from_slice(kind.as_bytes());
        disk[start * 512 + 1024..][..2].copy_from_slice(*signature);
    }
    disk
}

fn found(disk: &[u8]) -> Option<(Option<u32>, u32)> {
    standard_volume(reads(disk)).map(|v| (v.partition, v.partitions))
}

#[test]
fn the_standard_volume_of_a_disk() {
    let mut whole = vec![0u8; 1536];
    assert_eq!(found(&whole), None);
    whole[1024..1026].copy_from_slice(b"BD");
    assert_eq!(found(&whole), Some((None, 1)));
    let map = ("Apple_partition_map", b"\0\0");
    let hfs = ("Apple_HFS", b"BD");
    let plus = ("Apple_HFS", b"H+");
    assert_eq!(found(&partitioned(&[map, hfs])), Some((Some(1), 1)));
    // Numbered as hmount counts them: among the HFS partitions alone.
    let free = ("Apple_Free", b"BD");
    assert_eq!(
        found(&partitioned(&[map, free, plus, hfs])),
        Some((Some(2), 2))
    );
    assert_eq!(found(&partitioned(&[map, hfs, hfs])), Some((Some(1), 2)));
    assert_eq!(found(&partitioned(&[map, plus])), None);
    assert_eq!(found(b"ER"), None);
}

fn set(disk: &mut [u8], at: usize, bytes: &[u8]) {
    disk[at..at + bytes.len()].copy_from_slice(bytes);
}

#[test]
fn the_volume_linux_would_mount() {
    let (map, free) = (("Apple_partition_map", b"\0\0"), ("Apple_Free", b"BD"));
    let (hfs, plus) = (("Apple_HFS", b"BD"), ("Apple_HFS", b"H+"));
    let disk = partitioned(&[map, plus, free, hfs]);
    assert_eq!(
        hfs_partitions(reads(&disk), b"Apple_HFS"),
        [24 * 512, 40 * 512]
    );
    assert!(hfs_partitions(reads(&[0; 2048]), b"Apple_HFS").is_empty());
    let found = linux_volume(reads(&disk)).unwrap();
    assert_eq!(&found.0[1024..1026], b"H+", "the first of them");
    assert_eq!(linux_volume(reads(&partitioned(&[map, free]))), None);
    // Linux takes a case-sensitive one too; hmount does not count it.
    let cased = ("Apple_HFSX", b"HX");
    let disk = partitioned(&[map, cased]);
    assert_eq!(&linux_volume(reads(&disk)).unwrap().0[1024..1026], b"HX");
    let both = partitioned(&[map, cased, hfs]);
    assert_eq!(standard_volume(reads(&both)).unwrap().partition, Some(1));
    // HFS+ inside a Mac OS Standard wrapper: blocks of 1024 from sector 4,
    // and the volume three blocks in.
    let mut wrapped = vec![0u8; 16384];
    set(&mut wrapped, 1024, b"BD");
    set(&mut wrapped, 1024 + 20, &1024u32.to_be_bytes());
    set(&mut wrapped, 1024 + 28, &4u16.to_be_bytes());
    set(&mut wrapped, 1024 + 124, b"H+");
    set(&mut wrapped, 1024 + 126, &3u16.to_be_bytes());
    set(&mut wrapped, 4 * 512 + 3 * 1024 + 1024, b"HX");
    let found = linux_volume(reads(&wrapped)).unwrap();
    assert_eq!(&found.0[1024..1026], b"HX");
    // A plain Standard volume is itself.
    set(&mut wrapped, 1024 + 124, &[0, 0]);
    assert_eq!(&linux_volume(reads(&wrapped)).unwrap().0[1024..1026], b"BD");
}

#[test]
fn why_linux_would_only_read_it() {
    let with = |signature: &[u8], attributes: u32| {
        let mut start = vec![0u8; 1536];
        set(&mut start, 1024, signature);
        set(&mut start, 1028, &attributes.to_be_bytes());
        read_only_reason(&start_of(&start))
    };
    let (unmounted, inconsistent, journaled, locked) = (1 << 8, 1 << 11, 1 << 13, 1 << 15);
    let unclean = |journaled| Some(ReadOnly::Unclean { journaled });
    assert_eq!(with(b"H+", unmounted), None);
    assert_eq!(with(b"H+", 0), unclean(false));
    assert_eq!(with(b"HX", journaled), unclean(true));
    assert_eq!(with(b"H+", unmounted | inconsistent), unclean(false));
    assert_eq!(with(b"H+", unmounted | locked), Some(ReadOnly::Locked));
    assert_eq!(
        with(b"HX", unmounted | journaled),
        Some(ReadOnly::Journaled)
    );
    assert_eq!(with(b"BD", 0), None);
    assert_eq!(read_only_reason(&start_of(&[0; 100])), None);
}
