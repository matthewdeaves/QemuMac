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
    assert_eq!(open_volumes("").unwrap(), []);
    let text = "1\nA\t12\t/a.img\t0\t:\nB\t-5\t/b c.img\t1\t:x:\n";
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
        assert_eq!(open_volumes(bad), None, "{bad:?}");
    }
}

#[test]
fn free_space() {
    let mut disk = vec![0u8; 1536];
    assert_eq!(free_bytes(&disk), None);
    disk[1024..1026].copy_from_slice(b"BD");
    disk[1044..1048].copy_from_slice(&4096u32.to_be_bytes());
    disk[1058..1060].copy_from_slice(&100u16.to_be_bytes());
    assert_eq!(free_bytes(&disk), Some(409_600));
    // A wrapper round HFS+ says nothing about what is free inside.
    disk[1148..1150].copy_from_slice(b"H+");
    assert_eq!(free_bytes(&disk), None);
    disk[1024..1026].copy_from_slice(b"H+");
    disk[1064..1068].copy_from_slice(&512u32.to_be_bytes());
    disk[1072..1076].copy_from_slice(&3u32.to_be_bytes());
    assert_eq!(free_bytes(&disk), Some(1536));
    disk[1064..1068].copy_from_slice(&0x0102_0304u32.to_be_bytes());
    disk[1072..1076].copy_from_slice(&2u32.to_be_bytes());
    assert_eq!(free_bytes(&disk), Some(0x0204_0608));
    assert_eq!(free_bytes(&disk[..1500]), None);
}

#[test]
fn the_resource_fork_size_as_hls_prints_it() {
    let line = b"f  APPL/TEST       300         0 Jan  1  1904 :App\n";
    assert_eq!(resource_fork(line), Some(300));
    // Type and creator are MacRoman, and may hold spaces.
    let odd = b"fi \xc4 AB/\xa5 7          0        12 Dec 25 01:49 :a: b\n";
    assert_eq!(resource_fork(odd), Some(0));
    assert_eq!(
        resource_fork(b"d         0 items  Jan  1  1904 :F:\n"),
        None
    );
    assert_eq!(
        resource_fork(b"hls: \":x\": no such file or directory\n"),
        None
    );
    assert_eq!(resource_fork(b""), None);
}

#[test]
fn only_a_plain_standard_volume_is_for_hfsutils() {
    let mut start = vec![0u8; 1536];
    assert!(!is_standard(&start));
    start[1024..1026].copy_from_slice(b"H+");
    assert!(!is_standard(&start));
    start[1024..1026].copy_from_slice(b"BD");
    assert!(is_standard(&start));
    start[1148..1150].copy_from_slice(b"H+");
    assert!(!is_standard(&start), "HFS wrapped round HFS+");
    assert!(!is_standard(&start[..1025]));
}
