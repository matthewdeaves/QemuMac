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
