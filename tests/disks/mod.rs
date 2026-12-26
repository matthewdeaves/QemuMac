//! A shared disk for the tests: made by hfsutils, or mounted by stand-ins.

use crate::common::{mac_disk, Sandbox};
use std::fs::{self, File};
use std::process::Command;

pub const DISK: &str = "home/shared/shared-disk.img";

/// A shared disk formatted by hfsutils, or None where hfsutils is not there.
pub fn hfs_box() -> Option<Sandbox> {
    let s = Sandbox::macos();
    let file = {
        fs::create_dir_all(s.path("home/shared")).unwrap();
        File::create(s.path(DISK)).unwrap()
    };
    file.set_len(4 << 20).unwrap();
    let done = Command::new("hformat")
        .args(["-l", "Shared"])
        .arg(s.path(DISK))
        .env("HOME", s.path("tmp"))
        .output();
    match done {
        Ok(o) if o.status.success() => Some(s),
        _ => {
            assert!(
                std::env::var_os("QEMUMAC_TEST_NEEDS_HFS").is_none(),
                "hfsutils is needed for this test"
            );
            eprintln!("skipped: no hfsutils");
            None
        }
    }
}

/// Run one of hfsutils' tools as the user of the sandbox, outside QemuMac.
pub fn hfs(s: &Sandbox, tool: &str, args: &[&std::ffi::OsStr]) {
    let done = Command::new(tool)
        .args(args)
        .env("HOME", s.path("user"))
        .output();
    assert!(done.unwrap().status.success(), "{tool}");
}

/// sudo, mount and mountpoint that only keep notes: the "mounted" disk is the
/// mount folder itself.
pub fn linux_box() -> Sandbox {
    let s = Sandbox::new();
    // This is the road for a computer without hfsutils.
    for tool in [
        "hmount", "hpwd", "humount", "hls", "hcopy", "hdel", "hrename",
    ] {
        let _ = fs::remove_file(s.path("tools").join(tool));
    }
    s.file(DISK, mac_disk());
    let root = s.root.display().to_string();
    s.stub(
        "mountpoint",
        &format!("#!/bin/sh\n[ -e '{root}/mounted' ]\n"),
    );
    s.stub(
        "sudo",
        &format!(
            r#"#!/bin/sh
# Asked first whether it would want a password, which changes nothing.
[ "$1" = -n ] && exit 0
echo "$*" >> '{root}/sudo.log'
case "$1" in
mount)
    [ -e '{root}/hup' ] && kill -HUP $PPID
    [ -e '{root}/mount-fails' ] && {{ cat '{root}/mount-fails' >&2; exit 32; }}
    eval "disk=\${{$(($# - 1))}}"
    case $disk in /*) ;; *) disk=$PWD/$disk ;; esac
    : > '{root}/mounted'
    mkdir -p '{root}/sys/loop0/loop'
    echo "$disk" > '{root}/sys/loop0/loop/backing_file'
    echo "/dev/loop0 {root}/mnt $(cat '{root}/kind' 2>/dev/null || echo hfsplus) $(cat '{root}/mode' 2>/dev/null || echo rw),relatime 0 0" > '{root}/table' ;;
umount)
    [ -e '{root}/umount-fails' ] && exit 1
    rm -rf '{root}/mounted' '{root}/sys/loop0' '{root}/table' ;;
esac
"#
        ),
    );
    s
}

/// Another disk is mounted where the shared one would be.
pub fn another_disk_mounted(s: &Sandbox) {
    fs::create_dir(s.path("mnt")).unwrap();
    s.file("mounted", "");
    s.file(
        "table",
        format!("/dev/sdz1 {} ext4 rw 0 0\n", s.text("mnt")),
    );
}

/// A volume of your own, made and left open by hfsutils.
pub fn your_volume(s: &Sandbox) {
    let other = s.path("other.img");
    File::create(&other).unwrap().set_len(1 << 20).unwrap();
    hfs(s, "hformat", &[other.as_os_str()]);
}
