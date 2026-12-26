//! `install`, with stand-ins for Homebrew, apt, sudo, git and make. Nothing is
//! installed and nothing is asked of the network.

mod common;
use common::{program, Sandbox};
use sha2::{Digest, Sha256};
use std::fs;

/// Each stand-in notes its arguments. git "downloads" a source folder with a
/// configure script, and make "installs" the stub QEMU.
fn box_with_tools(os: &'static str, commit: &str) -> Sandbox {
    let mut s = Sandbox::new();
    s.os = os;
    let root = s.root.display().to_string();
    let note = format!("#!/bin/sh\necho \"$(basename \"$0\") $*\" >> '{root}/log'\n");
    for tool in ["brew", "apt-get", "pkg-config"] {
        s.stub(tool, &note);
    }
    s.stub(
        "sudo",
        &format!("{note}[ \"$1\" = apt-get ] && \"$@\"\nexit 0\n"),
    );
    s.stub(
        "git",
        &format!(
            r#"{note}case "$*" in
*rev-parse*) echo {commit} ;;
clone*|init*)
    for last; do :; done
    mkdir -p "$last"
    printf '#!/bin/sh\necho "configure $*" >> "{root}/log"\necho "configure-PATH $PATH" >> "{root}/log"\n' > "$last/configure"
    chmod +x "$last/configure" ;;
esac
"#
        ),
    );
    s.stub(
        "make",
        &format!(
            r#"{note}[ "$1" = install ] && {{
    mkdir -p "{root}/no-qemu/bin"
    cp "{root}/bin/qemu-system-m68k" "{root}/bin/qemu-system-ppc" "{root}/bin/qemu-img" "{root}/no-qemu/bin/"
}}
exit 0
"#
        ),
    );
    s
}

fn log(s: &Sandbox) -> String {
    fs::read_to_string(s.path("log")).unwrap_or_default()
}

const STABLE: &str = "88504569ca0b866453260fbc01f7990bbbf40b47";
/// The pin itself, so that moving it changes one line.
fn radeon() -> &'static str {
    let pin = include_str!("../src/install.rs")
        .split_once("const RADEON_COMMIT: &str = \"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(commit, _)| commit)
        .expect("RADEON_COMMIT in src/install.rs");
    assert_eq!(pin.len(), 40, "{pin}");
    pin
}

/// What a tool asks is not answered with what was typed for QemuMac.
#[test]
fn brew_reads_nothing_from_the_terminal() {
    let s = box_with_tools("macos", STABLE);
    s.stub(
        "brew",
        "#!/bin/sh\nif read -r line; then echo \"brew read $line\"; fi\n",
    );
    s.typed("leak\n", &["install", "--method", "packages", "-y"])
        .ok()
        .never("brew read");
}

/// Homebrew's binutils break a macOS build, so the folder of Apple's tools goes
/// first for make, ahead of anything on PATH.
#[test]
fn a_macos_build_uses_the_systems_own_tools_first() {
    let s = box_with_tools("macos", radeon());
    program(
        &s.path("system-bin/make"),
        &format!(
            "#!/bin/sh\necho \"apple-make $*\" >> '{}'\nexec '{}' \"$@\"\n",
            s.text("log"),
            s.text("bin/make")
        ),
    );
    s.run(&[
        "install",
        "--method",
        "radeon",
        "--location",
        "local",
        "--yes",
    ])
    .ok();
    let log = log(&s);
    assert!(log.contains("apple-make -j"), "{log}");
    assert!(log.contains("apple-make install"), "{log}");
    // The install into the system gets the same PATH through sudo.
    s.run(&[
        "install",
        "--method",
        "radeon",
        "--location",
        "global",
        "--replace",
        "--yes",
    ])
    .ok();
    let log = self::log(&s);
    let path = format!("sudo env PATH={}:", s.text("system-bin"));
    assert!(log.contains(&path), "{log}");
}

#[test]
fn packages_on_macos() {
    let s = box_with_tools("macos", STABLE);
    s.run(&["install", "--method", "packages"])
        .ok()
        .says("+ brew install qemu")
        .says("Installation Complete");
    assert_eq!(log(&s), "brew install hfsutils\nbrew install qemu\n");
}

#[test]
fn homebrew_is_asked_for_when_missing() {
    let s = box_with_tools("macos", STABLE);
    fs::remove_file(s.path("bin/brew")).unwrap();
    let mut c = s.command(&["install", "--method", "packages"]);
    let out = c.env("PATH", s.path("bin")).output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && text.contains("Homebrew is not installed"),
        "{text}"
    );
}

#[test]
fn packages_on_ubuntu_say_so_before_sudo() {
    let s = box_with_tools("linux", STABLE);
    s.run(&["install", "--method", "packages", "-y"])
        .ok()
        .says("need your password")
        .says("They install, with apt: curl lsof hfsutils qemu-system-gui qemu-system-misc qemu-system-ppc qemu-utils seabios")
        .says("+ sudo apt-get install -y qemu-system-gui qemu-system-misc qemu-system-ppc qemu-utils seabios");
    assert!(log(&s).starts_with("sudo apt-get update\n"));
}

/// Debian 13 has no hfsutils: the rest goes in, and what is lost is said.
#[test]
fn a_distribution_without_hfsutils_installs_all_else() {
    let s = box_with_tools("linux", STABLE);
    s.stub(
        "sudo",
        "#!/bin/sh\ncase \"$*\" in *hfsutils*) exit 100 ;; esac\n",
    );
    s.run(&["install", "--method", "packages", "-y"])
        .ok()
        .says("hfsutils was not installed")
        .says("carries no resource forks")
        .says("Installation Complete");
}

#[test]
fn a_package_that_fails_ends_the_installation() {
    let s = box_with_tools("linux", STABLE);
    s.stub("sudo", "#!/bin/sh\nexit 100\n");
    s.run(&["install", "--method", "packages", "-y"])
        .failed("This command failed: sudo apt-get update");
}

#[test]
fn a_local_source_build_records_what_was_built() {
    let s = box_with_tools("linux", STABLE);
    s.run(&["install", "--method", "stable", "--location", "local", "-y"])
        .ok();
    let log = log(&s);
    assert!(
        log.contains("--branch v11.2.0") && log.contains("make install"),
        "{log}"
    );
    assert!(
        log.contains(&format!("--prefix={}", s.text("no-qemu"))),
        "{log}"
    );
    let info = String::from_utf8(s.read("no-qemu/BUILD_INFO")).unwrap();
    assert!(
        info.contains(&format!("commit={STABLE}\nsha256=")),
        "{info}"
    );
    assert!(s.exists("home/qemu-source"), "kept");
}

/// A feature is asked for when pkg-config has its library, and BUILD_INFO
/// says which file was built and when.
#[test]
fn a_build_asks_for_what_is_there_and_records_what_it_made() {
    let s = box_with_tools("linux", STABLE);
    s.stub(
        "pkg-config",
        "#!/bin/sh\ncase $2 in gnutls|libpulse) exit 0 ;; esac\nexit 1\n",
    );
    s.stub("date", "#!/bin/sh\necho 2026-01-31T12:00:00Z\n");
    s.run(&["install", "--method", "stable", "--location", "local", "-y"])
        .ok();
    let built = s.read("no-qemu/bin/qemu-system-ppc");
    let sum = Sha256::digest(built)
        .iter()
        .fold(String::new(), |hex, b| format!("{hex}{b:02x}"));
    let log = log(&s);
    assert!(
        log.contains("--enable-gnutls") && !log.contains("--enable-png"),
        "{log}"
    );
    assert!(log.contains("--audio-drv-list=alsa,pa\n"), "{log}");
    assert_eq!(
        String::from_utf8(s.read("no-qemu/BUILD_INFO")).unwrap(),
        format!("commit={STABLE}\nsha256={sum}\nbuilt=2026-01-31T12:00:00Z\n")
    );
}

#[test]
fn a_global_build_installs_with_sudo() {
    let s = box_with_tools("linux", STABLE);
    s.run(&[
        "install",
        "--method",
        "stable",
        "--location",
        "global",
        "-y",
    ])
    .ok()
    // Said before the build, not by sudo's prompt half an hour in.
    .says("Its last step, into /usr/local, needs your password (sudo).");
    let log = log(&s);
    assert!(log.contains("--prefix=/usr/local"), "{log}");
    assert!(log
        .lines()
        .any(|l| l.starts_with("sudo env PATH=") && l.ends_with("make install")));
}

#[test]
fn a_moved_tag_is_not_built() {
    let s = box_with_tools("linux", "0000000000000000000000000000000000000000");
    s.run(&["install", "--method", "stable", "--location", "local", "-y"])
        .failed("The tag moved");
    assert!(!log(&s).contains("configure"));
}

#[test]
fn the_radeon_build_is_pinned_and_for_macos() {
    let s = box_with_tools("linux", radeon());
    s.run(&["install", "--method", "radeon", "--location", "local", "-y"])
        .failed("for macOS");
    let s = box_with_tools("macos", radeon());
    s.run(&["install", "--method", "radeon", "--location", "local", "-y"])
        .ok();
    assert!(log(&s).contains(&format!("fetch --depth 1 origin {}", radeon())));
    // A build without the card is not reported as complete.
    let s = box_with_tools("macos", radeon());
    s.run_env(
        &[("QEMU_STUB_NO_RADEON", "1")],
        &["install", "--method", "radeon", "--location", "local", "-y"],
    )
    .failed("does not have the ati-radeon-9700");
}

#[test]
fn an_earlier_source_folder_is_never_deleted_by_yes() {
    let s = box_with_tools("linux", STABLE);
    s.file("home/qemu-source/my-patch", "work");
    s.run(&["install", "--method", "stable", "--location", "local", "-y"])
        .failed("Kept qemu-source/");
    assert_eq!(s.read("home/qemu-source/my-patch"), b"work");
    s.run(&[
        "install",
        "--method",
        "stable",
        "--location",
        "local",
        "-y",
        "--replace",
    ])
    .ok();
    assert!(!s.exists("home/qemu-source/my-patch"));
}

const BUILD: [&str; 6] = ["install", "--method", "stable", "--location", "local", "-y"];

#[test]
fn a_fetch_that_fails_or_is_interrupted_is_simply_run_again() {
    // git leaves half a clone and fails, or Ctrl-C reaches QemuMac.
    for (then, code) in [("exit 128", 1), ("kill -INT $PPID; sleep 5", 130)] {
        let s = box_with_tools("linux", STABLE);
        let real = fs::read_to_string(s.path("bin/git")).unwrap();
        let half = format!(
            "#!/bin/sh\ncase \"$1\" in clone) for d; do :; done; echo half > \"$d/half\"; {then} ;; esac\n"
        );
        s.stub("git", &real.replacen("#!/bin/sh\n", &half, 1));
        let ran = s.run(&BUILD);
        assert_eq!(ran.code, code, "{}{}", ran.out, ran.err);
        let left = s.names("home");
        assert!(
            !left
                .iter()
                .any(|n| n.starts_with(".qemumac") || n == "qemu-source"),
            "{left:?}"
        );
        s.stub("git", &real);
        s.run(&BUILD).ok();
    }
}

#[test]
fn an_earlier_source_folder_stays_until_the_new_one_has_arrived() {
    let s = box_with_tools("linux", "0000000000000000000000000000000000000000");
    s.file("home/qemu-source/my-patch", "work");
    s.run(&[&BUILD[..], &["--replace"]].concat())
        .failed("The tag moved");
    assert_eq!(s.read("home/qemu-source/my-patch"), b"work");
}

#[test]
fn no_build_info_is_written_when_the_commit_cannot_be_read() {
    let s = box_with_tools("linux", STABLE);
    let real = fs::read_to_string(s.path("bin/git")).unwrap();
    let blind = "#!/bin/sh\ncase \"$*\" in *rev-parse*) exit 128 ;; esac\n";
    s.stub("git", &real.replacen("#!/bin/sh\n", blind, 1));
    // With a tag of the user's choosing there is no commit to compare with.
    s.run_env(&[("QEMU_STABLE_TAG", "v11.1.0")], &BUILD)
        .failed("BUILD_INFO was not written");
    assert!(!s.exists("no-qemu/BUILD_INFO"));
}

/// Linux needs lsof to tell whether a disk is in use; macOS ships it.
#[test]
fn a_linux_installation_without_lsof_is_not_reported_as_complete() {
    for os in ["linux", "macos"] {
        let s = box_with_tools(os, STABLE);
        fs::remove_file(s.path("tools/lsof")).unwrap();
        let ran = s.run(&["install", "--method", "packages", "-y"]);
        if os == "linux" {
            ran.failed("Missing lsof").never("Error: \n");
        } else {
            ran.never("Missing lsof");
        }
    }
}

/// With the method on the command line there is no menu to go back to.
#[test]
fn where_to_install_offers_no_way_back_to_a_menu_never_shown() {
    let s = box_with_tools("linux", STABLE);
    s.typed("3\n", &["install", "--method", "stable"])
        .ok()
        .says("Exiting");
    assert!(!log(&s).contains("configure"));
}

#[test]
fn the_first_place_in_the_menu_is_the_local_one() {
    let s = box_with_tools("linux", STABLE);
    s.typed("1\n", &["install", "--method", "stable", "-y"])
        .ok();
    assert!(log(&s).contains(&format!("--prefix={}", s.text("no-qemu"))));
}

#[test]
fn menus_and_an_old_qemu() {
    let s = box_with_tools("linux", STABLE);
    s.typed("1\ny\n", &["install"])
        .says("Installation Complete");
    s.run_env(
        &[("QEMU_STUB_VERSION", "6.2.0")],
        &["install", "--method", "packages", "-y"],
    )
    .failed("too old");
    s.run(&["install", "--method", "brew"])
        .failed("--method needs");
}

#[test]
fn nothing_happens_when_the_answer_is_no_one() {
    let s = box_with_tools("linux", STABLE);
    s.typed("", &["install"]).failed("Exiting");
    assert_eq!(log(&s), "");
}

#[test]
fn ubuntu_gets_lsof_and_an_unreadable_version_is_said_to_be_unreadable() {
    let s = box_with_tools("linux", STABLE);
    let ran = s.run_env(
        &[("QEMU_STUB_VERSION", "")],
        &["install", "--method", "packages", "-y"],
    );
    let ran = ran.says("Could not read the QEMU version").says("lsof");
    ran.never("too old");
    assert!(
        log(&s).contains("apt-get install -y curl lsof\n"),
        "{}",
        log(&s)
    );
}

/// Nothing runs, with or without sudo, after a no.
#[test]
fn a_no_at_the_terminal_installs_nothing() {
    let s = box_with_tools("linux", STABLE);
    s.answered("n\n", &["install", "--method", "packages"])
        .says("need your password")
        .failed("Nothing installed");
    assert_eq!(log(&s), "");
    s.answered("n\n", &BUILD[..5]).failed("Nothing installed");
    assert_eq!(log(&s), "");
    // A yes to the build is not a yes to the commands that need sudo.
    s.answered("y\nn\n", &BUILD[..5])
        .says("need your password")
        .failed("Nothing installed");
    assert_eq!(log(&s), "");
}

/// A source folder may hold the user's changes: only a yes, or --replace,
/// deletes it.
#[test]
fn an_earlier_source_folder_is_deleted_only_on_a_yes() {
    let s = box_with_tools("linux", STABLE);
    s.file("home/qemu-source/my-patch", "work");
    for answer in ["y\ny\nn\n", "y\ny\n\n"] {
        s.answered(answer, &BUILD[..5])
            .says("Delete it and download again?")
            .failed("Kept qemu-source/");
        assert_eq!(s.read("home/qemu-source/my-patch"), b"work");
    }
    s.answered("y\ny\ny\n", &BUILD[..5]).ok();
    assert!(!s.exists("home/qemu-source/my-patch"));
}

/// A branch or tag of the user's own is built as it is: there is no commit to
/// hold it to.
#[test]
fn a_branch_or_tag_of_your_own_is_built_without_the_pin() {
    let elsewhere = "1111111111111111111111111111111111111111";
    for (os, method, name, value) in [
        ("macos", "radeon", "RADEON_QEMU_BRANCH", "mine"),
        ("linux", "stable", "QEMU_STABLE_TAG", "v99.0.0"),
    ] {
        let s = box_with_tools(os, elsewhere);
        let args = ["install", "--method", method, "--location", "local", "-y"];
        s.run_env(&[(name, value)], &args).ok();
        let log = log(&s);
        assert!(
            log.contains(&format!("clone --depth 1 --branch {value} ")),
            "{log}"
        );
        let info = String::from_utf8(s.read("no-qemu/BUILD_INFO")).unwrap();
        assert!(info.contains(&format!("commit={elsewhere}\n")), "{info}");
    }
}

#[test]
fn an_optional_package_that_fails_does_not_end_the_build() {
    let s = box_with_tools("linux", STABLE);
    s.stub(
        "sudo",
        "#!/bin/sh\n[ \"$1\" = apt-get ] && exec \"$@\"\nexit 0\n",
    );
    let apt = format!(
        "#!/bin/sh\necho \"apt-get $*\" >> '{}'\ncase \"$*\" in *libgnutls28-dev*) exit 100 ;; esac\n",
        s.text("log")
    );
    s.stub("apt-get", &apt);
    s.run(&["install", "--method", "stable", "--location", "local", "-y"])
        .ok()
        .says("Some optional packages could not be installed")
        .says("Installation Complete");
    assert!(log(&s).contains("make install"), "{}", log(&s));
}

/// QemuMac starts a Quadra in 800x600x24 and others; a QEMU that has not
/// those modes is not a finished installation.
#[test]
fn a_qemu_without_the_display_modes_is_not_reported_as_installed() {
    let s = box_with_tools("linux", STABLE);
    s.run_env(
        &[("QEMU_STUB_NO_MODES", "1")],
        &["install", "--method", "stable", "--location", "local", "-y"],
    )
    .failed("does not know the display modes");
}

#[test]
fn packages_on_ubuntu_without_sudo_say_how_to_get_it() {
    let s = box_with_tools("linux", STABLE);
    fs::remove_file(s.path("bin/sudo")).unwrap();
    s.run(&["install", "--method", "packages", "-y"])
        .failed("sudo is not installed")
        .says("apt-get install -y sudo")
        .never("No such file");
}

/// `run` takes a build in qemu-install/ before the installed QEMU, so one that
/// is broken must not end in "complete", and neither may send the user round.
#[test]
fn a_broken_local_build_is_judged_and_the_way_out_is_said() {
    let s = box_with_tools("linux", STABLE);
    let ppc = s.path("no-qemu/bin/qemu-system-ppc");
    program(&ppc, "#!/bin/sh\necho libgone >&2\nexit 127\n");
    let said = "local build in ";
    s.run(&["install", "--method", "packages", "-y"])
        .failed("Installation is incomplete")
        .says("libgone")
        .says(said)
        .says("change QEMUMAC_QEMU_INSTALL_DIR")
        .never("Installation Complete");
    s.installed("p", &["ARCH=\"ppc\""]);
    s.run(&["run", "p"]).failed("does not run").says(said);
}

#[test]
fn without_a_terminal_the_answering_option_is_named_and_answers() {
    let s = box_with_tools("linux", STABLE);
    s.run(&["install"])
        .failed("There is no terminal to choose at: pass --method packages, stable or radeon.")
        .never("How should");
    s.run(&["install", "--method", "stable", "-y"])
        .failed("pass --location local or --location global");
    s.run(&["install", "--method", "stable", "--location", "local", "-y"])
        .ok();
}

/// A build in qemu-install/ is one somebody waited for: a new one says which
/// it is and asks, and -y is not the answer.
#[test]
fn a_local_build_does_not_silently_replace_the_one_there() {
    let s = box_with_tools("linux", STABLE);
    s.run(&BUILD).ok().says(&format!("Built commit {STABLE}"));
    let first = s.read("no-qemu/BUILD_INFO");
    let made = || log(&s).lines().filter(|l| l.starts_with("make ")).count();
    let before = made();
    // Without this the question about the source comes first.
    let again = || drop(fs::remove_dir_all(s.path("home/qemu-source")));
    again();
    s.run(&BUILD)
        .failed("Kept the build that is there. Pass --replace to replace it.")
        .says(&format!("holds a build already (commit {STABLE}, built "));
    assert_eq!((made(), s.read("no-qemu/BUILD_INFO")), (before, first));
    again();
    s.answered("n\n", &BUILD)
        .says("Replace it? [y/N]")
        .failed("Kept the build");
    again();
    s.answered("y\n", &BUILD).ok();
    again();
    s.run(&[&BUILD[..], &["--replace"]].concat()).ok();
    // One made by hand, or by the shell scripts, is a build too.
    again();
    fs::remove_file(s.path("no-qemu/BUILD_INFO")).unwrap();
    s.file("no-qemu/bin/qemu-system-ppc", "built");
    s.run(&BUILD)
        .failed("Kept the build")
        .says("which commit is not recorded");
}

/// Two builds at once would delete and write each other's folders.
#[test]
fn a_second_install_stops_and_says_who_has_the_folder() {
    let s = box_with_tools("linux", STABLE);
    fs::rename(s.path("bin/git"), s.path("bin/git.then")).unwrap();
    // The first one stays in its download until it is let go (or 30 s).
    s.stub(
        "git",
        &format!(
            "#!/bin/sh\ncase \"$1\" in clone) : > '{root}/cloning'; n=0; while [ ! -e '{root}/go' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done ;; esac\nexec git.then \"$@\"\n",
            root = s.root.display()
        ),
    );
    let build = ["install", "--method", "stable", "--location", "local", "-y"];
    let first = s
        .command(&build)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    for _ in 0..600 {
        if s.exists("cloning") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(s.exists("cloning"), "the first build never got to git");
    let holder = format!("Process {} has it.", first.id());
    let here = s.run(&build);
    // Another home has its own qemu-source/, but builds into the same place.
    let other = s.text("other-home");
    let elsewhere = s.run_env(&[("QEMUMAC_HOME", &other)], &build);
    s.file("go", "");
    let first = first.wait_with_output().unwrap();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    here.failed("Another install is using")
        .says("qemu-source")
        .says(&holder);
    elsewhere
        .failed("Another install is using")
        .says("no-qemu")
        .says(&holder);
    assert!(!s.exists("other-home/qemu-source"));
}

/// Meson looks for ar, ld and strip while it is configured, not while it makes.
#[test]
fn a_macos_build_is_configured_with_the_systems_own_tools_first() {
    let s = box_with_tools("macos", radeon());
    s.run(&["install", "--method", "radeon", "--location", "local", "-y"])
        .ok();
    let path = format!("configure-PATH {}:", s.text("system-bin"));
    assert!(log(&s).contains(&path), "{}", log(&s));
}

#[test]
fn an_empty_branch_is_no_branch() {
    let s = box_with_tools("macos", radeon());
    let args = ["install", "--method", "radeon", "--location", "local", "-y"];
    s.run_env(&[("RADEON_QEMU_BRANCH", "")], &args).ok();
    let log = log(&s);
    assert!(!log.contains("--branch"), "{log}");
    assert!(
        log.contains(&format!("fetch --depth 1 origin {}", radeon())),
        "{log}"
    );
}

#[test]
fn a_68k_qemu_is_held_to_the_same_as_the_ppc_one() {
    for (answers, refusal) in [
        (
            "*--version*) echo 'QEMU emulator version 7.2.0' ;;",
            "too old",
        ),
        (
            "*--version*) echo 'QEMU emulator version 11.0.3' ;; *'-display help'*) printf 'Available display backend types:\\nnone\\n' ;;",
            "cannot open a window",
        ),
    ] {
        let s = box_with_tools("linux", STABLE);
        s.stub(
            "qemu-system-m68k",
            &format!("#!/bin/sh\ncase \"$*\" in {answers} esac\n"),
        );
        s.run(&["install", "--method", "packages", "-y"])
            .failed(refusal);
    }
}

#[test]
fn a_file_called_qemu_source_is_left_and_nothing_is_fetched() {
    let s = box_with_tools("linux", STABLE);
    s.file("home/qemu-source", "mine");
    s.run(&[
        "install",
        "--method",
        "stable",
        "--location",
        "local",
        "--replace",
        "-y",
    ])
    .failed("is not a folder");
    assert_eq!(s.read("home/qemu-source"), b"mine");
    assert!(!log(&s).contains("clone"), "{}", log(&s));
}

/// Ctrl-C while the new source is looked at: the earlier one stays.
#[test]
fn an_interrupted_download_of_the_source_leaves_the_earlier_one() {
    let s = box_with_tools("linux", STABLE);
    let git = String::from_utf8(s.read("bin/git")).unwrap();
    let interrupted = git.replace("*rev-parse*) ", "*rev-parse*) kill -INT $PPID; ");
    s.stub("git", &interrupted);
    s.file("home/qemu-source/my-patch", "work");
    let ran = s.run(&[
        "install",
        "--method",
        "stable",
        "--location",
        "local",
        "--replace",
        "-y",
    ]);
    ran.failed("");
    assert_eq!(s.read("home/qemu-source/my-patch"), b"work");
}

#[test]
fn an_install_that_stops_part_way_leaves_no_commit_named() {
    let s = box_with_tools("linux", STABLE);
    s.run(&BUILD).ok();
    fs::rename(s.path("bin/make"), s.path("bin/make.then")).unwrap();
    s.stub(
        "make",
        "#!/bin/sh\n[ \"$1\" = install ] && exit 2\nexec make.then \"$@\"\n",
    );
    fs::remove_dir_all(s.path("home/qemu-source")).unwrap();
    s.run(&[&BUILD[..], &["--replace"]].concat()).failed("make");
    assert!(!s.exists("no-qemu/BUILD_INFO"));
}
