use super::*;

/// The way taken on a filesystem without hard links.
#[test]
fn a_file_made_meanwhile_is_never_replaced() {
    let dir = std::env::temp_dir();
    let temp = Temp::folder(&dir).unwrap();
    let (from, to) = (temp.path.join("from"), temp.path.join("to"));
    fs::write(&from, "ours").unwrap();
    fs::write(&to, "theirs").unwrap();
    let error = claim_and_move(&from, &to).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&to).unwrap(), b"theirs");
    fs::remove_file(&to).unwrap();
    claim_and_move(&from, &to).unwrap();
    assert_eq!(fs::read(&to).unwrap(), b"ours");
}

#[test]
fn a_move_that_fails_leaves_no_empty_claim() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let to = dir.path.join("disk");
    assert!(claim_and_move(&dir.path.join("gone"), &to).is_err());
    assert!(!occupied(&to));
}

/// The lock sits beside the file itself, however it is named.
#[test]
fn a_path_leads_to_the_file_itself() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let real = dir.path.canonicalize().unwrap().join("real");
    ensure_directory(&real.join("sub")).unwrap();
    assert!(real.join("sub").is_dir());
    std::os::unix::fs::symlink("real", dir.path.join("alias")).unwrap();
    assert_eq!(link_target(&dir.path.join("alias/disk")), real.join("disk"));
    let here = Path::new(".").canonicalize().unwrap();
    assert_eq!(link_target(Path::new("disk")), here.join("disk"));
    assert_eq!(parent(Path::new("disk")), Path::new("."));
    assert_eq!(parent(Path::new("a/disk")), Path::new("a"));
}

#[test]
fn random_bytes_differ_each_time() {
    assert_ne!(random_bytes::<16>().unwrap(), random_bytes::<16>().unwrap());
}

/// Only a disk that reads blank may be initialised.
#[test]
fn blank_means_nothing_but_zeros_however_long_the_file() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let disk = dir.path.join("disk");
    for (bytes, blank) in [
        (Vec::new(), true),
        (vec![0; 200_000], true),
        ([vec![0; 200_000], vec![1]].concat(), false),
        ([vec![1], vec![0; 200_000]].concat(), false),
    ] {
        fs::write(&disk, &bytes).unwrap();
        assert_eq!(all_zero(&disk).unwrap(), blank, "{} bytes", bytes.len());
    }
    assert!(all_zero(&dir.path.join("gone")).is_err());
}

#[test]
fn the_same_contents_are_the_same_length_and_bytes() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let (a, b) = (dir.path.join("a"), dir.path.join("b"));
    let long = vec![7; 100_000];
    fs::write(&a, &long).unwrap();
    for (other, same) in [
        (long.clone(), true),
        (vec![7; 99_999], false),
        (vec![7; 100_001], false),
        ([vec![7; 99_999], vec![8]].concat(), false),
    ] {
        fs::write(&b, &other).unwrap();
        assert_eq!(same_contents(&a, &b), same, "{} bytes", other.len());
    }
    assert!(!same_contents(&a, &dir.path.join("gone")));
}

#[test]
fn the_head_of_a_file_and_bytes_in_hexadecimal() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let file = dir.path.join("file");
    fs::write(&file, "abc").unwrap();
    assert_eq!(head(&file, 2).unwrap(), b"ab");
    assert_eq!(head(&file, 9).unwrap(), b"abc");
    assert_eq!(hex(&[0, 10, 255]), "000aff");
}

#[test]
fn a_temporary_file_that_cannot_be_removed_is_named() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let temp = Temp::file(&dir.path).unwrap();
    assert_eq!(temp.remove(), None);
    // Gone already is as good as removed.
    assert_eq!(temp.remove(), None);
    // A folder in its place cannot be removed as a file.
    fs::create_dir(&temp.path).unwrap();
    let said = temp.remove().unwrap();
    assert!(said.contains(&*temp.path.to_string_lossy()), "{said}");
    // Or dropping it would say so again, in the middle of the test output.
    fs::remove_dir(&temp.path).unwrap();
}

/// Before either file is there, two spellings of one are still one.
#[test]
fn two_spellings_of_a_file_not_yet_there_are_the_same() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let real = dir.path.canonicalize().unwrap().join("real");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink("real", dir.path.join("alias")).unwrap();
    let same = |a: &Path, b: &Path| assert!(same_file(a, b), "{a:?} {b:?}");
    same(Path::new("new/disk"), Path::new("./new/disk"));
    same(
        Path::new("./new/disk"),
        &std::env::current_dir().unwrap().join("new/disk"),
    );
    same(&dir.path.join("alias/new/disk"), &real.join("new/disk"));
    assert!(!same_file(Path::new("new/disk"), Path::new("new/other")));
    assert!(!same_file(Path::new("new/disk"), Path::new("disk")));
}

/// A second name for the same file is not told by any path.
#[test]
fn a_hard_link_is_the_same_file() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let (one, two) = (dir.path.join("one"), dir.path.join("two"));
    fs::write(&one, "disk").unwrap();
    fs::hard_link(&one, &two).unwrap();
    assert!(same_file(&one, &two));
}

/// Without hard links the name is taken in one step, so that no empty file is
/// left to be found if the program is killed half way.
#[cfg(target_os = "linux")]
#[test]
fn a_file_put_in_place_is_never_there_empty() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let (from, to) = (dir.path.join("from"), dir.path.join("to"));
    fs::write(&from, "ours").unwrap();
    let folder = std::ffi::CString::new(dir.path.as_os_str().as_bytes()).unwrap();
    // SAFETY: a new descriptor, owned from here, and a path that ends in NUL.
    let mut events = unsafe {
        let fd = libc::inotify_init1(libc::IN_NONBLOCK);
        assert!(fd >= 0);
        let fd = OwnedFd::from_raw_fd(fd);
        assert!(libc::inotify_add_watch(fd.as_raw_fd(), folder.as_ptr(), libc::IN_CREATE) >= 0);
        File::from(fd)
    };
    without_hard_links(&from, &to, move_unless_there).unwrap();
    assert_eq!(fs::read(&to).unwrap(), b"ours");
    let created = events.read(&mut [0; 512]);
    assert!(created.is_err(), "a file was created before the move");
    fs::write(&from, "newer").unwrap();
    let error = without_hard_links(&from, &to, move_unless_there).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&to).unwrap(), b"ours");
}

/// Some filesystems cannot rename without replacing either.
#[test]
fn a_file_is_put_in_place_where_no_move_refuses_to_replace() {
    let cannot: fn(&Path, &Path) -> std::io::Result<()> =
        |_, _| Err(std::io::ErrorKind::Unsupported.into());
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let (from, to) = (dir.path.join("from"), dir.path.join("to"));
    fs::write(&from, "ours").unwrap();
    without_hard_links(&from, &to, cannot).unwrap();
    assert_eq!(fs::read(&to).unwrap(), b"ours");
    fs::write(&from, "newer").unwrap();
    let error = without_hard_links(&from, &to, cannot).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&to).unwrap(), b"ours");
    // A move that fails leaves no claim behind to pass for the file.
    let claimed = dir.path.join("claimed");
    without_hard_links(&dir.path.join("gone"), &claimed, cannot).unwrap_err();
    assert!(!occupied(&claimed));
}

/// A new shared disk is one large hole, and is known to be empty without
/// reading it through.
#[test]
fn a_disk_that_holds_nothing_at_all_is_not_read_through() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let disk = dir.path.join("disk");
    File::create(&disk).unwrap().set_len(1 << 34).unwrap();
    let began = std::time::Instant::now();
    assert!(all_zero(&disk).unwrap());
    assert!(began.elapsed().as_secs() < 3, "{:?}", began.elapsed());
}

/// A file that cannot be asked where its data starts, and reports no blocks,
/// is read: it is not zeros for all that.
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_cannot_say_is_read_through() {
    assert!(!all_zero(Path::new("/proc/version")).unwrap());
}
