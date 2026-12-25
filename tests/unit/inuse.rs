use super::*;
use crate::files::Temp;

/// Only a disk that is not there is free without asking anyone.
#[test]
fn only_a_disk_that_is_not_there_is_free_unasked() {
    let dir = Temp::folder(&std::env::temp_dir()).unwrap();
    let host = Host::detect().unwrap();
    assert_eq!(disk_use(&host, &dir.path.join("gone")), Use::Free);
    let round = dir.path.join("round");
    std::os::unix::fs::symlink("round", &round).unwrap();
    for disk in [round, dir.path.clone()] {
        assert!(
            matches!(disk_use(&host, &disk), Use::Unknown(_)),
            "{disk:?}"
        );
    }
}

#[test]
fn every_holder_lsof_lists_is_named() {
    assert_eq!(
        holders("p12\ncqemu-system-ppc\nf3\np34\nchfsd\nf7\n"),
        "qemu-system-ppc (pid 12) and hfsd (pid 34)"
    );
    assert_eq!(holders(""), "");
}
