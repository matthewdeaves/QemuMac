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
