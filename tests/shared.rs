//! The shared disk: with real hfsutils (the macOS way, which runs on Linux too)
//! and with stand-ins for sudo and mount (the Linux way).

mod common;
mod disks;
use common::{hold_open, mac_disk, no_file_over, Sandbox};
use disks::{another_disk_mounted, hfs, hfs_box, linux_box, your_volume, DISK};
use std::fs::{self, File};
use std::io::Read;
use std::ffi::OsStr;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The same with a partition map and one HFS partition, as Drive Setup makes a
/// disk.
fn partitioned_box() -> Option<Sandbox> {
    mapped_box(1)
}

/// A disk of `volumes` HFS partitions, each formatted.
fn mapped_box(volumes: u32) -> Option<Sandbox> {
    let s = hfs_box()?;
    let blocks: u32 = 8192;
    let size = (blocks - 64) / volumes;
    let mut disk = vec![0u8; blocks as usize * 512];
    disk[..2].copy_from_slice(b"ER");
    disk[2..4].copy_from_slice(&512u16.to_be_bytes());
    let map = std::iter::once((1u32, 63, "Apple_partition_map"));
    let entries = map.chain((0..volumes).map(|n| (64 + n * size, size, "Apple_HFS")));
    for (i, (start, size, kind)) in entries.enumerate() {
        let entry = &mut disk[(i + 1) * 512..(i + 2) * 512];
        entry[..2].copy_from_slice(b"PM");
        for (at, value) in [
            (4, volumes + 1),
            (8, start),
            (12, size),
            (84, size),
            (88, 0x33),
        ] {
            entry[at..at + 4].copy_from_slice(&u32::to_be_bytes(value));
        }
        entry[48..48 + kind.len()].copy_from_slice(kind.as_bytes());
    }
    s.file(DISK, disk);
    for n in 1..=volumes {
        let done = Command::new("hformat")
            .arg(s.path(DISK))
            .arg(n.to_string())
            .env("HOME", s.path("tmp"))
            .output();
        assert!(done.unwrap().status.success(), "hformat of partition {n}");
    }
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
    s.run(&["shared", "put", "f"]).failed("Pass --replace");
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
fn hfs_a_copy_that_fails_keeps_the_old_file_and_leaves_no_half() {
    let Some(s) = hfs_box() else { return };
    s.file("f", "small");
    s.run(&["shared", "put", "f"]).ok();
    // hcopy writes to the disk, and then says it could not.
    let real = s.text("tools/hcopy");
    s.stub(
        "hcopy",
        &format!("#!/bin/sh\n'{real}' \"$@\" || exit\ncase \"$3\" in :*) exit 1 ;; esac\n"),
    );
    s.file("f", "large");
    s.run(&["shared", "put", "f", "--replace"])
        .failed("Could not copy");
    assert!(released(&s));
    s.run(&["shared", "list"]).ok().never("partial");
    fs::remove_file(s.path("f")).unwrap();
    s.run(&["shared", "get", "f"]).ok();
    assert_eq!(s.read("f"), b"small");
}

#[test]
fn hfs_the_room_is_looked_at_first_and_said_in_figures() {
    let Some(s) = hfs_box() else { return };
    s.file("f", vec![1u8; 5 << 20]);
    s.run(&["shared", "put", "f"])
        .failed("'f' is 5 MB and the shared disk has 3 MB free, so nothing was copied")
        .never("both copies");
    s.file("f", vec![1u8; 2 << 20]);
    s.run(&["shared", "put", "f"]).ok();
    // The same file again needs no room.
    s.run(&["shared", "put", "f"])
        .ok()
        .says("already on the shared disk");
    s.file("f", vec![2u8; 3 << 20]);
    for replace in [
        &["shared", "put", "f"][..],
        &["shared", "put", "f", "--replace"],
    ] {
        s.run(replace)
            .failed("needs room for both copies: the one there (2 MB)")
            .never("Pass --replace");
    }
    assert!(released(&s));
    fs::remove_file(s.path("f")).unwrap();
    s.run(&["shared", "get", "f"]).ok();
    assert_eq!(s.read("f"), vec![1u8; 2 << 20]);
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

#[test]
fn hfs_volumes_of_yours_are_left_alone() {
    let Some(s) = hfs_box() else { return };
    your_volume(&s);
    let before = s.read("user/.hcwd");
    s.file("f", "x");
    s.run(&["shared", "put", "f"]).ok();
    s.run(&["shared", "release"]).ok().says("left as they are");
    // Your current volume is not listed as if it were the shared disk.
    s.run(&["shared", "list"]).ok().says("f\n");
    // `mount` leaves a volume for you, so it wants none of yours in the way.
    s.run(&["shared", "mount"])
        .failed("already has a volume of yours open");
    assert_eq!(s.read("user/.hcwd"), before);
    let open = hold_open(&s.path(DISK));
    let by = format!("is not free. sleep (pid {}) has it open.", open.pid());
    s.run(&["shared", "put", "f"]).failed(&by);
    drop(open);
    // The shared disk in your own hands is not free.
    hfs(&s, "hmount", &[s.path(DISK).as_os_str()]);
    s.run(&["shared", "put", "f"])
        .failed("The shared disk is not free. Close the program");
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

/// Whether permissions refused it. They do not stop root, and then nothing was
/// tested, which a run that must test everything does not let pass.
fn refused(opened: &std::io::Result<File>) -> bool {
    if opened.is_ok() {
        assert!(
            std::env::var_os("QEMUMAC_TEST_NEEDS_HFS").is_none(),
            "permissions stop nobody here: run the tests as an ordinary user"
        );
        eprintln!("skipped: permissions stop nobody here (root)");
    }
    opened.is_err()
}

#[test]
fn a_disk_that_cannot_be_read_is_never_called_unformatted() {
    let s = hmount_refuses();
    s.file(DISK, mac_disk());
    let mode = |m| fs::set_permissions(s.path(DISK), fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    if refused(&File::open(s.path(DISK))) {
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
    if refused(&File::open(s.path("shut/disk"))) {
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
    if refused(&fs::OpenOptions::new().write(true).open(s.path(DISK))) {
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
    s.run(&["shared", "put", "f"]).failed("Pass --replace");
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
    another_disk_mounted(&s);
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
    assert!(!s.exists("mnt"), "the folder to mount on was left behind");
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
fn linux_a_file_not_on_a_mounted_disk_is_said_to_be_absent() {
    linux_box()
        .run(&["shared", "get", "absent"])
        .failed("Not on the shared disk: absent");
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

/// An x on the disk, and another of the same size to replace it.
fn an_old_x(s: &Sandbox) {
    s.file("x", "old");
    s.run(&["shared", "put", "x"]).ok();
    s.file("x", "new");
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
        an_old_x(&s);
        s.stub(tool, "#!/bin/sh\necho boom >&2; exit 1\n");
        s.run(&["shared", "put", "x", "--replace"]).failed(told);
        assert!(released(&s), "{tool}");
    }
}

/// The hcopy that reads the old file is killed at the first difference, perhaps
/// just as it writes hfsutils' list of open volumes anew.
#[test]
fn hfs_a_comparison_cut_off_does_not_lose_the_open_disk() {
    let Some(s) = hfs_box() else { return };
    an_old_x(&s);
    let hcopy = s.text("tools/hcopy");
    s.stub(
        "hcopy",
        &format!(
            "#!/bin/sh\n[ \"$3\" = - ] || exec '{hcopy}' \"$@\"\n: > \"$HOME/.hcwd\"\nprintf old\n"
        ),
    );
    s.run(&["shared", "put", "x", "--replace"])
        .ok()
        .never("damaged");
    assert!(released(&s));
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
    s.file("mnt/f", "x");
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
    s.run(&["shared", "put", "App"]).failed("resource fork");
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

/// hmount has to be told which of several, and the user which it was.
#[test]
fn hfs_the_first_of_several_partitions_is_used() {
    let Some(s) = mapped_box(2) else { return };
    s.file("f", "one");
    s.run(&["shared", "put", "f"])
        .ok()
        .says("The disk has 2 partitions: using partition 1.");
    s.run(&["shared", "list"]).ok().says("f\n");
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

/// hfsutils keeps one current volume to a user, in ~/.hcwd, and the lock is to
/// a disk: two commands on two disks must not meet there.
#[test]
fn hfs_two_disks_at_once_each_get_their_own_file() {
    let Some(s) = hfs_box() else { return };
    let other = "home/shared/other.img";
    fs::copy(s.path(DISK), s.path(other)).unwrap();
    for round in 0..40 {
        let names = [format!("a{round}"), format!("b{round}")];
        for name in &names {
            s.file(name, name);
        }
        let both = [
            ("shared/shared-disk.img", &names[0]),
            ("shared/other.img", &names[1]),
        ]
        .map(|(disk, name)| {
            let disk = s.text(&format!("home/{disk}"));
            s.command(&["shared", "put", name, "--disk", &disk])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        });
        for child in both {
            let done = child.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&done.stderr);
            assert!(done.status.success(), "round {round}: {said}");
        }
        for (disk, name, not) in [(DISK, &names[0], &names[1]), (other, &names[1], &names[0])] {
            s.run(&["shared", "list", "--disk", &s.text(disk)])
                .ok()
                .says(&format!("{name}\n"))
                .never(&format!("{not}\n"));
        }
    }
    assert!(released(&s));
}

/// The first 8 KB of an HFS+ disk with these volume attributes and room free.
fn hfs_plus_disk(attributes: u32) -> Vec<u8> {
    let mut disk = vec![0u8; 8192];
    disk[1024..1026].copy_from_slice(b"H+");
    for (at, value) in [(4, attributes), (40, 4096), (48, 1 << 20)] {
        disk[1024 + at..1028 + at].copy_from_slice(&u32::to_be_bytes(value));
    }
    disk
}

/// Why a disk cannot be written from Linux is told apart, each with its own
/// advice, and before anything large is fetched.
#[test]
fn linux_a_disk_it_cannot_write_is_said_before_a_download() {
    const UNMOUNTED: u32 = 1 << 8;
    const JOURNALED: u32 = 1 << 13;
    const LOCKED: u32 = 1 << 15;
    for (attributes, says, never) in [
        (
            UNMOUNTED | JOURNALED,
            "It is journaled Mac OS Extended (HFS+)",
            "not shut down",
        ),
        (UNMOUNTED | LOCKED, "marked as locked", "disableJournal"),
        (0, "shut down", "disableJournal"),
        (
            JOURNALED,
            "disableJournal",
            "It is journaled Mac OS Extended (HFS+),",
        ),
    ] {
        let s = linux_box();
        s.file(DISK, hfs_plus_disk(attributes));
        s.file(
            "home/iso/custom-software.json",
            r#"{"cds":{"t":{"filename":"App","url":"file:///nothing","md5":null,"delivery":"shared"}}}"#,
        );
        s.stub(
            "curl",
            "#!/bin/sh\necho \"$*\" >> \"$HOME/curl.log\"\nexit 1\n",
        );
        s.run(&["download", "t", "-y"]).failed(says).never(never);
        let asked = String::from_utf8(s.read("user/curl.log")).unwrap();
        assert!(
            asked.starts_with("-sIL ") && asked.lines().count() == 1,
            "{attributes}: more than the size was asked:\n{asked}"
        );
    }
}

#[test]
fn replacing_a_file_is_asked_about() {
    let s = linux_box();
    s.file("mnt/f", "theirs");
    s.file("f", "mine");
    s.answered("n\n", &["shared", "put", "f"])
        .says("Replace it? [y/N]")
        .failed("as it was");
    assert_eq!(s.read("mnt/f"), b"theirs");
    s.answered("y\n", &["shared", "put", "f"]).ok();
    assert_eq!(s.read("mnt/f"), b"mine");
}

#[test]
fn linux_the_room_is_looked_at_before_copying() {
    let s = linux_box();
    // Sparse, and larger than what any machine that runs this has free.
    File::create(s.path("f")).unwrap().set_len(1 << 43).unwrap();
    let mut put = s.command(&["shared", "put", "f"]);
    no_file_over(&mut put, 1 << 20); // not filled up if it is not looked at
    let out = put.output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("'f' is 8388608 MB"), "{err}");
    assert!(err.contains("Make room inside a VM"), "{err}");
    assert!(!s.exists("mnt/f"));
}

/// The mount point is one, whatever disk a command names.
#[test]
fn linux_two_commands_do_not_mount_over_each_other() {
    let s = linux_box();
    let busy = File::create(s.path("mnt.qemumac.lock")).unwrap();
    // SAFETY: flock on a descriptor that is open here.
    assert_eq!(unsafe { libc::flock(busy.as_raw_fd(), libc::LOCK_EX) }, 0);
    s.run(&["shared", "mount"])
        .failed("Another command is using the mount point");
    assert!(!sudo_log(&s).contains("mount -t"));
}

#[test]
fn linux_what_was_mounted_while_sudo_asked_is_not_mounted_over() {
    let s = linux_box();
    let real = fs::read_to_string(s.path("bin/sudo")).unwrap();
    let meanwhile = format!(
        "#!/bin/sh\n[ \"$1\" = -v ] && : > '{}'\n",
        s.text("mounted")
    );
    s.stub("sudo", &real.replacen("#!/bin/sh\n", &meanwhile, 1));
    let ran = s.run(&["shared", "mount"]).failed("by now");
    assert!(!sudo_log(&s).contains("mount -t"));
    s.shell(&ran.advised("sudo umount")).ok();
    assert!(!s.exists("mounted"));
}

#[test]
fn hfs_several_files_are_put_and_a_refusal_names_the_ones_left() {
    let Some(s) = hfs_box() else { return };
    for name in ["a", "b", "c d"] {
        s.file(name, name);
    }
    s.run(&["shared", "put", "a", "b", "c d"]).ok();
    s.run(&["shared", "list"]).ok().says("c d");
    for name in ["a", "b", "c d"] {
        fs::remove_file(s.path(name)).unwrap();
    }
    s.run(&["shared", "get", "c d"]).ok();
    assert_eq!(s.read("c d"), b"c d");
    s.file("e", "e");
    s.file("f", "f");
    s.run(&["shared", "put", "e", "absent", "f"])
        .failed("No such file")
        .says("Not copied: absent f");
    s.run(&["shared", "list"]).ok().says(" e");
    assert!(released(&s));
}

#[test]
fn linux_a_link_that_leads_nowhere_is_not_replaced_unasked() {
    let s = linux_box();
    fs::create_dir(s.path("mnt")).unwrap();
    std::os::unix::fs::symlink("/nowhere", s.path("mnt/link")).unwrap();
    s.file("link", "x");
    s.run(&["shared", "put", "link"]).failed("Pass --replace");
    assert_eq!(
        fs::read_link(s.path("mnt/link")).unwrap(),
        Path::new("/nowhere")
    );
    s.run(&["shared", "put", "link", "--replace"]).ok();
    assert_eq!(s.read("mnt/link"), b"x");
}

/// losetup -P gives each partition a device of its own.
#[test]
fn linux_a_partition_of_the_disk_is_the_disk() {
    let s = linux_box();
    fs::create_dir(s.path("mnt")).unwrap();
    fs::create_dir_all(s.path("sys/loop10/loop")).unwrap();
    let disk = s.path(DISK).display().to_string();
    s.file("sys/loop10/loop/backing_file", format!("{disk}\n"));
    s.file("mounted", "");
    let mnt = s.path("mnt").display().to_string();
    s.file("table", format!("/dev/loop10p2 {mnt} hfsplus rw 0 0\n"));
    s.file("mnt/there", "x");
    s.run(&["shared", "list"]).ok().says("there");
}

/// A file of this name on the disk is somebody's, whatever it looks like.
#[test]
fn hfs_the_name_of_a_copy_in_the_making_is_nobodys_file() {
    let Some(s) = hfs_box() else { return };
    let tool = env!("CARGO_BIN_EXE_qemumac");
    let disk = s.path(DISK).display().to_string();
    // exec keeps the process number.
    let line = format!(
        "echo theirs > t && hmount '{disk}' >/dev/null && hcopy t :.partial-$$ && humount && echo ours > f && exec '{tool}' shared put f"
    );
    s.shell(&line).ok();
    hfs(&s, "hmount", &[s.path(DISK).as_os_str()]);
    let listed = std::process::Command::new("hls")
        .arg("-a")
        .env("HOME", s.path("user"))
        .output()
        .unwrap();
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(listed.contains(".partial-"), "{listed}");
    hfs(&s, "humount", &[]);
}

#[test]
fn linux_a_zipped_download_is_unpacked_onto_the_disk() {
    let s = linux_box();
    s.file("src/App", "payload");
    let zipped = Command::new("zip")
        .args(["-q", "../a.zip", "App"])
        .current_dir(s.path("src"))
        .status()
        .unwrap();
    assert!(zipped.success());
    s.file(
        "home/iso/custom-software.json",
        format!(
            r#"{{"cds":{{"t":{{"filename":"App","url":"file://{}","delivery":"shared"}}}}}}"#,
            s.text("a.zip")
        ),
    );
    s.run(&["download", "t", "-y"]).ok();
    assert_eq!(s.read("mnt/App"), b"payload");
}

#[test]
fn linux_a_name_cannot_steer_the_terminal() {
    let s = linux_box();
    s.file("mnt/a\u{9b}31m\u{9d}b", "x");
    let ran = s.run(&["shared", "list"]).ok();
    assert!(ran.out.contains("a?31m?b"), "{}", ran.out);
}

/// A download onto a disk that is mounted goes by what that mount allows.
#[test]
fn a_download_onto_a_mounted_disk_needs_it_writable() {
    for (mode, refused) in [("ro", true), ("rw", false)] {
        let s = linux_box();
        s.file("mode", mode);
        s.run(&["shared", "mount"]).ok();
        s.file(
            "home/iso/custom-software.json",
            r#"{"cds":{"t":{"filename":"App","url":"http://127.0.0.1:9/app","delivery":"shared"}}}"#,
        );
        // Nothing gets further than the download itself.
        s.stub(
            "curl",
            "#!/bin/sh\ncase $1 in -sIL) echo 'Content-Length: 5'; exit 0 ;; esac\necho fetched >&2; exit 96\n",
        );
        let ran = s.run(&["download", "t", "-y"]).failed("");
        assert_eq!(ran.err.contains("can only read"), refused, "{}", ran.err);
        assert_eq!(ran.err.contains("fetched"), !refused, "{}", ran.err);
    }
}

/// Only a file that has a resource fork is said to lose one.
#[test]
fn hfs_a_file_without_a_resource_fork_is_not_said_to_have_one() {
    let Some(s) = hfs_box() else { return };
    s.file("f", "old");
    s.run(&["shared", "put", "f"]).ok();
    s.file("f", "newer");
    s.run(&["shared", "put", "f"])
        .failed("as it was")
        .never("resource fork of")
        .never("has a resource fork");
}

/// A disk whose first volume has this signature, and inside it this one.
fn volume(signature: [u8; 2], embedded: [u8; 2]) -> Vec<u8> {
    let mut disk = mac_disk();
    disk[1024..1026].copy_from_slice(&signature);
    disk[1148..1150].copy_from_slice(&embedded);
    disk
}

/// hfsutils reads Mac OS Standard alone, and of an Extended volume in a
/// wrapper it opens the wrapper, which the Mac never shows: a file copied
/// there is lost to it. So both are refused before anything is opened.
#[test]
fn macos_mac_os_extended_is_refused_before_the_disk_is_opened() {
    const REFUSED: &str = "The shared disk is Mac OS Extended (HFS+)";
    for (signature, embedded, refused) in [
        (b"H+", b"\0\0", true),
        (b"HX", b"\0\0", true),
        (b"BD", b"H+", true),
        (b"BD", b"\0\0", false),
        (b"\0\0", b"\0\0", false),
    ] {
        let s = hmount_refuses();
        s.stub("hmount", "#!/bin/sh\n: > \"$0.ran\"\nexit 1\n");
        s.file(DISK, volume(*signature, *embedded));
        s.file(
            "home/iso/custom-software.json",
            r#"{"cds":{"t":{"filename":"App","url":"file:///nothing","md5":null,"delivery":"shared"}}}"#,
        );
        s.stub(
            "curl",
            "#!/bin/sh\necho \"$*\" >> \"$HOME/curl.log\"\nexit 1\n",
        );
        let all: [&[&str]; 5] = [
            &["shared", "list"],
            &["shared", "mount"],
            &["shared", "put", "f"],
            &["shared", "get", "f"],
            &["download", "t", "-y"],
        ];
        for args in all {
            let ran = s.run(args);
            if refused {
                ran.failed(REFUSED)
                    .says("initialise it again there as Mac OS Standard (HFS)");
            } else {
                ran.never(REFUSED);
            }
        }
        assert_eq!(s.exists("bin/hmount.ran"), !refused);
        if refused {
            let asked = String::from_utf8(s.read("user/curl.log")).unwrap();
            assert_eq!(asked.lines().count(), 1, "only the size:\n{asked}");
        }
    }
}

#[test]
fn an_empty_shared_disk_is_said_to_be_empty() {
    const EMPTY: &str = "The shared disk is empty";
    let s = linux_box();
    s.run(&["shared", "list"]).ok().says(EMPTY);
    s.file("mnt/f", "x");
    s.run(&["shared", "list"]).ok().says(" f\n").never(EMPTY);
    let Some(s) = hfs_box() else { return };
    s.run(&["shared", "list"]).ok().says(EMPTY);
    s.file("f", "x");
    s.run(&["shared", "put", "f"]).ok();
    s.run(&["shared", "list"]).ok().says(" f\n").never(EMPTY);
}

/// sudo asks for a password with no word of who wants it, or why.
#[test]
fn linux_why_sudo_is_wanted_is_said_before_it_asks() {
    const WHY: &str = "sudo, which asks for your password";
    let s = linux_box();
    s.run(&["shared", "list"]).ok().never(WHY);
    let sudo = String::from_utf8(s.read("bin/sudo")).unwrap();
    let asks = sudo.replacen("&& exit 0", "&& exit 1", 1);
    s.stub("sudo", &asks);
    s.run(&["shared", "list"]).ok().says(WHY);
}

/// Comparing a large file takes long enough to be taken for a hang, and the
/// first difference settles it.
#[test]
fn hfs_a_comparison_is_said_and_ends_at_the_first_difference() {
    const COMPARING: &str = "Comparing 'f' (16 MB) with the one on the shared disk...";
    let Some(s) = hfs_box() else { return };
    File::create(s.path(DISK))
        .unwrap()
        .set_len(40 << 20)
        .unwrap();
    hfs(&s, "hformat", &[s.path(DISK).as_os_str()]);
    hfs(&s, "humount", &[]);
    s.file("f", vec![1u8; 16 << 20]);
    s.run(&["shared", "put", "f"])
        .ok()
        .says("Copying 'f' (16 MB)...")
        .never(COMPARING);
    s.run(&["shared", "put", "f"])
        .ok()
        .says(COMPARING)
        .says("already on the shared disk");
    // What comes off the disk differs at once, and then takes for ever.
    let real = s.text("tools/hcopy");
    s.stub(
        "hcopy",
        &format!("#!/bin/sh\n[ \"$3\" = - ] || exec '{real}' \"$@\"\necho other\nexec sleep 60\n"),
    );
    let began = Instant::now();
    s.run(&["shared", "put", "f"]).failed("Pass --replace");
    assert!(began.elapsed() < Duration::from_secs(30));
    // One that ends early with a complaint has not shown a difference.
    s.stub("hcopy", "#!/bin/sh\nexit 1\n");
    s.run(&["shared", "put", "f", "--replace"])
        .failed("so it was left alone");
    assert!(released(&s));
}

/// What a real hfsutils reads back of `name`, or its complaint.
fn read_back(s: &Sandbox, name: &str) -> Result<Vec<u8>, String> {
    let run = |tool: &str, args: &[&std::ffi::OsStr]| {
        let out = Command::new(s.path("tools").join(tool))
            .args(args)
            .env("HOME", s.path("user"))
            .output()
            .unwrap();
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    };
    run("hmount", &[s.path(DISK).as_os_str()])?;
    let held = run("hcopy", &["-r".as_ref(), name.as_ref(), "-".as_ref()]);
    run("humount", &[])?;
    held
}

/// The content of the files, and disks holding two to five of them. How much is
/// on a disk already decides whether a new file splits a node of the catalog,
/// which is when a copy cut short does the harm: so several are tried.
fn filled_disks(s: &Sandbox) -> (Vec<u8>, Vec<Vec<u8>>) {
    let kept = vec![7u8; 300 << 10];
    s.file("kept", kept.clone());
    let empty = s.read(DISK);
    let disks = (2..6)
        .map(|files| {
            s.file(DISK, empty.clone());
            hfs(s, "hmount", &[s.path(DISK).as_os_str()]);
            for n in 0..files {
                let name = format!(":kept{n}");
                hfs(
                    s,
                    "hcopy",
                    &["-r".as_ref(), s.path("kept").as_os_str(), name.as_ref()],
                );
            }
            hfs(s, "humount", &[]);
            s.read(DISK)
        })
        .collect();
    (kept, disks)
}

/// A terminal sends Ctrl-C to every program in its group, and hcopy killed
/// while it writes leaves a volume that nothing on the host can open again.
#[test]
fn hfs_an_interrupted_put_leaves_the_disk_readable() {
    const TRIES: u32 = 48;
    let Some(s) = hfs_box() else { return };
    File::create(s.path(DISK))
        .unwrap()
        .set_len(64 << 20)
        .unwrap();
    hfs(&s, "hformat", &[s.path(DISK).as_os_str()]);
    hfs(&s, "humount", &[]);
    let (kept, disks) = filled_disks(&s);
    s.file("new", vec![1u8; 1 << 20]);
    // The real hcopy, noting when it starts to write to the disk: the signals
    // are timed from there, however busy this computer is.
    let writing = s.path("writing");
    s.stub(
        "hcopy",
        &format!(
            "#!/bin/sh\ncase \"$*\" in *.partial*) : > '{}' ;; esac\nexec '{}' \"$@\"\n",
            writing.display(),
            s.text("tools/hcopy")
        ),
    );
    let start = || {
        let _ = fs::remove_file(&writing);
        let mut child = s
            .command(&["shared", "put", "new"])
            .process_group(0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        while !writing.exists() && child.try_wait().unwrap().is_none() {
            std::thread::sleep(Duration::from_micros(100));
        }
        child
    };
    s.file(DISK, disks[0].clone());
    let child = start();
    let began = Instant::now();
    assert!(child.wait_with_output().unwrap().status.success());
    let rest = began.elapsed();
    let mut ruined = Vec::new();
    let mut said_to_finish = 0;
    for n in 0..TRIES {
        s.file(DISK, disks[n as usize % disks.len()].clone());
        let signal = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT]
            [(n as usize / disks.len()) % 4];
        let child = start();
        // From the first write to about the end of the command.
        std::thread::sleep(rest * n / TRIES);
        let group = -i32::try_from(child.id()).unwrap();
        // SAFETY: a signal to the group this test made, and twice as a person would.
        unsafe {
            libc::kill(group, signal);
            libc::kill(group, signal);
        }
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        said_to_finish += u32::from(said.contains("Finishing the write"));
        match read_back(&s, "kept0") {
            // Nor is anything half-made left behind.
            Ok(held) if held == kept => {
                let left = s.run(&["shared", "list"]).ok();
                assert!(!left.out.contains(".partial"), "try {n}:\n{said}");
            }
            other => ruined.push(format!("try {n}: {:?}\n{said}", other.map(|h| h.len()))),
        }
    }
    assert!(
        ruined.is_empty(),
        "{} of {TRIES} ruined:\n{}",
        ruined.len(),
        ruined.join("\n")
    );
    assert!(said_to_finish > 0, "no try was made while hcopy wrote");
}

#[test]
fn hfs_a_put_that_leaves_the_disk_unreadable_is_said_to() {
    let Some(s) = hfs_box() else { return };
    // An hcopy that dies having spoilt the volume's first block.
    s.stub(
        "hcopy",
        &format!(
            "#!/bin/sh\n'{}' if=/dev/zero of='{}' bs=512 seek=2 count=1 conv=notrunc 2>/dev/null\nexit 1\n",
            common::find("dd").unwrap().display(),
            s.text(DISK)
        ),
    );
    s.file("f", "x");
    s.run(&["shared", "put", "f"])
        .failed("can no longer be read")
        .says("'The shared disk' in the README");
}

#[test]
fn hfs_a_damaged_catalog_is_not_taken_for_another_kind_of_disk() {
    let Some(s) = hfs_box() else { return };
    s.stub(
        "hmount",
        "#!/bin/sh\necho 'hmount: disk: read unallocated b*-tree node (Input/output error)' >&2\nexit 1\n",
    );
    s.run(&["shared", "list"])
        .failed("It is damaged")
        .never("Is it a Mac OS");
}

#[test]
fn another_disk_at_the_mount_point_is_said_before_a_download() {
    let s = linux_box();
    another_disk_mounted(&s);
    s.file(
        "home/iso/custom-software.json",
        r#"{"cds":{"t":{"filename":"App","url":"file:///nowhere","delivery":"shared"}}}"#,
    );
    s.stub(
        "curl",
        "#!/bin/sh\ncase $1 in -sIL) ;; *) echo >> \"$HOME/downloaded\"; exit 1 ;; esac\n",
    );
    s.run(&["download", "t", "-y"])
        .failed("so it was left alone");
    assert!(!s.exists("user/downloaded"));
}

#[test]
fn linux_a_mount_without_sudo_says_so_and_mounts_nothing() {
    let s = linux_box();
    let sudo = String::from_utf8(s.read("bin/sudo")).unwrap();
    let refuses = "#!/bin/sh\n[ \"$1\" = -v ] && exit 1\n";
    s.stub("sudo", &sudo.replacen("#!/bin/sh\n", refuses, 1));
    s.run(&["shared", "list"]).failed("Mounting needs sudo");
    assert!(!s.exists("mounted"));
    fs::remove_file(s.path("bin/sudo")).unwrap();
    s.run(&["shared", "list"]).failed("sudo is not installed");
}

#[test]
fn hfs_a_file_that_cannot_be_copied_off_the_disk_is_said_to_fail() {
    let Some(s) = hfs_box() else { return };
    s.file("f", "one");
    s.run(&["shared", "put", "f"]).ok();
    fs::remove_file(s.path("f")).unwrap();
    s.stub("hcopy", "#!/bin/sh\nexit 1\n");
    s.run(&["shared", "get", "f"])
        .failed("Could not copy 'f' from the shared disk");
}

#[test]
fn linux_what_ls_says_when_it_cannot_list_is_shown() {
    let s = linux_box();
    s.file("mnt/g", "payload");
    s.stub("ls", "#!/bin/sh\necho 'ls: cannot read it' >&2\nexit 2\n");
    s.run(&["shared", "list"])
        .failed("Could not list the shared disk")
        .says("ls: cannot read it");
}

#[test]
fn hfs_a_disk_that_opens_afresh_is_not_called_unreadable() {
    let Some(s) = mapped_box(2) else { return };
    // An hcopy that dies having lost what hfsutils noted, and nothing else.
    s.stub("hcopy", "#!/bin/sh\n: > \"$HOME/.hcwd\"\nexit 1\n");
    s.file("f", "x");
    s.run(&["shared", "put", "f"])
        .failed("Could not copy the file to the shared disk")
        .never("can no longer be read");
}

#[test]
fn hfs_a_folder_named_like_the_damage_is_not_taken_for_it() {
    let Some(s) = hfs_box() else { return };
    s.file("b*-tree/disk.img", s.read(DISK));
    s.stub(
        "hmount",
        "#!/bin/sh\necho \"hmount: $1: not a Macintosh HFS volume\" >&2\nexit 1\n",
    );
    s.run(&["shared", "list", "--disk", "b*-tree/disk.img"])
        .failed("Is it a Mac OS Standard")
        .never("It is damaged");
}

/// ~/.hcwd holds the volume's name in Mac OS Roman, which is not UTF-8.
#[test]
fn hfs_a_volume_with_an_accented_name_is_released() {
    let Some(s) = hfs_box() else { return };
    let done = Command::new("hformat")
        .arg("-l")
        .arg(OsStr::from_bytes(b"Donn\x8ees"))
        .arg(s.path(DISK))
        .env("HOME", s.path("tmp"))
        .output();
    assert!(done.unwrap().status.success());
    hfs(&s, "hmount", &[s.path(DISK).as_os_str()]);
    s.run(&["shared", "list"]).ok();
    s.run(&["shared", "release"]).ok().says("Releasing");
    let left = s.read("user/.hcwd");
    assert!(!left.contains(&b'\t'), "still open: {left:?}");
}

/// An hcopy that ends well before the other file does has read something else,
/// not failed: the file is replaced.
#[test]
fn hfs_an_old_file_that_ends_first_is_replaced() {
    let Some(s) = hfs_box() else { return };
    s.file("f", "old");
    s.run(&["shared", "put", "f"]).ok();
    let hcopy = common::find("hcopy").unwrap();
    s.stub(
        "hcopy",
        &format!(
            "#!/bin/sh\n[ \"$3\" = - ] || exec '{}' \"$@\"\n",
            hcopy.display()
        ),
    );
    s.file("f", "new");
    s.run(&["shared", "put", "f", "--replace"]).ok();
}
