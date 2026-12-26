//! `new`, `list`, `doctor`, help, and the command line.

mod common;
use common::Sandbox;
use std::fs;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::process::Stdio;

#[test]
fn new_makes_a_config_and_no_disk() {
    let s = Sandbox::new();
    s.run(&[
        "new",
        "My Mac",
        "--arch",
        "ppc",
        "--installer",
        "macos_x_tiger",
        "--gpu",
        "radeon9700",
        "--description",
        "a \"quoted\" $thing",
    ])
    .ok()
    .says("Start it with: ")
    .says("run 'My Mac'")
    .never("--boot-from-cd");
    // No installer: a bare `run` would open a Mac with nothing to start from.
    s.run(&["new", "bare", "--arch", "m68k"])
        .ok()
        .says("run bare --iso CD.iso --boot-from-cd");
    fs::remove_dir_all(s.path("home/vms/bare")).unwrap();
    assert_eq!(s.names("home/vms/My Mac"), ["My Mac.conf"]);
    let ran = s.run(&["list"]).ok();
    assert_eq!(ran.out, "My Mac\tppc\ta \"quoted\" $thing\n");
    let text = String::from_utf8(s.read("home/vms/My Mac/My Mac.conf")).unwrap();
    assert!(text.contains("DISPLAY_GPU=\"radeon9700\""), "{text}");
    s.run(&["new", "My Mac", "--arch", "m68k"])
        .failed("already exists");
    assert_eq!(s.read("home/vms/My Mac/My Mac.conf"), text.as_bytes());
}

#[test]
fn new_from_the_menus_has_a_way_back() {
    let s = Sandbox::new();
    // ppc, then the number the menu gives "Back", then m68k.
    let shown = s.typed("2\n", &["new", "q"]).err;
    let back = shown
        .lines()
        .find_map(|l| l.strip_suffix(") Back"))
        .expect(&shown);
    // "Quit" is the next number, and leaves with nothing made.
    let quit = back.parse::<usize>().unwrap() + 1;
    assert!(shown.contains(&format!("\n{quit}) Quit")), "{shown}");
    s.typed(&format!("2\n{quit}\n"), &["new", "q"])
        .ok()
        .never("Invalid selection");
    assert!(!s.exists("home/vms/q"));
    s.typed(&format!("2\n{back}\n1\n1\nback again\n"), &["new", "q"])
        .ok();
    assert_eq!(s.run(&["list"]).out, "q\tm68k\tback again\n");
    let s2 = Sandbox::new();
    s2.typed("1\n1\nold one\n", &["new", "q"]).ok();
    assert_eq!(s2.run(&["list"]).out, "q\tm68k\told one\n");
    let s3 = Sandbox::macos();
    s3.typed("2\n1\n2\n\n", &["new", "g"]).ok();
    let text = String::from_utf8(s3.read("home/vms/g/g.conf")).unwrap();
    assert!(text.contains("radeon9700"), "{text}");
    s3.typed("", &["new", "h"]).failed("Exiting");
    assert!(!s3.exists("home/vms/h"));
}

#[test]
fn the_radeon_card_is_not_offered_on_linux() {
    let s = Sandbox::new();
    // An empty line at a menu shows it again, and at a question takes the
    // default.
    s.typed("\n2\n1\n\n", &["new", "g"])
        .ok()
        .never("Radeon 9700")
        .never("Invalid selection");
    let text = String::from_utf8(s.read("home/vms/g/g.conf")).unwrap();
    assert!(text.contains("DISPLAY_GPU=\"std\""), "{text}");
    assert!(text.contains("DESCRIPTION=\"g\""), "{text}");
}

#[test]
fn new_refuses_before_making_anything() {
    let s = Sandbox::new();
    for (args, why) in [
        (&["new", "../x", "--arch", "ppc"][..], "A VM name"),
        (&["new", ".x", "--arch", "ppc"], "A VM name"),
        (&["new", "a/b", "--arch", "ppc"], "A VM name"),
        (&["new", "x", "--arch", "arm"], "--arch must be"),
        (&["new", "x", "--installer", "macos_x_tiger"], "need --arch"),
        (
            &["new", "x", "--arch", "m68k", "--installer", "macos_x_tiger"],
            "No m68k installer",
        ),
        (
            &["new", "x", "--arch", "m68k", "--gpu", "radeon9700"],
            "--gpu needs --arch ppc",
        ),
        (
            &["new", "x", "--arch", "ppc", "--gpu", "voodoo"],
            "--gpu must be",
        ),
        (
            &["new", "x", "--arch", "ppc", "--description", "a\nb"],
            "one line",
        ),
    ] {
        s.run(args).failed(why);
        assert!(s.names("home/vms").is_empty(), "{args:?}");
    }
    s.file("home/iso/custom-software.json", "[");
    s.run(&["new", "x", "--arch", "ppc"])
        .failed("custom-software.json");
    assert!(s.names("home/vms").is_empty());
}

#[test]
fn list_says_which_config_is_broken() {
    let s = Sandbox::new();
    s.vm("good", &["ARCH=\"ppc\"", "DESCRIPTION=\"Good\""]);
    s.vm("bad", &["ARCH=\"ppc\"", "NONSENSE=1"]);
    let ran = s.run(&["list"]).says("good\tppc\tGood").says("NONSENSE");
    assert!(ran.out.contains("good"));
}

#[test]
fn help_and_mistakes() {
    let s = Sandbox::new();
    s.run(&["--help"]).ok().says("Usage: qemumac");
    s.run(&["run", "--help"]).ok().says("--boot-from-cd");
    s.run(&["shared", "--help"]).ok().says("/tmp/qemu-shared");
    s.run(&["--version"]).ok().says("qemumac 2.");
    s.run(&["nonsense"]).failed("Unknown command: nonsense");
    s.run(&["run", "--nonsense"])
        .failed("Unknown option: --nonsense");
    s.run(&["list", "a", "b"]).failed("Unknown argument: b");
    s.run(&["run", "--iso"]).failed("--iso needs a value");
    s.run(&["run", "--iso", "x"]).failed("No VM named");
}

#[test]
fn a_closed_pipe_is_not_a_fault() {
    let s = Sandbox::new();
    let mut child = s
        .command(&["list", "software"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panic") && !err.contains("fault"), "{err}");
}

#[test]
fn doctor_reports_and_changes_nothing() {
    let s = Sandbox::new();
    s.vm("a", &["ARCH=\"ppc\""]);
    let ran = s.run(&["doctor"]);
    ran.says("ok      qemu-system-ppc 11.0.3")
        .says("ok      VM a");
    assert_eq!(s.names("home/vms/a"), ["a.conf"]);
    s.vm("b", &["ARCH=\"pc\""]);
    s.run_env(&[("QEMU_STUB_VERSION", "7.0.0")], &["doctor"])
        .failed("too old")
        .says("broken  VM b");
    fs::remove_file(s.path("home/roms/800.ROM")).unwrap();
    s.run(&["doctor"]).says("downloaded when");
}

/// Status 127 is a QEMU whose libraries are gone, not an odd version.
#[test]
fn a_qemu_that_fails_when_asked_is_broken() {
    let s = Sandbox::new();
    s.vm("a", &["ARCH=\"ppc\""]);
    s.stub(
        "qemu-system-ppc",
        "#!/bin/sh\necho 'error while loading shared libraries: libx.so' >&2\nexit 127\n",
    );
    s.run(&["doctor"])
        .failed("broken")
        .says("it exited with 127")
        .says("libx.so");
    s.run(&["run", "a"])
        .failed("does not run: it exited with 127")
        // Only a build in qemu-install/ is one to set aside.
        .never("local build");
}

/// hfsutils has a second road on Linux, so doctor does not demand it there.
#[test]
fn only_macos_cannot_do_without_hfsutils() {
    for (s, needed) in [(Sandbox::new(), false), (Sandbox::macos(), true)] {
        let _ = fs::remove_file(s.path("tools/hcopy"));
        let _ = fs::remove_file(s.path("bin/hcopy"));
        let mut c = s.command(&["doctor"]);
        let out = c.env("PATH", s.path("bin")).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned()
            + &String::from_utf8_lossy(&out.stdout);
        assert_eq!(said.contains("missing hcopy"), needed, "{said}");
        assert_eq!(said.contains("hfsutils (optional)"), !needed, "{said}");
    }
}

/// What doctor looks for on Linux beyond what every sandbox has.
fn mounting_tools(s: &Sandbox) {
    for tool in ["sudo", "mount", "umount", "mountpoint"] {
        s.stub(tool, "#!/bin/sh\n");
    }
}

/// Without QEMU that is what is wrong, not every VM; and without sudo, `install`
/// is no next step.
#[test]
fn doctor_counts_one_cause_once_and_sends_nobody_round() {
    let s = Sandbox::new();
    mounting_tools(&s);
    s.vm("a", &["ARCH=\"ppc\""]);
    s.vm("b", &["ARCH=\"ppc\""]);
    fs::remove_file(s.path("bin/qemu-system-ppc")).unwrap();
    s.run(&["doctor"])
        .says("VMs a, b: not available here. It needs qemu-system-ppc")
        .says("1 problem. Next: run: ");
    fs::remove_file(s.path("bin/sudo")).unwrap();
    s.run(&["doctor"])
        .says("2 problems. Next: install the package sudo");
}

/// The last line says what to do next, and nothing that is not so.
#[test]
fn the_last_line_of_doctor_is_true() {
    let s = Sandbox::new();
    mounting_tools(&s);
    s.vm("a", &["ARCH=\"ppc\""]);
    s.run(&["doctor"]).says("All is ready. Next: ").says(" run");
    s.run_env(&[("DISPLAY", "")], &["doctor"])
        .says("no window can be opened here")
        .never("All is ready");
    fs::remove_dir_all(s.path("home/vms/a")).unwrap();
    s.run(&["doctor"]).says("make a Mac with");
    // With no vms folder, the first run makes it with the shipped Macs.
    fs::remove_dir(s.path("home/vms")).unwrap();
    s.run(&["doctor"]).says(" run").never("new NAME");
}

#[test]
fn doctor_names_the_package_when_lsof_and_fuser_are_missing() {
    for s in [Sandbox::new(), Sandbox::macos()] {
        let _ = fs::remove_file(s.path("bin/lsof"));
        let doctor = || {
            let mut c = s.command(&["doctor"]);
            let out = c.env("PATH", s.path("bin")).output().unwrap();
            String::from_utf8_lossy(&out.stderr).into_owned()
                + &String::from_utf8_lossy(&out.stdout)
        };
        let said = doctor();
        assert!(
            said.contains("missing lsof or fuser")
                && said.contains("sudo apt install lsof")
                && said.contains("psmisc"),
            "{said}"
        );
        s.stub("fuser", "#!/bin/sh\nexit 1\n");
        let said = doctor();
        assert!(said.contains("ok      lsof or fuser"), "{said}");
    }
}

#[test]
fn the_shipped_radeon_firmware_is_what_its_list_says() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/roms/radeon");
    let check = |tool: &str, args: &[&str]| {
        std::process::Command::new(tool)
            .args(args)
            .current_dir(dir)
            .output()
    };
    // macOS has shasum, Linux has both.
    let out = check("shasum", &["-c", "SHA1SUMS"])
        .or_else(|_| check("sha1sum", &["-c", "SHA1SUMS"]))
        .expect("shasum or sha1sum");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// The CI check of the list's addresses fails only for one that is gone.
#[test]
fn the_url_check_fails_only_for_a_gone_address() {
    let s = Sandbox::new();
    s.stub("jq", "#!/bin/sh\necho http://example.invalid/a\n");
    let passes_the_check = |s: &Sandbox| {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/ci/check-database-urls.sh"
        );
        std::process::Command::new("bash")
            .arg(script)
            .env("PATH", s.search_path())
            .output()
            .unwrap()
            .status
            .success()
    };
    for (answer, passes) in [
        ("200", true),
        ("500", true),
        ("000", true),
        ("404", false),
        ("410", false),
    ] {
        s.stub("curl", &format!("#!/bin/sh\necho {answer}\n"));
        assert_eq!(passes_the_check(&s), passes, "{answer}");
    }
    // FTP has no 404: curl's exit status says a file is not there.
    s.stub("jq", "#!/bin/sh\necho ftp://example.invalid/a\n");
    for (status, passes) in [(0, true), (7, true), (9, false), (78, false)] {
        s.stub("curl", &format!("#!/bin/sh\necho 000\nexit {status}\n"));
        assert_eq!(passes_the_check(&s), passes, "exit {status}");
    }
    // A database jq cannot read is no pass.
    s.stub("jq", "#!/bin/sh\nexit 4\n");
    assert!(!passes_the_check(&s));
}

/// Every name in the list is one that run takes, and new makes no other.
#[test]
fn a_vm_is_listed_and_run_by_one_name() {
    let s = Sandbox::new();
    s.vm("a", &["ARCH=\"ppc\""]);
    fs::create_dir(s.path("home/vms/copy")).unwrap();
    fs::copy(s.path("home/vms/a/a.conf"), s.path("home/vms/copy/a.conf")).unwrap();
    s.file("home/vms/a/b.conf", b"ARCH=\"ppc\"\n");
    let listed = s.run(&["list", "vms"]).ok().out;
    let names: Vec<&str> = listed
        .lines()
        .filter_map(|l| l.split('\t').next())
        .collect();
    assert_eq!(names, ["a", "a/b", "copy"]);
    for name in names {
        s.run(&["run", name]).never("Config file not found");
    }
    s.run(&["new", "q.conf", "--arch", "m68k"])
        .failed("nor ending in .conf");
    assert!(!s.exists("home/vms/q.conf"));
}

/// A tool that is only asked a question gets no terminal to read from.
#[test]
fn a_question_to_a_tool_reads_nothing_typed() {
    let s = Sandbox::new();
    s.stub(
        "qemu-system-ppc",
        "#!/bin/sh\nif read -r line; then echo \"QEMU emulator version 1.0.0\"; else echo \"QEMU emulator version 11.0.3\"; fi\n",
    );
    s.typed("leak\n", &["doctor"])
        .says("ok      qemu-system-ppc 11.0.3");
}

#[test]
fn a_new_config_holds_what_its_machine_has() {
    let s = Sandbox::new();
    s.run(&["new", "q", "--arch", "m68k"]).ok();
    s.run(&["new", "p", "--arch", "ppc"]).ok();
    let text = |n: &str| String::from_utf8(s.read(&format!("home/vms/{n}/{n}.conf"))).unwrap();
    let (q, p) = (text("q"), text("p"));
    for only_quadra in ["PRAM_FILE=", "HD_SCSI_ID=", "CD_SCSI_ID="] {
        assert!(
            q.contains(only_quadra) && !p.contains(only_quadra),
            "{q}{p}"
        );
    }
    assert!(
        p.contains("DISPLAY_GPU=") && !q.contains("DISPLAY_GPU="),
        "{q}{p}"
    );
}

#[test]
fn doctor_says_once_whether_a_window_can_be_opened() {
    let s = Sandbox::new();
    mounting_tools(&s);
    s.run(&["doctor"])
        .ok()
        .never("desktop session")
        .never("cannot open a window");
    s.run_env(&[("QEMU_STUB_DISPLAYS", "gtk")], &["doctor"])
        .failed("does not list sdl")
        .says("1 problem. Next: run: ");
    // Where it is run from is no fault of the setup.
    let away = s.run_env(&[("DISPLAY", "")], &["doctor"]).ok();
    assert_eq!(
        away.out.matches("no desktop session").count(),
        1,
        "{}",
        away.out
    );
}

/// qemu-img makes the same disks at any age; an emulator does not.
#[test]
fn doctor_calls_an_old_emulator_old_and_not_an_old_qemu_img() {
    let s = Sandbox::new();
    s.stub("qemu-img", "#!/bin/sh\necho 'qemu-img version 7.0.0'\n");
    s.run(&["doctor"]).says("ok      qemu-img 7.0.0");
    s.run_env(&[("QEMU_STUB_VERSION", "7.0.0")], &["doctor"])
        .failed("old     qemu-system-ppc 7.0.0")
        .says("old     qemu-system-m68k 7.0.0")
        .says("ok      qemu-img 7.0.0");
}

#[test]
fn doctor_ends_with_a_verdict_and_the_next_step() {
    let s = Sandbox::new();
    mounting_tools(&s);
    s.run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["doctor"])
        .ok()
        .says("All is ready. Next: ")
        .says(" new NAME");
    s.vm("a", &["ARCH=\"ppc\""]);
    s.run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["doctor"])
        .ok()
        .says("All is ready. Next: ")
        .says(" run");
    // Each of these would stop the start, so none of them is ok.
    s.vm("r", &["ARCH=\"ppc\"", "DISPLAY_GPU=\"radeon9700\""]);
    s.vm("s", &["ARCH=\"m68k\"", "AUDIO_BACKEND=\"nosuch\""]);
    s.vm("t", &["ARCH=\"ppc\"", "HD_IMAGE=\"vms\""]);
    s.run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["doctor"])
        .failed("n/a     VM r: not available here")
        .says("broken  VM s")
        .says("broken  VM t")
        .says("ok      VM a")
        .says("2 problems. Next: put right what is said above about VM s");
}

#[test]
fn doctor_on_a_healthy_install_is_ready_with_the_shipped_vms() {
    let s = Sandbox::new();
    mounting_tools(&s);
    s.run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["list"]).ok();
    std::fs::remove_dir(s.path("home/vms")).unwrap();
    s.run(&["list"]).ok();
    s.run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["doctor"])
        .ok()
        .says("n/a     VM power_mac_g4_tiger_3d: not available here")
        .says("All is ready.");
    // A default installer that no list has is a fault of the config.
    s.vm("z", &["ARCH=\"ppc\"", "DEFAULT_INSTALLER=\"nonsense\""]);
    s.run(&["doctor"])
        .failed("broken  VM z")
        .says("not in the software database");
}

#[test]
fn doctor_makes_no_folder() {
    let s = Sandbox::new();
    let out = s
        .command(&["doctor"])
        .env("QEMUMAC_HOME", s.path("not-yet"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("made by the first run"), "{said}");
    assert!(!s.exists("not-yet"));
}

/// The program's name is printed in messages, whatever bytes it holds.
#[test]
fn a_name_that_is_not_text_does_not_panic() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    let s = Sandbox::new();
    let out = s
        .command(&["run", "absent"])
        .arg0(std::ffi::OsStr::from_bytes(b"q\xffmac"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("list"));
}

/// An option that would do nothing is refused, never passed over.
#[test]
fn an_option_that_would_do_nothing_is_refused() {
    let s = Sandbox::new();
    for action in [&["list"][..], &["mount"], &["release"], &["get", "f"]] {
        let args = [&["shared"], action, &["--replace"]].concat();
        s.run(&args).failed("'shared put' only");
    }
    // Nothing on the shared disk is asked that --yes would answer.
    for action in [&["list"][..], &["put", "f"]] {
        let args = [&["shared"], action, &["--yes"]].concat();
        s.run(&args).failed("Unknown option: --yes");
    }
    for extra in [&["--replace"][..], &["--location", "local"]] {
        let args = [&["install", "--method", "packages"], extra].concat();
        s.run(&args).failed("go with a source build");
    }
    s.file("src", "payload");
    s.file(
        "home/iso/custom-software.json",
        format!(
            r#"{{"cds":{{"t":{{"name":"Test","filename":"t.iso","url":"file://{}"}}}}}}"#,
            s.text("src")
        ),
    );
    for extra in [&["--replace"][..], &["--disk", "d.img"]] {
        let args = [&["download", "t"], extra].concat();
        s.run(&args).failed("not put on the shared disk");
    }
    assert!(!s.exists("home/iso/t.iso"));
}

/// What is picked in the menus is what the VM gets.
#[test]
fn the_menus_answers_are_the_vms() {
    let config = |s: &Sandbox, vm: &str| {
        String::from_utf8(s.read(&format!("home/vms/{vm}/{vm}.conf"))).unwrap()
    };
    let s = Sandbox::macos();
    // ppc, the second installer, the standard card.
    let shown = s.typed("2\n3\n1\n\n", &["new", "g"]).ok().err;
    let installers = shown.split("(Optional)").nth(1).expect(&shown);
    let second = installers
        .lines()
        .find_map(|l| l.trim().strip_prefix("3) "));
    let second = second.expect(&shown);
    let text = config(&s, "g");
    assert!(text.contains("DISPLAY_GPU=\"std\""), "{text}");
    let list = s.run(&["list", "software"]).out;
    let mut named = list
        .lines()
        .filter(|l| l.split('\t').nth(2) == Some(second));
    let key = named.next().expect(&list).split('\t').next().unwrap();
    assert!(text.contains(&format!("\"{key}\"")), "{key}: {text}");
    // A Quadra has no card to choose.
    s.typed("1\n1\nold one\n", &["new", "q"]).ok();
    assert!(s.run(&["list"]).out.contains("q\tm68k\told one\n"));
}

/// With --arch nothing is asked: what is on stdin is not read.
#[test]
fn new_from_options_asks_nothing() {
    let s = Sandbox::new();
    s.typed("other\n", &["new", "x", "--arch", "ppc"]).ok();
    assert_eq!(s.run(&["list"]).out, "x\tppc\tx\n");
}

#[test]
fn a_full_disk_leaves_no_half_made_vm() {
    let s = Sandbox::new();
    let new = ["new", "full", "--arch", "ppc"];
    let mut command = s.command(&new);
    common::full_disk(&mut command);
    let out = command.output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && said.contains("Nothing was created"),
        "{said}"
    );
    assert!(!s.exists("home/vms/full"), "{:?}", s.names("home/vms/full"));
    // With room again, the same command works.
    s.run(&new).ok();
    assert_eq!(s.names("home/vms/full"), ["full.conf"]);
}

#[test]
fn help_for_a_word_that_is_no_command_says_so() {
    let s = Sandbox::new();
    s.run(&["frob", "--help"]).failed("Unknown command: frob");
}

#[test]
fn doctor_names_the_package_for_what_install_does_not_bring() {
    let s = Sandbox::new();
    // Neither sudo nor the mount tools are in a sandbox until they are stubbed.
    for (package, then) in [
        ("sudo", &["sudo"][..]),
        ("mount", &["mount", "umount"]),
        ("util-linux", &["mountpoint"]),
    ] {
        let ran = s.run(&["doctor"]);
        let said = format!("{}{}", ran.out, ran.err);
        let next = format!("Next: install the package {package}\n");
        assert!(said.contains(&next), "{said}");
        for tool in then {
            s.stub(tool, "#!/bin/sh\n");
        }
    }
}

/// A terminal of our own, and what was shown on it.
struct Terminal {
    keyboard: OwnedFd,
    screen: OwnedFd,
}

impl Terminal {
    fn new() -> Self {
        let (keyboard, screen) = common::terminal();
        Self { keyboard, screen }
    }

    /// An output of a program that goes to it.
    fn output(&self) -> Stdio {
        Stdio::from(self.screen.try_clone().unwrap())
    }

    fn shown(self) -> String {
        let mut shown = [0; 4096];
        let n = fs::File::from(self.keyboard).read(&mut shown).unwrap();
        String::from_utf8_lossy(&shown[..n]).into_owned()
    }
}

/// The messages of `frob`, with each output on a terminal or in a pipe.
fn messages(s: &Sandbox, term: &str, out_tty: bool, err_tty: bool) -> String {
    let terminal = Terminal::new();
    let mut command = s.command(&["frob"]);
    command.env("TERM", term).stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    if out_tty {
        command.stdout(terminal.output());
    }
    if err_tty {
        command.stderr(terminal.output());
    }
    let out = command.output().unwrap();
    if !err_tty {
        return String::from_utf8_lossy(&out.stderr).into_owned();
    }
    terminal.shown()
}

#[test]
fn colour_is_only_for_a_terminal() {
    let s = Sandbox::new();
    // https://no-color.org: any value but an empty one turns it off.
    for (value, coloured) in [("1", false), ("", true)] {
        let terminal = Terminal::new();
        let mut command = s.command(&["frob"]);
        command.env("TERM", "xterm").env("NO_COLOR", value);
        command
            .stdout(terminal.output())
            .stderr(terminal.output())
            .status()
            .unwrap();
        let shown = terminal.shown();
        assert_eq!(shown.contains('\x1b'), coloured, "NO_COLOR={value:?}");
    }
    for (term, out_tty, err_tty, coloured) in [
        ("xterm", true, true, true),
        ("xterm", true, false, false),
        ("xterm", false, true, false),
        ("", true, true, false),
    ] {
        let said = messages(&s, term, out_tty, err_tty);
        assert!(said.contains("Unknown command: frob"), "{said}");
        assert_eq!(
            said.contains('\x1b'),
            coloured,
            "{term:?} {out_tty} {err_tty}"
        );
    }
}

/// A printed command starts with the program as it was typed, so it can be
/// pasted.
#[test]
fn a_printed_command_names_this_program() {
    let s = Sandbox::new();
    s.run(&["run"]).failed(&format!(
        "Create one with: {} new my_mac",
        env!("CARGO_BIN_EXE_qemumac")
    ));
}

#[test]
fn quit_by_its_number_and_a_last_line_without_an_end() {
    let s = Sandbox::new();
    s.typed("3\n", &["new", "q"])
        .ok()
        .says("3) Quit")
        .says("Exiting");
    assert!(!s.exists("home/vms/q"));
    // Input that ends without a new line still answers the last question.
    s.typed("2\n1\nno newline", &["new", "g"]).ok();
    let text = String::from_utf8(s.read("home/vms/g/g.conf")).unwrap();
    assert!(text.contains("DESCRIPTION=\"no newline\""), "{text}");
}

/// Which Mac an item is for is said before anything is fetched.
#[test]
fn what_an_item_takes_is_in_the_list_the_menu_and_before_the_download() {
    let s = Sandbox::new();
    let myst = "Myst [68k Quadra, System 7.0.1 or later]";
    s.run(&["list", "software"])
        .ok()
        .says("\tMyst\t68k Quadra\tSystem 7.0.1 or later");
    let mut menu = String::new();
    for category in 1..=6 {
        menu += &s.typed(&format!("{category}\n"), &["download"]).err;
    }
    assert!(menu.contains(myst), "{menu}");
    s.run(&["download", "myst"]).says(myst);
}

#[test]
fn without_a_terminal_each_menu_names_what_answers_it() {
    let s = Sandbox::new();
    s.run(&["new", "x"])
        .failed("There is no terminal to choose at: pass --arch m68k or --arch ppc.");
    s.installed("a", &["ARCH=ppc"]);
    s.installed("b", &["ARCH=ppc"]);
    s.run(&["run"])
        .failed("There is no terminal to choose at: name the VM, as in ");
    s.run(&["run", "a"]).ok();
    s.file(
        "home/iso/custom-software.json",
        r#"{"cds":{"t":{"filename":"App","url":"file:///nothing","md5":null}}}"#,
    );
    s.run(&["download"])
        .failed("There is no terminal to choose at: name what to download, as in ");
}

/// Without a QemuMac folder there is no qemu-install/ to look at, least of all
/// one that happens to be where the command was typed.
#[test]
fn doctor_without_a_folder_takes_no_build_from_where_you_stand() {
    let s = Sandbox::new();
    common::program(
        &s.path("qemu-install/bin/qemu-system-ppc"),
        "#!/bin/sh\necho 'QEMU emulator version 1.0.0'\n",
    );
    let out = s
        .command(&["doctor"])
        .env("QEMUMAC_HOME", s.path("nowhere"))
        .env_remove("QEMUMAC_QEMU_INSTALL_DIR")
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    assert!(said.contains("nowhere"), "{said}");
    assert!(!said.contains("1.0.0"), "{said}");
}

/// lsof is in an sbin folder, which not every PATH has.
#[test]
fn lsof_is_found_outside_the_path() {
    let s = Sandbox::new();
    fs::rename(s.path("tools/lsof"), s.path("system-bin/lsof")).unwrap();
    s.run(&["doctor"]).says("ok      lsof or fuser");
}

#[test]
fn a_typed_description_is_one_line() {
    let s = Sandbox::new();
    s.typed("1\n1\nold\x16\rone\n", &["new", "q"]).ok();
    let conf = s.read("home/vms/q/q.conf");
    assert!(!conf.contains(&b'\r'), "{}", String::from_utf8_lossy(&conf));
}

/// QEMU takes a moment to start: each question is put to it once.
#[test]
fn doctor_asks_qemu_each_thing_once() {
    let s = Sandbox::new();
    for name in ["a", "b", "c"] {
        s.vm(name, &["ARCH=\"ppc\""]);
    }
    fs::rename(s.path("bin/qemu-system-ppc"), s.path("bin/real-ppc")).unwrap();
    s.stub(
        "qemu-system-ppc",
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            s.text("asked"),
            s.text("bin/real-ppc")
        ),
    );
    s.run(&["doctor"]).says("ok      VM c");
    let asked = String::from_utf8(s.read("asked")).unwrap();
    let mut different: Vec<&str> = asked.lines().collect();
    different.sort_unstable();
    different.dedup();
    assert_eq!(asked.lines().count(), different.len(), "{asked}");
}

#[test]
fn new_is_given_up_by_ending_the_input_at_the_description() {
    let s = Sandbox::new();
    s.typed("2\n1\n", &["new", "gone"]).failed("Exiting");
    assert!(!s.path("home/vms/gone").exists());
}

/// A new source file is mutated, or .cargo/mutants.toml says that it is not.
#[test]
fn every_source_file_is_mutated_or_named_as_left_out() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let config = std::fs::read_to_string(repo.join(".cargo/mutants.toml")).unwrap();
    let (_, left_out) = config.split_once("Not covered: ").unwrap();
    let left_out = left_out.lines().next().unwrap();
    for entry in std::fs::read_dir(repo.join("src")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(
            config.contains(&format!("\"src/{name}\",")) || left_out.contains(&name),
            "{name}"
        );
    }
}

#[test]
fn a_path_that_is_not_text_is_refused_and_said_to_be() {
    use std::os::unix::ffi::OsStrExt;
    let s = Sandbox::new();
    let odd = std::ffi::OsStr::from_bytes(b"d\xe9.img");
    for name in ["SHARED_DISK", "QEMUMAC_QEMU_INSTALL_DIR", "QEMUMAC_HOME"] {
        let out = s.command(&["list"]).env(name, odd).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("not UTF-8 text"), "{name}: {err}");
    }
}

/// macOS does not let such a name be made.
#[cfg(target_os = "linux")]
#[test]
fn a_vm_or_cd_whose_name_is_not_text_is_passed_over_and_said_to_be() {
    use std::os::unix::ffi::OsStrExt;
    let s = Sandbox::new();
    s.installed("p", &["ARCH=\"ppc\""]);
    let odd = |dir: &str, name: &[u8]| s.path(dir).join(std::ffi::OsStr::from_bytes(name));
    std::fs::create_dir_all(s.path("home/iso")).unwrap();
    std::fs::write(odd("home/iso", b"Syst\xe8me.toast"), "cd").unwrap();
    std::fs::create_dir(s.path("home/vms/odd")).unwrap();
    std::fs::write(odd("home/vms/odd", b"d\xe9.conf"), "ARCH=\"ppc\"\n").unwrap();
    s.typed("1\n1\n", &[])
        .says("Passed over, because its name is not UTF-8 text: iso/")
        .never(") Syst");
    s.run(&["doctor"])
        .says("Passed over, because its name is not UTF-8 text: vms/odd/")
        .never("VM odd");
}
