use super::*;
use crate::files::Temp;

#[test]
fn a_second_start_is_told_who_has_the_disk() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let disk = dir.path.join("disk");
    let refused = || match DiskLock::take(&disk) {
        Err(Refused::Held(who)) => who,
        _ => panic!("not held"),
    };
    let held = DiskLock::take(&disk).ok().unwrap();
    let me = std::process::id();
    assert_eq!(refused(), format!("Process {me} has it."));
    fs::write(beside(&link_target(&disk), ".qemumac.lock"), "?").unwrap();
    let why = refused();
    assert!(why.starts_with("Something else has it (lock "), "{why}");
    drop(held);
    assert!(DiskLock::take(&disk).is_ok());
}

/// QEMU keeps the lock only if the descriptor stays open through `exec`.
#[test]
fn a_lock_to_be_kept_does_not_close_on_exec() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let lock = DiskLock::take(&dir.path.join("disk")).ok().unwrap();
    // SAFETY: reading the flags of our own descriptor.
    let flags = || unsafe { libc::fcntl(lock.file.as_raw_fd(), libc::F_GETFD) };
    assert_eq!(flags(), libc::FD_CLOEXEC);
    lock.keep_across_exec().unwrap();
    assert_eq!(flags(), 0);
}

#[test]
fn links_that_go_round_are_not_a_disk() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let (a, b) = (dir.path.join("a"), dir.path.join("b"));
    std::os::unix::fs::symlink(&b, &a).unwrap();
    std::os::unix::fs::symlink(&a, &b).unwrap();
    match DiskLock::take(&a) {
        Err(Refused::Unusable(why)) => assert!(why.contains("links"), "{why}"),
        _ => panic!("taken"),
    }
}
