//! What a message about the shared disk says to do is done here, as printed.

mod common;
mod disks;
use common::find;
use disks::{another_disk_mounted, hfs, hfs_box, linux_box};
use std::fs::{self, File};

#[test]
fn releasing_as_advised_releases() {
    let Some(s) = hfs_box() else { return };
    s.file("file", "data");
    let ran = s.run(&["shared", "mount"]).ok();
    // As typed by the one who mounted it, with their ~/.hcwd.
    for words in ["hcopy -r file :", "hls ", "hcopy -r :file ."] {
        s.shell(&ran.advised(words)).ok();
    }
    s.shell(&ran.advised("hcopy -m")).ok();
    s.shell(&ran.advised("shared release")).ok();
    s.run(&["shared", "mount"]).ok();
}

#[test]
fn what_a_mounted_disk_says_to_run_runs() {
    let s = linux_box();
    s.file("mnt/f", "data");
    let ran = s.run(&["shared", "mount"]).ok();
    s.shell(&ran.advised("shared release")).ok();
    let get = ran.advised("shared get NAME").replace("NAME", "f");
    s.shell(&get).ok();
    assert_eq!(s.read("f"), b"data");
}

#[test]
fn a_file_in_the_way_of_get_is_stepped_around_as_advised() {
    let Some(s) = hfs_box() else { return };
    s.file("my f", "theirs");
    s.run(&["shared", "put", "my f"]).ok();
    s.file("my f", "mine");
    let ran = s.run(&["shared", "get", "my f"]).failed("left alone");
    let get = ran.advised("shared get");
    // There is no such folder yet, and that is said.
    s.shell(&get)
        .failed("There is no folder")
        .never("shared needs one of");
    fs::create_dir(s.path("OTHER_FOLDER")).unwrap();
    s.shell(&get).ok();
    assert_eq!(s.read("OTHER_FOLDER/my f"), b"theirs");
    assert_eq!(s.read("my f"), b"mine");
}

#[test]
fn a_folder_packed_as_advised_is_copied() {
    let Some(s) = hfs_box() else { return };
    if find("zip").is_none() {
        eprintln!("skipped: no zip");
        return;
    }
    s.file("my folder/a", "x");
    let ran = s.run(&["shared", "put", "my folder"]).failed("is a folder");
    s.shell(&ran.advised("zip -r")).ok();
    s.shell(&ran.advised("shared put")).ok();
    s.run(&["shared", "list"]).ok().says("folder.zip");
}

#[test]
fn your_hfsutils_volume_is_released_as_advised() {
    let Some(s) = hfs_box() else { return };
    let other = s.path("other.img");
    File::create(&other).unwrap().set_len(1 << 20).unwrap();
    hfs(&s, "hformat", &[other.as_os_str()]);
    let ran = s.run(&["shared", "mount"]).failed("already has a volume");
    s.shell(&ran.advised("humount")).ok();
    s.run(&["shared", "mount"]).ok();
}

#[test]
fn a_broken_hcwd_is_moved_away_as_advised() {
    let Some(s) = hfs_box() else { return };
    s.file("user/.hcwd", "not a number\n");
    let ran = s.run(&["shared", "list"]).failed("Move it away with");
    s.shell(&ran.advised("mv ~/.hcwd")).ok();
    s.run(&["shared", "list"]).ok();
}

#[test]
fn another_disks_mount_is_unmounted_as_advised() {
    let s = linux_box();
    another_disk_mounted(&s);
    let ran = s.run(&["shared", "mount"]).failed("was left alone");
    s.shell(&ran.advised("sudo umount")).ok();
    s.run(&["shared", "mount"]).ok();
}
