//! One start at a time for each disk, and no disk taken as free unless it is
//! known to be.

mod common;
use common::{hold_open, Sandbox};
use std::fs;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

const PPC: &str = "ARCH=\"ppc\"";
const SHARED: &str = "home/shared/shared-disk.img";

fn hostname() -> String {
    let out = std::process::Command::new("hostname").output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().into()
}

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
    let mut all: Vec<Child> = (0..20)
        .map(|_| {
            s.command(&["run", "p"])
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
    let pram = s.read("home/vms/q/pram.img");
    s.run(&["run", "q", "--iso", "vms/q/q.conf", "--boot-from-cd"])
        .failed("being started or is running already");
    assert_eq!(s.read("home/vms/q/pram.img"), pram, "not patched");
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
    s.run(&["run", "p"]).failed("already running");
    drop(open);
    s.file(SHARED, "BD");
    let open = hold_open(&s.path(SHARED));
    s.run(&["run", "p"]).ok().says("is NOT attached");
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
    s.run(&["run", "p"]).failed("already running");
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
    s.run(&["run", "p"]).failed("already running");
    s.stub("hdiutil", "#!/bin/sh\nexit 1\n");
    s.run(&["run", "p"]).failed("Cannot tell");
    s.stub("hdiutil", "#!/bin/sh\nexit 0\n");
    s.file(
        "user/.hcwd",
        "0\nA\t1\t{disk}\t0\t:\n".replace("{disk}", &disk),
    );
    s.run(&["run", "p"]).failed("already running");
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
            s.file(&format!("home/vms/{name}/hdd.qcow2"), contents);
            let refused = |why: &str| {
                let ran = s.run(&["run", name, "-y"]).failed(why);
                assert!(!ran.started(), "{}", s.os);
            };
            // The real lsof sees the file another process has open.
            let open = hold_open(&s.path(&format!("home/vms/{name}/hdd.qcow2")));
            refused("already running");
            drop(open);
            for (stub, why) in [
                ("exit 0", "already running"),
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

/// The entry the shell version made: "<disk>.lock.<pid>-<random>".
fn shell_lock(s: &Sandbox, pid: u32, text: &str) -> String {
    let rel = format!("home/vms/p/hdd.qcow2.lock.{pid}-12345");
    s.file(&rel, text);
    rel
}

#[test]
fn a_vm_the_shell_version_started_keeps_its_disk() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    let me = std::process::id();
    let host = hostname();
    for text in [
        format!("{host}\n\nheld\n"),
        "elsewhere\nx\nheld\n".into(),
        String::new(),
    ] {
        let lock = shell_lock(&s, me, &text);
        let ran = s.run(&["run", "p"]).failed(&format!("Process {me} "));
        // A renamed computer is told apart, and what to do is said.
        if text.starts_with("elsewhere") {
            ran.says("called 'elsewhere'")
                .says(&format!("called '{host}'"))
                .says("delete that file");
        } else if text.is_empty() {
            // One that names no computer is not said to be on another.
            ran.says("If you are sure").never("called");
        }
        assert!(s.exists(&lock), "{text:?}");
        fs::remove_file(s.path(&lock)).unwrap();
    }
}

#[test]
fn what_an_ended_shell_start_left_is_cleared() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    let lock = shell_lock(&s, pid, &format!("{}\nsomething\nheld\n", hostname()));
    s.run(&["run", "p"]).ok();
    assert!(!s.exists(&lock));
    // The number now belongs to another process (this one).
    if cfg!(target_os = "linux") {
        let lock = shell_lock(
            &s,
            std::process::id(),
            &format!("{}\nboot 1\nheld\n", hostname()),
        );
        s.run(&["run", "p"]).ok();
        assert!(!s.exists(&lock));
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
    assert!(only_stubs(&s).contains("already running"));
    s.stub("fuser", "#!/bin/sh\necho 'cannot stat' >&2; exit 1\n");
    assert!(only_stubs(&s).contains("Cannot tell"));
}

#[test]
fn another_disks_shell_lock_is_not_this_ones() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    let me = std::process::id();
    let text = format!("{}\n\nheld\n", hostname());
    let others = [
        format!("home/vms/p/other.img.lock.{me}-1"),
        "home/vms/p/hdd.qcow2.lock.notes".to_string(),
    ];
    for o in &others {
        s.file(o, &text);
    }
    s.run(&["run", "p"]).ok();
    assert!(others.iter().all(|o| s.exists(o)));
}
