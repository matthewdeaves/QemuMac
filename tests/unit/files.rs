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
