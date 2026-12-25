//! The shared disk: with real hfsutils (the macOS way, which runs on Linux too)
//! and with stand-ins for sudo and mount (the Linux way).

mod common;
use common::{mac_disk, Sandbox};
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::{Duration, Instant};

const DISK: &str = "home/shared/shared-disk.img";

/// A shared disk formatted by hfsutils, or None where hfsutils is not there.
fn hfs_box() -> Option<Sandbox> {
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

/// The same with a partition map and one HFS partition, as Drive Setup makes a
/// disk.
fn partitioned_box() -> Option<Sandbox> {
    let s = hfs_box()?;
    let blocks: u32 = 8192;
    let mut disk = vec![0u8; blocks as usize * 512];
    disk[..2].copy_from_slice(b"ER");
    disk[2..4].copy_from_slice(&512u16.to_be_bytes());
    let entries = [
        (1u32, 63, "Apple_partition_map"),
        (64, blocks - 64, "Apple_HFS"),
    ];
    for (i, (start, size, kind)) in entries.into_iter().enumerate() {
        let entry = &mut disk[(i + 1) * 512..(i + 2) * 512];
        entry[..2].copy_from_slice(b"PM");
        for (at, value) in [(4, 2), (8, start), (12, size), (84, size), (88, 0x33)] {
            entry[at..at + 4].copy_from_slice(&u32::to_be_bytes(value));
        }
        entry[48..48 + kind.len()].copy_from_slice(kind.as_bytes());
    }
    s.file(DISK, disk);
    let done = Command::new("hformat")
        .arg(s.path(DISK))
        .arg("1")
        .env("HOME", s.path("tmp"))
        .output();
    assert!(done.unwrap().status.success(), "hformat of a partition");
    Some(s)
}

/// hfsutils has nothing open: ~/.hcwd is absent or names no volume.
fn released(s: &Sandbox) -> bool {
    match fs::read_to_string(s.path("user/.hcwd")) {
        Ok(text) => !text.contains('\t'),
        Err(_) => true,
    }
}

#[test]
fn hfs_put_list_get() {
    let Some(s) = hfs_box() else { return };
    s.file("Read Me", "one");
    s.run(&["shared", "put", "Read Me"])
        .ok()
        .says("Copied to the shared disk: Read Me");
    assert!(released(&s));
    s.run(&["shared", "put", "Read Me"])
        .ok()
        .says("already on the shared disk");
    // One name to a line.
    s.run(&["shared", "list"]).ok().says("Read Me\n");
    fs::remove_file(s.path("Read Me")).unwrap();
    s.run(&["shared", "get", "Read Me"]).ok();
    assert_eq!(s.read("Read Me"), b"one");
    s.run(&["shared", "get", "Read Me"])
        .ok()
        .says("nothing was copied")
        .never("Copied from");
    assert!(released(&s));
}

#[test]
fn hfs_never_replaces_without_being_told() {
    let Some(s) = hfs_box() else { return };
    s.file("f", "first");
    s.run(&["shared", "put", "f"]).ok();
    s.file("f", "second");
    s.run(&["shared", "put", "f"]).failed("Pass --replace");
    s.run(&["shared", "put", "f", "-y"])
        .failed("Pass --replace");
    // Nor over a different file on this computer.
    s.run(&["shared", "get", "f"])
        .failed("left alone")
        .says("shared get f OTHER_FOLDER");
    assert_eq!(s.read("f"), b"second");
    s.run(&["shared", "put", "f", "--replace"]).ok();
    fs::remove_file(s.path("f")).unwrap();
    s.run(&["shared", "get", "f"]).ok();
    assert_eq!(s.read("f"), b"second");
}

#[test]
fn hfs_names_that_are_patterns_or_options() {
    let Some(s) = hfs_box() else { return };
    for name in ["a[1]?*", "-dash", "{x}"] {
        s.file(name, name);
        s.run(&["shared", "put", "--", name]).ok();
        fs::remove_file(s.path(name)).unwrap();
        s.run(&["shared", "get", "--", name]).ok();
        assert_eq!(s.read(name), name.as_bytes());
    }
    s.run(&["shared", "get", "a*"])
        .failed("Not on the shared disk");
}

#[test]
fn hfs_what_is_refused() {
    let Some(s) = hfs_box() else { return };
    s.file(&"n".repeat(32), "x");
    s.run(&["shared", "put", &"n".repeat(32)])
        .failed("31 characters");
    s.run(&["shared", "put", "tmp"]).failed("is a folder");
    s.run(&["shared", "put", "absent"]).failed("No such file");
    s.run(&["shared", "get", "a:b"]).failed("not a file name");
    s.run(&["shared", "get", "Read/Me"])
        .failed("rename it inside a VM");
    s.run(&["shared", "get", "absent"])
        .failed("Not on the shared disk");
    assert!(released(&s));
}

#[test]
fn hfs_full_disk_keeps_the_old_file_and_leaves_no_half() {
    let Some(s) = hfs_box() else { return };
    s.file("f", "small");
    s.run(&["shared", "put", "f"]).ok();
    s.file("f", vec![1u8; 5 << 20]);
    s.run(&["shared", "put", "f", "--replace"])
        .failed("Could not copy");
    assert!(released(&s));
    s.run(&["shared", "list"]).ok().never("partial");
    fs::remove_file(s.path("f")).unwrap();
    s.run(&["shared", "get", "f"]).ok();
    assert_eq!(s.read("f"), b"small");
}

#[test]
fn hfs_mount_and_release() {
    let Some(s) = hfs_box() else { return };
    s.run(&["shared", "release"]).ok().says("not open");
    s.run(&["shared", "mount"]).ok().says("hcopy -r");
    assert!(!released(&s));
    s.run(&["shared", "mount"]).failed("not free");
    // A VM started meanwhile runs without it.
    s.installed("p", &["ARCH=\"ppc\""]);
    s.run(&["run", "p"]).ok().says("is NOT attached");
    s.run(&["shared", "list"]).ok();
    assert!(!released(&s), "what you mounted stays mounted");
    s.run(&["shared", "release"]).ok().says("released");
    assert!(released(&s));
}

/// Run one of hfsutils' tools as the user of the sandbox, outside QemuMac.
fn hfs(s: &Sandbox, tool: &str, args: &[&std::ffi::OsStr]) {
    let done = Command::new(tool)
        .args(args)
        .env("HOME", s.path("user"))
        .output();
    assert!(done.unwrap().status.success(), "{tool}");
}

#[test]
fn hfs_volumes_of_yours_are_left_alone() {
    let Some(s) = hfs_box() else { return };
    let other = s.path("other.img");
    File::create(&other).unwrap().set_len(1 << 20).unwrap();
    hfs(&s, "hformat", &[other.as_os_str()]);
    let before = s.read("user/.hcwd");
    s.file("f", "x");
    s.run(&["shared", "put", "f"])
        .failed("already has a volume of yours open");
    s.run(&["shared", "release"]).ok().says("left as they are");
    // Nor is your current volume listed as if it were the shared disk.
    s.run(&["shared", "list"])
        .failed("already has a volume of yours open");
    assert_eq!(s.read("user/.hcwd"), before);
}

/// A Mac whose hmount will not open the disk.
fn hmount_refuses() -> Sandbox {
    let s = Sandbox::macos();
    s.stub("hmount", "#!/bin/sh\necho nope >&2; exit 1\n");
    s.stub("hpwd", "#!/bin/sh\nexit 1\n");
    for tool in ["humount", "hls", "hcopy", "hdel", "hrename"] {
        s.stub(tool, "#!/bin/sh\nexit 0\n");
    }
    s.file("f", "x");
    s
}

const USES: [&[&str]; 2] = [&["shared", "mount"], &["shared", "put", "f"]];

#[test]
fn a_blank_disk_is_the_only_one_to_be_initialised() {
    let s = hmount_refuses();
    for blank in [vec![0u8; 1 << 17], Vec::new()] {
        s.file(DISK, blank);
        for args in USES {
            s.run(args)
                .failed("not initialised yet")
                .says("initialise it there");
        }
    }
}

#[test]
fn a_disk_with_nothing_to_mount_is_refused_before_sudo_asks() {
    let s = Sandbox::new();
    s.stub("sudo", "#!/bin/sh\necho asked for a password >&2\nexit 1\n");
    s.stub("mountpoint", "#!/bin/sh\nexit 1\n");
    s.file(DISK, vec![0u8; 1 << 17]);
    s.file("f", "x");
    for args in ["mount", "list", "put f", "get a"] {
        let line = format!("shared {args}");
        s.run(&line.split(' ').collect::<Vec<_>>())
            .failed("not initialised yet")
            .never("password");
    }
}

#[test]
fn a_disk_that_holds_something_else_is_not_to_be_initialised() {
    let s = hmount_refuses();
    // Data at the start, and data only far from it.
    let mut far = vec![0u8; 1 << 18];
    far[200_000] = 1;
    for disk in [vec![7u8; 4096], far] {
        s.file(DISK, &disk);
        for args in USES {
            s.run(args)
                .failed("holds data but no Mac OS volume")
                .says("Do not initialise it")
                .never("not initialised");
        }
        assert_eq!(s.read(DISK), disk);
    }
    // A Mac volume that will not open is neither.
    s.file(DISK, mac_disk());
    for args in USES {
        s.run(args)
            .failed("Failed to mount the shared disk")
            .never("initialise");
    }
}

#[test]
fn a_disk_that_cannot_be_read_is_never_called_unformatted() {
    let s = hmount_refuses();
    s.file(DISK, mac_disk());
    let mode = |m| fs::set_permissions(s.path(DISK), fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    // Permissions do not stop root.
    if File::open(s.path(DISK)).is_err() {
        for args in USES {
            s.run(args)
                .failed("Could not read the shared disk")
                .says("do not initialise it")
                .never("not initialised");
        }
    }
    mode(0o600);
    // Not even its size can be asked for: that is not "there is no disk".
    s.file("shut/disk", mac_disk());
    let shut = |m| fs::set_permissions(s.path("shut"), fs::Permissions::from_mode(m)).unwrap();
    shut(0o000);
    if File::open(s.path("shut/disk")).is_err() {
        s.run(&["shared", "mount", "--disk", "shut/disk"])
            .failed("Could not read the shared disk")
            .never("not found");
    }
    shut(0o700);
}

#[test]
fn hfs_a_write_protected_disk_is_not_written_to() {
    let Some(s) = hfs_box() else { return };
    let mode = |m| fs::set_permissions(s.path(DISK), fs::Permissions::from_mode(m)).unwrap();
    mode(0o400);
    s.file("f", "x");
    if fs::OpenOptions::new()
        .write(true)
        .open(s.path(DISK))
        .is_err()
    {
        s.run(&["shared", "put", "f"])
            .failed("can only be read")
            .says("nothing was copied");
        assert!(released(&s));
        s.run(&["shared", "mount"]).ok().says("can only be read");
    }
    mode(0o600);
}

#[test]
fn hfs_a_folder_of_that_name_is_in_the_way() {
    let Some(s) = hfs_box() else { return };
    hfs(&s, "hmount", &[s.path(DISK).as_os_str()]);
    hfs(&s, "hmkdir", &["games".as_ref()]);
    hfs(&s, "humount", &[]);
    s.file("games", "x");
    for args in [&["shared", "put", "games"][..], &["shared", "get", "games"]] {
        s.run(args).failed("is a folder");
        assert!(released(&s));
    }
}

#[test]
fn a_copy_onto_the_disk_says_one_or_two_lines() {
    let lines = |ran: common::Ran| (ran.out + &ran.err).trim().lines().count();
    let s = linux_box();
    s.file("f", "x");
    for _ in 0..2 {
        let ran = s.run(&["shared", "put", "f"]).ok();
        let said = format!("{}{}", ran.out, ran.err);
        // The copy, and what a mount without hfsutils loses.
        assert!(said.contains("carries no resource forks"), "{said}");
        assert_eq!(lines(ran), 2, "{said}");
    }
    s.run(&["shared", "mount"]).ok();
    assert_eq!(lines(s.run(&["shared", "put", "f"]).ok()), 2);
    let Some(s) = hfs_box() else { return };
    s.file("f", "x");
    assert_eq!(
        lines(s.run(&["shared", "put", "f"]).ok().never("release")),
        1
    );
}

#[test]
fn linux_mount_is_asked_for_untranslated_messages() {
    let s = linux_box();
    let real = fs::read_to_string(s.path("bin/sudo")).unwrap();
    let german = "#!/bin/sh\n[ \"$1\" = mount ] && [ \"${LC_ALL:-}\" != C ] && { echo 'mount: Unbekannter Dateisystemtyp' >&2; exit 32; }\n";
    s.stub("sudo", &real.replacen("#!/bin/sh\n", german, 1));
    s.file("mount-fails", "mount: unknown filesystem type 'hfs'.\n");
    s.run_env(&[("LC_ALL", "de_DE.UTF-8")], &["shared", "mount"])
        .failed("linux-modules-extra");
}

#[test]
fn no_shared_disk_yet() {
    let s = Sandbox::new();
    s.file("f", "x");
    for args in [
        &["shared", "mount"][..],
        &["shared", "list"],
        &["shared", "put", "f"],
    ] {
        s.run(args).failed("Shared disk not found");
    }
    assert!(!s.exists(DISK));
}

// ---- Linux ---------------------------------------------------------------

/// sudo, mount and mountpoint that only keep notes: the "mounted" disk is the
/// mount folder itself.
fn linux_box() -> Sandbox {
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

fn sudo_log(s: &Sandbox) -> String {
    fs::read_to_string(s.path("sudo.log")).unwrap_or_default()
}

#[test]
fn linux_mount_and_release() {
    let s = linux_box();
    s.run(&["shared", "release"]).ok().says("not open");
    s.run(&["shared", "mount"])
        .ok()
        .says("read-write")
        .says("+ sudo mount -t hfsplus");
    assert!(s.exists("mounted"));
    // Whoever mounts it owns its files, and no more is asked of mount.
    // SAFETY: these cannot fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    assert_eq!(
        sudo_log(&s),
        format!(
            "-v\nmount -t hfsplus -o loop,rw,uid={uid},gid={gid} shared/shared-disk.img {}\n",
            s.text("mnt")
        )
    );
    s.run(&["shared", "mount"])
        .failed("already mounted")
        .says("shared release");
    s.run(&["shared", "release"]).ok();
    assert!(!s.exists("mounted"));
}

#[test]
fn linux_put_and_get_mount_and_release_by_themselves() {
    let s = linux_box();
    s.file("f", "payload");
    s.run(&["shared", "put", "f"]).ok();
    assert_eq!(s.read("mnt/f"), b"payload");
    assert_eq!(s.names("mnt"), ["f"]);
    assert!(!s.exists("mounted"));
    fs::remove_file(s.path("f")).unwrap();
    s.run(&["shared", "get", "f"]).ok();
    assert_eq!(s.read("f"), b"payload");
    assert!(!s.exists("mounted"));
    s.file("f", "other");
    s.run(&["shared", "put", "f", "-y"])
        .failed("Pass --replace");
    assert_eq!(s.read("mnt/f"), b"payload");
    assert!(!s.exists("mounted"), "released after a failure too");
    fs::create_dir(s.path("mnt/dir")).unwrap();
    s.file("dir", "x");
    s.run(&["shared", "put", "dir"]).failed("is a folder");
    s.run(&["shared", "get", "dir"]).failed("is a folder");
}

#[test]
fn linux_a_disk_you_mounted_stays_mounted() {
    let s = linux_box();
    s.run(&["shared", "mount"]).ok();
    s.file("f", "x");
    s.run(&["shared", "put", "f"]).ok().says("already mounted");
    assert!(s.exists("mounted"));
}

#[test]
fn linux_read_only_is_said_and_nothing_is_written() {
    let s = linux_box();
    s.file("mode", "ro");
    s.run(&["shared", "mount"]).ok().says("READ-ONLY");
    s.file("f", "x");
    s.run(&["shared", "put", "f"]).failed("mounted read-only");
    assert!(!s.exists("mnt/f"));
}

#[test]
fn linux_what_is_mounted_there_must_be_this_disk() {
    let s = linux_box();
    fs::create_dir(s.path("mnt")).unwrap();
    s.file("mounted", "");
    s.file(
        "table",
        format!("/dev/sdz1 {} ext4 rw 0 0\n", s.text("mnt")),
    );
    s.file("f", "x");
    for args in [
        &["shared", "release"][..],
        &["shared", "mount"],
        &["shared", "put", "f"],
    ] {
        s.run(args).failed("is not shared/shared-disk.img");
    }
    // Nothing listed for the mount point, only for another one.
    for table in ["", "/dev/sdz1 /elsewhere ext4 rw 0 0\n"] {
        s.file("table", table);
        s.run(&["shared", "release"])
            .failed("Cannot tell whether what is mounted");
    }
    assert_eq!(sudo_log(&s), "");
}

#[test]
fn linux_a_busy_disk_is_refused_before_the_password() {
    let s = linux_box();
    let open = File::open(s.path(DISK)).unwrap();
    s.run(&["shared", "mount"]).failed("not free");
    drop(open);
    s.file("sys/loop7/loop/backing_file", format!("{}\n", s.text(DISK)));
    s.run(&["shared", "mount"]).failed("not free");
    fs::remove_dir_all(s.path("sys/loop7")).unwrap();
    s.stub("lsof", "#!/bin/sh\nexit 2\n");
    s.run(&["shared", "mount"]).failed("Cannot tell whether");
    assert_eq!(sudo_log(&s), "");
}

#[test]
fn linux_a_disk_taken_while_the_password_was_asked_for() {
    let s = linux_box();
    let real = fs::read_to_string(s.path("bin/sudo")).unwrap();
    let attach = format!(
        "#!/bin/sh\nif [ \"$1\" = -v ]; then mkdir -p '{0}/sys/loop5/loop'; echo '{1}' > '{0}/sys/loop5/loop/backing_file'; fi\n",
        s.root.display(),
        s.text(DISK)
    );
    s.stub("sudo", &real.replacen("#!/bin/sh\n", &attach, 1));
    s.run(&["shared", "mount"]).failed("not free");
    assert!(!s.exists("mounted"));
}

#[test]
fn linux_failures_are_explained() {
    let s = linux_box();
    s.file("mount-fails", "mount: unknown filesystem type 'hfs'.\n");
    s.run(&["shared", "mount"]).failed("linux-modules-extra");
    fs::remove_file(s.path("mount-fails")).unwrap();
    s.file("umount-fails", "");
    s.file("f", "x");
    s.run(&["shared", "put", "f"])
        .failed("still open")
        .never("Copied to");
    s.run(&["shared", "release"]).failed("still mounted");
}

#[test]
fn linux_get_keeps_the_copy_when_the_release_fails() {
    let s = linux_box();
    s.file("mnt/g", "payload");
    s.file("umount-fails", "");
    s.run(&["shared", "get", "g"]).failed("still open");
    assert_eq!(s.read("g"), b"payload");
}

#[test]
fn linux_a_mount_point_with_a_space_is_recognised() {
    let s = linux_box();
    s.file("mounted", "");
    fs::create_dir(s.path("my mnt")).unwrap();
    s.file(
        "table",
        format!("/dev/sdz1 {}\\040mnt ext4 rw 0 0\n", s.text("my")),
    );
    let out = s
        .command(&["shared", "release"])
        .env("QEMUMAC_MOUNT_POINT", s.path("my mnt"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("is not shared/shared-disk.img"), "{err}");
}

/// One rule for what is typed or set in the shell: from the folder you are in,
/// as --disk. A path in a config file is from the QemuMac folder.
#[test]
fn a_relative_shared_disk_variable_is_from_the_current_folder_as_disk_is() {
    let s = linux_box();
    s.file("out/other.img", mac_disk());
    let out = s
        .command(&["shared", "mount"])
        .env("SHARED_DISK", "other.img")
        .current_dir(s.path("out"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(sudo_log(&s).contains("out/other.img"), "{err}");
}

/// Seconds of silence are taken for a hang, and interrupted.
#[test]
fn a_large_copy_is_said_before_it_is_made() {
    let s = linux_box();
    s.file("big", "");
    File::options()
        .write(true)
        .open(s.path("big"))
        .unwrap()
        .set_len(16 << 20)
        .unwrap();
    s.file("small", "x");
    s.run(&["shared", "put", "big"])
        .ok()
        .says("Copying 'big' (16 MB)...");
    s.run(&["shared", "put", "small"]).ok().never("Copying '");
}

#[test]
fn another_disk_is_named_in_the_printed_commands() {
    let s = linux_box();
    s.file("my disk.img", mac_disk());
    s.run(&["shared", "mount", "--disk", "my disk.img"])
        .ok()
        .says(&format!(
            "shared release --disk '{}'",
            s.text("my disk.img")
        ));
    s.run(&["shared", "release"])
        .failed("is not shared/shared-disk.img");
    s.run(&["shared", "release", "--disk", "my disk.img"]).ok();
}

#[test]
fn hfs_each_step_of_a_replacement_can_fail_without_loss() {
    for (tool, told) in [
        // Reading the old file back, to compare.
        ("hcopy", "so it was left alone"),
        ("hdel", "Could not replace 'x'"),
        ("hrename", "Could not rename the new copy"),
        ("hls", "Could not read the shared disk"),
    ] {
        let Some(s) = hfs_box() else { return };
        s.file("x", "old");
        s.run(&["shared", "put", "x"]).ok();
        s.file("x", "new");
        s.stub(tool, "#!/bin/sh\necho boom >&2; exit 1\n");
        s.run(&["shared", "put", "x", "--replace"]).failed(told);
        assert!(released(&s), "{tool}");
    }
}

#[test]
fn hfs_an_unfinished_copy_that_stays_is_named() {
    let Some(s) = hfs_box() else { return };
    s.file("x", "data");
    let hcopy = s.text("tools/hcopy");
    s.stub("hdel", "#!/bin/sh\nexit 1\n");
    // Nothing was written, so nothing is left to name.
    s.stub("hcopy", "#!/bin/sh\nexit 1\n");
    s.run(&["shared", "put", "x"])
        .failed("is it full?")
        .never("could not be removed");
    s.stub("hcopy", &format!("#!/bin/sh\n'{hcopy}' \"$@\"\nexit 1\n"));
    s.run(&["shared", "put", "x"])
        .failed("is it full?")
        .says("could not be removed from the shared disk: .partial-");
    assert!(released(&s));
}

#[test]
fn hfs_accented_names_are_written_as_the_mac_writes_them() {
    let Some(s) = hfs_box() else { return };
    s.file("Café ƒ", "one");
    s.run(&["shared", "put", "Café ƒ"]).ok();
    let disk = s.read(DISK);
    assert!(disk.windows(6).any(|w| w == b"Caf\x8e \xc4"));
    s.run(&["shared", "list"]).ok().says("Café ƒ");
    fs::remove_file(s.path("Café ƒ")).unwrap();
    s.run(&["shared", "get", "Café ƒ"]).ok();
    assert_eq!(s.read("Café ƒ"), b"one");
    // The name as macOS may hand it out: letter and accent apart.
    s.file("Cafe\u{301} ƒ", "one");
    s.run(&["shared", "put", "Cafe\u{301} ƒ"])
        .ok()
        .says("already on the shared disk");
    s.file("日本", "x");
    s.run(&["shared", "put", "日本"]).failed("cannot hold");
    assert!(released(&s));
}

/// What the listing says when hfsutils already has this disk open.
#[test]
fn hfs_a_listing_that_fails_is_a_failure() {
    let Some(s) = hfs_box() else { return };
    s.run(&["shared", "mount"]).ok();
    s.stub("hls", "#!/bin/sh\nexit 1\n");
    s.run(&["shared", "list"]).failed("Could not list");
}

/// `ls` escapes what is not ASCII when it writes to a terminal in the C locale,
/// so a piped listing would not show the fault.
#[test]
fn linux_accented_names_are_listed_as_they_are_at_a_terminal() {
    let s = linux_box();
    s.file("mnt/Caf\u{e9}' menu", "x");
    s.file("mnt/Icon\r", "x");
    let said = on_screen(&s, &["shared", "list"]);
    assert!(said.contains("Caf\u{e9}' menu"), "{said:?}");
    assert!(said.contains("Icon?"), "{said:?}");
}

/// All that reaches the screen of a user at a terminal.
fn on_screen(s: &Sandbox, args: &[&str]) -> String {
    let (main, side) = common::terminal();
    let mut command = s.command(args);
    command.stdout(side.try_clone().unwrap()).stderr(side);
    let mut child = command.spawn().unwrap();
    // It holds the other end, which must close for the reading to end.
    drop(command);
    let mut said = Vec::new();
    // Reading ends in an error, not at a length of nothing, on Linux.
    let _ = File::from(main).read_to_end(&mut said);
    assert!(child.wait().unwrap().success());
    String::from_utf8_lossy(&said).into_owned()
}

#[test]
// macOS will not make a file whose name is not UTF-8, as this one must.
#[cfg(target_os = "linux")]
fn linux_names_suit_the_volume() {
    use std::os::unix::ffi::OsStringExt;
    let s = linux_box();
    s.file("Café", "x");
    // HFS+ takes the name as it is.
    s.run(&["shared", "put", "Café"]).ok();
    assert_eq!(s.names("mnt"), ["Café"]);
    fs::remove_file(s.path("mnt/Café")).unwrap();
    // Mac OS Standard, mounted as it comes, takes Mac OS Roman bytes.
    s.file("kind", "hfs");
    s.run(&["shared", "put", "Café"]).ok();
    let raw = std::ffi::OsString::from_vec(b"Caf\x8e".to_vec());
    assert_eq!(fs::read(s.path("mnt").join(raw)).unwrap(), b"x");
    s.run(&["shared", "list"]).ok().says("Café");
    fs::remove_file(s.path("Café")).unwrap();
    s.run(&["shared", "get", "Café"]).ok();
    assert_eq!(s.read("Café"), b"x");
}

#[test]
fn a_hangup_ignored_by_nohup_stays_ignored() {
    use std::os::unix::process::CommandExt;
    let s = linux_box();
    s.file("f", "x");
    s.file("hup", "");
    s.run(&["shared", "put", "f"]).failed("");
    assert!(!s.exists("mnt/f") && !s.exists("mounted"));
    let mut command = s.command(&["shared", "put", "f"]);
    // SAFETY: only sets a signal to be ignored in the child.
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            Ok(())
        })
    };
    let out = command.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(s.read("mnt/f"), b"x");
}

#[test]
fn ctrl_c_at_a_question_ends_it_and_releases_the_disk() {
    use std::io::Read;
    let s = linux_box();
    s.file("f", "old");
    s.run(&["shared", "put", "f"]).ok();
    s.file("f", "new");
    let (_keyboard, screen) = common::terminal();
    let mut child = s
        .command(&["shared", "put", "f"])
        .stdin(screen)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut errors = child.stderr.take().unwrap();
    let mut said = Vec::new();
    while !String::from_utf8_lossy(&said).contains("Replace it?") {
        let mut byte = [0];
        errors.read_exact(&mut byte).expect("the question");
        said.push(byte[0]);
    }
    // SAFETY: our own child.
    unsafe { libc::kill(child.id().cast_signed(), libc::SIGINT) };
    let mut status = None;
    for _ in 0..100 {
        status = child.try_wait().unwrap();
        if status.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = child.kill();
    assert_eq!(status.expect("Ctrl-C was ignored").code(), Some(130));
    assert_eq!(s.read("mnt/f"), b"old");
    assert!(!s.exists("mounted"));
}

/// Another command is copying to or from the disk: releasing it would cut that
/// copy short.
fn release_waits_its_turn(s: &Sandbox) {
    s.run(&["shared", "mount"]).ok();
    let copying = File::create(s.path(&format!("{DISK}.qemumac.lock"))).unwrap();
    // SAFETY: flock on a descriptor that is open here.
    assert_eq!(
        unsafe { libc::flock(copying.as_raw_fd(), libc::LOCK_EX) },
        0
    );
    s.run(&["shared", "release"])
        .failed("The shared disk is in use");
    drop(copying);
    // A test on another thread that is starting a program holds a copy of the
    // lock's descriptor until the program has replaced it, so wait.
    let deadline = Instant::now() + Duration::from_secs(10);
    let ran = loop {
        let ran = s.run(&["shared", "release"]);
        if ran.code == 0 || Instant::now() > deadline {
            break ran;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    ran.ok().says("released");
}

#[test]
fn linux_release_does_not_cut_a_copy_short() {
    let s = linux_box();
    release_waits_its_turn(&s);
}

#[test]
fn hfs_release_does_not_cut_a_copy_short() {
    let Some(s) = hfs_box() else { return };
    release_waits_its_turn(&s);
}

#[test]
fn a_folder_is_not_a_shared_disk() {
    let s = Sandbox::new();
    std::fs::create_dir_all(s.path("home/shared/shared-disk.img")).unwrap();
    s.run(&["shared", "list"]).failed("Shared disk not found");
}

/// The advice names the VM that runs with the disk, and no other.
#[test]
fn who_has_the_shared_disk_is_said() {
    let s = Sandbox::new();
    s.installed("a", &["ARCH=ppc"]);
    s.installed("b", &["ARCH=ppc"]);
    s.file(DISK, mac_disk());
    let disk = common::hold_open(&s.path(DISK));
    let refused = || s.run(&["shared", "list"]).failed("not free");
    let ran = refused().says("Close the program that has it open, or run");
    assert!(!ran.err.contains("is running with it"), "{}", ran.err);
    let running = common::hold_open(&s.path("home/vms/a/hdd.qcow2"));
    let ran = refused().says("VM 'a' is running with it: shut down");
    assert!(!ran.err.contains("'b'"), "{}", ran.err);
    drop((disk, running));
}

#[test]
fn linux_list_of_a_volume_with_its_own_names() {
    let s = linux_box();
    s.run(&["shared", "list"]).ok();
    assert!(!s.exists("mounted"));
    // ls is asked for English dates, so that only names need decoding.
    s.stub("ls", "#!/bin/sh\necho \"dates in $LC_ALL.\"\n");
    s.run(&["shared", "list"]).ok().says("dates in C.");
    s.stub("ls", "#!/bin/sh\nexit 1\n");
    s.run(&["shared", "list"]).failed("Could not list");
}

/// A disk you mounted is in use, and still takes a download.
#[test]
fn linux_a_download_onto_the_disk_you_mounted() {
    let s = linux_box();
    s.file(
        "home/iso/custom-software.json",
        r#"{"cds":{"t":{"filename":"App","url":"file:///nothing","md5":"0123456789abcdef0123456789abcdef","delivery":"shared"}}}"#,
    );
    s.stub(
        "curl",
        "#!/bin/sh\necho \"$*\" >> \"$HOME/curl.log\"\nexit 1\n",
    );
    s.run(&["shared", "mount"]).ok();
    s.run(&["download", "t", "-y"])
        .failed("")
        .never("not free")
        .never("in use");
    assert!(s.exists("user/curl.log"));
}

/// The answers that are not a yes leave the file on the disk as it was, and so
/// does having nobody to ask.
#[test]
fn a_file_is_replaced_only_on_a_yes() {
    let s = linux_box();
    s.file("mnt/f", "theirs");
    s.file("f", "mine");
    for answer in ["n\n", "no\n", "\n", "yess\n", "x\n", "\x04"] {
        s.answered(answer, &["shared", "put", "f"])
            .says("Replace it? [y/N]")
            // Linux cannot see whether the old file has a second fork.
            .says("resource fork of the one there would be lost: a mounted disk does not show it. Replace it?")
            // The fork is part of the question, not a line before it.
            .never("Info: A resource fork")
            .failed("as it was");
        assert_eq!(s.read("mnt/f"), b"theirs", "{answer:?}");
    }
    s.run(&["shared", "put", "f"])
        .failed("as it was")
        .says("resource fork of the one there would be lost");
    assert_eq!(s.read("mnt/f"), b"theirs");
    s.answered("Yes\n", &["shared", "put", "f"]).ok();
    assert_eq!(s.read("mnt/f"), b"mine");
    // --replace asks nothing, and says it all the same. A new file does not.
    s.file("f", "newer");
    s.run(&["shared", "put", "f", "--replace"])
        .ok()
        .says("resource fork of the one there would be lost");
    s.file("new", "x");
    s.run(&["shared", "put", "new", "--replace"])
        .ok()
        .never("would be lost")
        .never("Info: \n");
}

/// hfsutils would otherwise rewrite the line ends of what it takes for text.
#[test]
fn hfs_bytes_go_onto_the_disk_and_back_unchanged() {
    let Some(s) = hfs_box() else { return };
    let bytes = b"one\ntwo\r\nthree\r";
    s.file("a.txt", bytes);
    s.run(&["shared", "put", "a.txt"]).ok();
    fs::remove_file(s.path("a.txt")).unwrap();
    s.run(&["shared", "get", "a.txt"]).ok();
    assert_eq!(s.read("a.txt"), bytes);
}

/// A mistyped --disk must not leave folders and lock files behind.
#[test]
fn a_disk_that_is_not_there_is_not_locked() {
    let s = linux_box();
    s.file("f", "x");
    for args in [&["list"][..], &["put", "f"], &["get", "f"], &["mount"]] {
        let all = [&["shared"][..], args, &["--disk", "typo/x.img"]].concat();
        s.run(&all).failed("Shared disk not found");
        assert!(!s.exists("typo"), "{args:?}");
    }
}

/// A MacBinary file of an application: all of it in the resource fork.
fn macbinary_app() -> Vec<u8> {
    let mut head = vec![0u8; 128];
    head[1] = 3;
    head[2..5].copy_from_slice(b"App");
    head[65..73].copy_from_slice(b"APPLTEST");
    head[87..91].copy_from_slice(&300u32.to_be_bytes());
    head[122] = 129;
    head[123] = 129;
    let crc = head[..124].iter().fold(0u16, |mut crc, &byte| {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            let top = crc & 0x8000 != 0;
            crc <<= 1;
            if top {
                crc ^= 0x1021;
            }
        }
        crc
    });
    head[124..126].copy_from_slice(&crc.to_be_bytes());
    head.extend([b'R'; 300]);
    head.resize(512, 0);
    head
}

/// Put an application on the disk, as a Mac would have.
fn put_app(s: &Sandbox) {
    s.file("app.macbinary", macbinary_app());
    hfs(s, "hmount", &[s.path(DISK).as_os_str()]);
    hfs(
        s,
        "hcopy",
        &[
            "-m".as_ref(),
            s.path("app.macbinary").as_os_str(),
            ":".as_ref(),
        ],
    );
    hfs(s, "humount", &[]);
}

fn resource_fork_came_back(s: &Sandbox) {
    let got = s.read("App.bin");
    assert_eq!(&got[65..73], b"APPLTEST");
    assert_eq!(&got[87..91], &300u32.to_be_bytes());
    assert_eq!(&got[128..428], &[b'R'; 300]);
    assert!(!s.exists("App"), "no empty file beside it");
}

#[test]
fn hfs_an_application_comes_off_the_disk_as_macbinary() {
    let Some(s) = hfs_box() else { return };
    put_app(&s);
    s.run(&["shared", "get", "App"])
        .ok()
        .says("resource fork")
        .says("App.bin");
    resource_fork_came_back(&s);
    s.run(&["shared", "get", "App"])
        .ok()
        .says("already the same");
    assert!(released(&s));
}

#[test]
fn hfs_replacing_an_application_says_what_would_be_lost() {
    let Some(s) = hfs_box() else { return };
    put_app(&s);
    s.file("App", "");
    s.run(&["shared", "put", "App", "-y"])
        .failed("resource fork");
    fs::remove_file(s.path("App")).unwrap();
    s.run(&["shared", "get", "App"]).ok();
    resource_fork_came_back(&s);
}

/// Linux, with a real Mac OS Standard volume and real hfsutils.
#[test]
fn linux_an_application_comes_off_a_standard_disk_whole() {
    let Some(hfs_made) = hfs_box() else { return };
    // No sudo is there to be called, so nothing can be mounted.
    let mut s = hfs_made;
    s.os = "linux";
    put_app(&s);
    s.run(&["shared", "get", "App"]).ok().says("App.bin");
    resource_fork_came_back(&s);
    assert!(released(&s));
}

#[test]
fn linux_a_mounted_copy_never_passes_off_one_fork_as_the_file() {
    let s = linux_box();
    s.file("mnt/App", "");
    s.run(&["shared", "get", "App"]).failed("resource fork");
    assert!(!s.exists("App"));
    s.file("mnt/notes", "text");
    s.run(&["shared", "get", "notes"]).ok().says("data fork");
    assert_eq!(s.read("notes"), b"text");
}

/// Only macOS can give a file a second fork.
#[cfg(target_os = "macos")]
#[test]
fn macos_a_file_with_a_resource_fork_is_not_put_without_it() {
    let s = Sandbox::macos();
    s.file("f", "data");
    fs::write(s.path("f").join("..namedfork/rsrc"), "resources").unwrap();
    s.run(&["shared", "put", "f"]).failed("has a resource fork");
}

/// No sudo is there to be called: nothing can be mounted.
#[test]
fn a_standard_disk_needs_no_mount_on_linux_partitioned_or_not() {
    for disk in [hfs_box(), partitioned_box()] {
        let Some(mut s) = disk else { return };
        s.os = "linux";
        s.file("Café", "crème");
        s.run(&["shared", "put", "Café"])
            .ok()
            .says("Copied")
            .never("partitions");
        s.run(&["shared", "list"]).ok().says("Café");
        fs::remove_file(s.path("Café")).unwrap();
        s.run(&["shared", "get", "Café"]).ok();
        assert_eq!(s.read("Café"), "crème".as_bytes());
        assert!(released(&s));
        s.run(&["shared", "put", "Café-€-中"]).failed("cannot hold");
    }
}

#[test]
fn a_disk_hfsutils_holds_is_busy_on_linux_too() {
    let Some(mut s) = hfs_box() else { return };
    s.os = "linux";
    s.installed("p", &["ARCH=\"ppc\""]);
    let disk = s.path(DISK);
    hfs(&s, "hmount", &[disk.as_os_str()]);
    s.run(&["run", "p"])
        .ok()
        .says("is NOT attached")
        .never("shared0");
    s.file("f", "x");
    s.run(&["shared", "put", "f"]).failed("not free");
    s.run(&["shared", "release"]).ok().says("released");
    assert!(released(&s));
    s.run(&["run", "p"]).ok().says("shared0");
}

#[test]
fn a_download_onto_the_shared_disk_says_what_to_do_next() {
    let Some(s) = hfs_box() else { return };
    s.file("src", "payload");
    s.file(
        "home/iso/custom-software.json",
        format!(
            r#"{{"cds":{{"t":{{"filename":"App","url":"file://{}","md5":null,"delivery":"shared"}}}}}}"#,
            s.text("src")
        ),
    );
    s.run(&["download", "t", "-y"])
        .ok()
        .says("Copied to the shared disk: App")
        .says("Next: start a VM and open it on the shared disk.");
}
