//! One start at a time for each disk, and no disk taken as free unless it is
//! known to be.

mod common;
use common::{hold_open, Sandbox};
use std::fs;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

const PPC: &str = "ARCH=\"ppc\"";
const M68K: &str = "ARCH=\"m68k\"";
const SHARED: &str = "home/shared/shared-disk.img";

/// A VM that is running: a stub QEMU that stays, holding what it was given.
struct Running(Child);

impl Running {
    fn start(s: &Sandbox, vm: &str) -> Running {
        let hold = s.path(&format!("hold-{vm}"));
        fs::create_dir_all(&hold).unwrap();
        let child = s
            .command(&["run", vm])
            .env("QEMU_HOLD", &hold)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let running = Running(child);
        wait_for(|| fs::read_dir(&hold).unwrap().next().is_some());
        running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for(mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < until, "timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn twenty_at_once(s: &Sandbox, round: usize) {
    let hold = s.path(&format!("hold{round}"));
    fs::create_dir_all(&hold).unwrap();
    s.file("cd.iso", "cd");
    let mut all: Vec<Child> = (0..20)
        .map(|_| {
            s.command(&["run", "p", "--iso", "cd.iso"])
                .env("QEMU_HOLD", &hold)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    // All but the winner end; the winner stays as its QEMU.
    wait_for(|| {
        let mut ended = 0;
        for child in &mut all {
            ended += usize::from(child.try_wait().unwrap().is_some());
        }
        ended >= 19 && fs::read_dir(&hold).unwrap().next().is_some()
    });
    let started = fs::read_dir(&hold).unwrap().count();
    let mut refused = 0;
    let mut running = 0;
    for mut child in all {
        match child.try_wait().unwrap() {
            Some(status) => {
                assert!(!status.success());
                refused += 1;
            }
            None => {
                running += 1;
                child.kill().unwrap();
                child.wait().unwrap();
            }
        }
    }
    assert_eq!((started, running, refused), (1, 1, 19), "round {round}");
}

/// Not the "Cannot tell whether this VM is already running" of an unknown.
const RUNNING: &str = "This VM is already running";

/// lsof warns about file systems it may not look at; asked with -w it does
/// not, and a free disk is not "unknown" for it.
#[test]
fn lsof_is_asked_to_keep_its_warnings_to_itself() {
    let s = Sandbox::new();
    s.installed("a", &["ARCH=\"ppc\""]);
    s.stub(
        "lsof",
        "#!/bin/sh\n[ \"$1\" = -w ] || echo \"lsof: WARNING: cannot stat() a filesystem\" >&2\nexit 1\n",
    );
    s.run(&["run", "a"]).ok().never("could not say");
}

#[test]
fn twenty_starts_at_once_give_one_winner() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    for round in 0..10 {
        twenty_at_once(&s, round);
    }
}

#[test]
fn twenty_first_starts_at_once_make_one_disk() {
    for round in 0..5 {
        let s = Sandbox::new();
        s.vm("p", &[PPC]);
        twenty_at_once(&s, round);
        let left: Vec<String> = s
            .names("home/vms/p")
            .into_iter()
            .filter(|n| n.starts_with(".qemumac."))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

#[test]
fn a_running_vm_is_not_started_again_and_the_lock_ends_with_it() {
    let s = Sandbox::new();
    s.installed("q", &["ARCH=\"m68k\""]);
    let running = Running::start(&s, "q");
    // The stub has no file open: only the lock kept across exec protects.
    let pram = s.read("home/vms/q/hdd.qcow2.pram");
    s.run(&["run", "q", "--iso", "vms/q/q.conf", "--boot-from-cd"])
        .failed("being started or is running already");
    assert_eq!(s.read("home/vms/q/hdd.qcow2.pram"), pram, "not patched");
    drop(running);
    s.run(&["run", "q"]).ok();
}

#[test]
fn a_disk_another_way_of_spelling_it_is_the_same_disk() {
    let s = Sandbox::new();
    s.installed("a", &[PPC]);
    std::os::unix::fs::symlink("../a/hdd.qcow2", {
        fs::create_dir_all(s.path("home/vms/b")).unwrap();
        s.path("home/vms/b/hdd.qcow2")
    })
    .unwrap();
    s.vm("b", &[PPC]);
    let _running = Running::start(&s, "a");
    s.run(&["run", "b"]).failed("running already");
}

#[test]
fn two_vms_do_not_share_the_shared_disk() {
    let s = Sandbox::new();
    s.installed("a", &[PPC]);
    s.installed("b", &[PPC]);
    let running = Running::start(&s, "a");
    let ran = s.run(&["run", "b"]).ok().says("is NOT attached");
    assert!(ran.started() && !ran.arg("ide-hd,bus=ide.1,unit=0,drive=shared0"));
    s.file("f", "x");
    s.run(&["shared", "put", "f"])
        .failed("The shared disk is in use");
    s.run(&["shared", "mount"])
        .failed("The shared disk is in use");
    drop(running);
    assert!(s
        .run(&["run", "b"])
        .ok()
        .arg("ide-hd,bus=ide.1,unit=0,drive=shared0"));
}

#[test]
fn a_disk_that_a_process_has_open_is_not_touched() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    let open = hold_open(&s.path("home/vms/p/hdd.qcow2"));
    s.run(&["run", "p"]).failed(RUNNING);
    drop(open);
    s.file(SHARED, "BD");
    let open = hold_open(&s.path(SHARED));
    s.run(&["run", "p"])
        .ok()
        .says("is NOT attached")
        .says(&format!("using it (sleep (pid {})).", open.pid()));
    drop(open);
}

#[test]
fn a_disk_attached_to_a_loop_device_is_not_free() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    s.file(
        "sys/loop3/loop/backing_file",
        format!("{}\n", s.text("home/vms/p/hdd.qcow2")),
    );
    s.run(&["run", "p"]).failed(RUNNING);
}

#[test]
fn a_loop_device_with_nothing_attached_is_no_obstacle_one_unreadable_is() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    fs::create_dir_all(s.path("sys/loop1/loop")).unwrap();
    s.run(&["run", "p"]).ok();
    fs::create_dir(s.path("sys/loop1/loop/backing_file")).unwrap();
    s.run(&["run", "p"])
        .failed("Cannot tell whether this VM is already running");
}

#[test]
fn a_disk_whose_use_cannot_be_told_is_not_free() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    let unknown = "Cannot tell whether this VM is already running";
    s.stub("lsof", "#!/bin/sh\necho 'lsof: cannot look' >&2; exit 1\n");
    s.run(&["run", "p"]).failed(unknown);
    s.stub("lsof", "#!/bin/sh\nexit 2\n");
    s.run(&["run", "p"]).failed(unknown);
    s.stub("lsof", "#!/bin/sh\nexit 1\n");
    s.run(&["run", "p"]).ok();
    // What is attached cannot be listed.
    s.run_env(&[("QEMUMAC_SYSFS_BLOCK", "/no/such/place")], &["run", "p"])
        .failed(unknown);
    s.file("sys/loop0/loop/backing_file", "");
    s.run(&["run", "p"]).failed(unknown);
}

#[test]
fn macos_attachments_count() {
    let s = Sandbox::macos();
    s.installed("p", &[PPC]);
    let disk = s.text("home/vms/p/hdd.qcow2");
    s.stub(
        "hdiutil",
        &format!("#!/bin/sh\necho 'image-path      : {disk}'\n"),
    );
    s.run(&["run", "p"]).failed(RUNNING);
    s.stub("hdiutil", "#!/bin/sh\nexit 1\n");
    s.run(&["run", "p"]).failed("Cannot tell");
    s.stub("hdiutil", "#!/bin/sh\nexit 0\n");
    s.file(
        "user/.hcwd",
        "0\nA\t1\t{disk}\t0\t:\n".replace("{disk}", &disk),
    );
    s.run(&["run", "p"]).failed(RUNNING);
    s.file("user/.hcwd", "not what hfsutils writes\n");
    s.run(&["run", "p"]).failed("Cannot tell");
}

/// A VM the old script started holds no lock this program knows, so before any
/// start the system is asked who has the hard disk, on both systems. In use and
/// "cannot tell" both refuse, for a used disk and for an empty one.
#[test]
fn every_start_asks_who_has_the_hard_disk() {
    for s in [Sandbox::new(), Sandbox::macos()] {
        for (name, contents) in [("used", "system"), ("empty", "")] {
            s.vm(name, &[PPC]);
            s.disk(&format!("home/vms/{name}/hdd.qcow2"), contents);
            let refused = |why: &str| {
                let ran = s.run(&["run", name, "-y"]).failed(why);
                assert!(!ran.started(), "{}", s.os);
            };
            // The real lsof sees the file another process has open.
            let open = hold_open(&s.path(&format!("home/vms/{name}/hdd.qcow2")));
            refused(RUNNING);
            // and says who it is: a person can close only what they can find.
            refused(&format!("sleep (pid {}) has ", open.pid()));
            drop(open);
            for (stub, why) in [
                ("exit 0", RUNNING),
                ("exit 2", "Cannot tell whether"),
                ("echo trouble >&2; exit 1", "Cannot tell whether"),
                ("kill -9 $$", "Cannot tell whether"),
            ] {
                s.stub("lsof", &format!("#!/bin/sh\n{stub}\n"));
                refused(why);
            }
            // Neither tool anywhere.
            fs::remove_file(s.path("bin/lsof")).unwrap();
            let out = s
                .command(&["run", name, "-y"])
                .env("PATH", s.path("bin"))
                .output()
                .unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success()
                    && err.contains("sudo apt install lsof")
                    && err.contains("psmisc"),
                "{err}"
            );
        }
    }
}

#[test]
fn a_lock_that_cannot_be_made_refuses() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    fs::create_dir(s.path("home/vms/p/hdd.qcow2.qemumac.lock")).unwrap();
    s.run(&["run", "p"]).failed("Cannot use the lock file");
}

#[test]
fn what_cannot_be_read_about_attachments_is_unknown() {
    let s = Sandbox::macos();
    s.installed("p", &[PPC]);
    // hdiutil cannot be run at all.
    s.stub("hdiutil", "#!/no/such/shell\n");
    s.run(&["run", "p"]).failed("Cannot tell");
    s.stub("hdiutil", "#!/bin/sh\nexit 0\n");
    fs::create_dir_all(s.path("user/.hcwd")).unwrap();
    s.run(&["run", "p"]).failed("Cannot tell");
}

#[test]
fn fuser_answers_when_there_is_no_lsof() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    let only_stubs = |s: &Sandbox| {
        let mut c = s.command(&["run", "p"]);
        let out = c.env("PATH", s.path("bin")).output().unwrap();
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    fs::remove_file(s.path("bin/lsof")).ok();
    assert!(only_stubs(&s).contains("Cannot tell"), "neither tool");
    s.stub("fuser", "#!/bin/sh\necho \"$1:\" >&2; exit 0\n");
    assert!(only_stubs(&s).contains(RUNNING));
    s.stub("fuser", "#!/bin/sh\necho 'cannot stat' >&2; exit 1\n");
    assert!(only_stubs(&s).contains("Cannot tell"));
}

/// Two VMs whose disks are in one folder, as a user may arrange them. Neither
/// may write the other's PRAM or take its socket.
#[test]
fn two_disks_in_one_folder_share_no_pram_and_no_socket() {
    let s = Sandbox::new();
    for vm in ["a", "b"] {
        let disk = format!("HD_IMAGE=\"disks/{vm}.qcow2\"");
        s.vm(vm, &["ARCH=\"m68k\"", &disk]);
        s.disk(&format!("home/disks/{vm}.qcow2"), "system");
    }
    // Left by an earlier QemuMac, which gave both this one file.
    s.file("home/disks/pram.img", [7u8; 256]);
    let running = Running::start(&s, "a");
    let first = s.read("home/disks/pram.img");
    assert_eq!(first[123], 0xd9, "a has the file that was there");
    s.file("cd.iso", "cd");
    let ran = s
        .run(&["run", "b", "--iso", "cd.iso", "--boot-from-cd"])
        .ok()
        .says("gets its own");
    assert!(
        ran.arg("file=disks/b.qcow2.pram,format=raw,if=mtd"),
        "{}",
        ran.out
    );
    assert!(
        ran.out.contains("unix:path=disks/b.qcow2.sock,"),
        "{}",
        ran.out
    );
    assert_eq!(s.read("home/disks/pram.img"), first, "a's was not patched");
    // From then on b has its own, whether a runs or not.
    drop(running);
    let ran = s.run(&["run", "b"]).ok();
    assert!(
        ran.arg("file=disks/b.qcow2.pram,format=raw,if=mtd"),
        "{}",
        ran.out
    );
}

/// A PRAM_FILE that two configs name is one Mac's at a time.
#[test]
fn a_named_pram_file_is_used_by_one_vm_at_a_time() {
    let s = Sandbox::new();
    for vm in ["a", "b"] {
        s.installed(vm, &["ARCH=\"m68k\"", "PRAM_FILE=\"common.pram\""]);
    }
    let running = Running::start(&s, "a");
    let pram = s.read("home/common.pram");
    s.file("cd.iso", "cd");
    s.run(&["run", "b", "--iso", "cd.iso", "--boot-from-cd"])
        .failed("is in use by another VM");
    assert_eq!(s.read("home/common.pram"), pram, "not patched");
    drop(running);
    s.run(&["run", "b"]).ok();
}

/// A lock file that cannot be used is not somebody else using the disk: nothing
/// may tell the user to shut down a VM that is not running.
#[test]
fn a_lock_that_cannot_be_used_is_not_called_held() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    s.file("home/shared/shared-disk.img", common::mac_disk());
    // A folder where the lock file goes cannot be opened, even by root.
    let block = |disk: &str| {
        let lock = s.text(disk) + ".qemumac.lock";
        // An earlier start may have left the file.
        let _ = fs::remove_file(&lock);
        fs::create_dir(lock).unwrap();
    };
    block("home/shared/shared-disk.img");
    s.run(&["run", "p"])
        .ok()
        .says("is NOT attached")
        .says("Cannot use the lock file")
        .never("something else");
    s.run(&["shared", "list"])
        .failed("Cannot use the lock file")
        .never("is in use")
        .never("then retry");
    block("home/vms/p/hdd.qcow2");
    s.run(&["run", "p"])
        .failed("Cannot use the lock file")
        .never("running already");
    s.installed("q", &[M68K, "PRAM_FILE=\"common.pram\""]);
    block("home/common.pram");
    s.run(&["run", "q"])
        .failed("Cannot use the lock file")
        .never("another VM");
    // The pram.img beside a disk, which is tried before the disk's own.
    s.installed("r", &[M68K]);
    s.file("home/vms/r/pram.img", [0u8; 256]);
    block("home/vms/r/pram.img");
    s.run(&["run", "r"])
        .failed("Cannot use the lock file")
        .never("Another running VM");
}
