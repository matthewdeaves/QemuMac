//! A QemuMac folder of the test's own. PATH holds the stubs and a folder of
//! named links to the few real tools needed, never the PATH of the machine, so
//! a test means the same everywhere. HOME, the QemuMac folder, the QEMU install
//! folder and the places looked at are all inside the test's folder.

// Each test file is its own crate and uses only some of these helpers.
#![allow(dead_code)]

use std::fs;
use std::io::Write;
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Records nothing, answers the probes, and prints the command line it is
/// started with. With QEMU_HOLD set it then stays, as a running VM does.
const QEMU: &str = r#"#!/bin/sh
for a; do
    [ "$a" = --version ] && { echo "QEMU emulator version ${QEMU_STUB_VERSION-11.0.3}"; exit 0; }
done
prev=
for a; do
    case "$prev $a" in
    "-device screamer,help")
        [ -z "${QEMU_STUB_NO_RADEON:-}" ] || exit 1
        echo "  audiodev=<str>"; exit 0 ;;
    "-device help")
        echo 'name "VGA", bus PCI'
        [ -n "${QEMU_STUB_NO_RADEON:-}" ] || echo 'name "ati-radeon-9700", bus PCI'
        exit 0 ;;
    "-display help")
        printf 'Available display backend types:\nnone\n%s\n' "${QEMU_STUB_DISPLAYS-sdl
cocoa}"; exit 0 ;;
    "-audiodev help")
        printf 'Available audio drivers:\nnone\npa\ncoreaudio\n%s\n' "${QEMU_STUB_AUDIO-}"; exit 0 ;;
    esac
    prev=$a
done
case " $* " in
*" -monitor "*) ;;
*" -display cocoa,zoom-interpolation=on "*)
    [ -z "${QEMU_STUB_NO_SMOOTH:-}" ] || echo "Parameter 'zoom-interpolation' is unexpected"
    exit 1 ;;
*" -bios /nonexistent "*)
    [ -z "${QEMU_STUB_NO_MODES:-}" ] || echo 'qemu-system-m68k: unknown display mode'
    exit 1 ;;
*) exit 0 ;;
esac
printf '%s\n' "$@"
if [ -n "${QEMU_HOLD:-}" ]; then
    : > "$QEMU_HOLD/$$"
    exec sleep 60
fi
"#;

/// `create` touches the file; `map` says there is data when it is not empty.
const QEMU_IMG: &str = r#"#!/bin/sh
case "$1" in
--version) echo "qemu-img version 11.0.3" ;;
map) x=$(cat "$3"); if [ ${#x} -gt 4 ]; then d=true; else d=false; fi; echo "[{\"start\":0,\"data\":$d}]" ;;
create) printf 'QFI\373' > "$4" ;;
esac
"#;

/// What the program, the stubs and the CI scripts may use of the machine.
/// Anything else (git, brew, sudo, make, mount, fuser, pactl) is not found
/// unless a test stubs it.
const TOOLS: [&str; 12] = [
    "sh", "bash", "basename", "dirname", "mkdir", "chmod", "cp", "cat", "rm", "sleep", "ls", "date",
];
const NEEDED: [&str; 2] = ["curl", "lsof"];
/// There or not: the tests that need them say so.
const OPTIONAL: [&str; 14] = [
    "sha256sum",
    "shasum",
    "uname",
    "hformat",
    "hmount",
    "hpwd",
    "humount",
    "hls",
    "hcopy",
    "hdel",
    "hrename",
    "mv",
    "mkfifo",
    "zip",
];

pub fn find(tool: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    // lsof is in an sbin folder, which not every PATH has.
    std::env::split_paths(&path)
        .chain(["/usr/sbin".into(), "/sbin".into()])
        .map(|d| d.join(tool))
        .find(|p| p.is_file())
}

fn link_tools(into: &std::path::Path) {
    for tool in TOOLS.iter().chain(&NEEDED).chain(&OPTIONAL) {
        match find(tool) {
            // macOS's shasum is a script that looks for its other half beside
            // the name it was run by, so it is run by its own, not by a link's.
            Some(real) if *tool == "shasum" => {
                let script = format!("#!/bin/sh\nexec '{}' \"$@\"\n", real.display());
                program(&into.join(tool), &script);
            }
            Some(real) => std::os::unix::fs::symlink(real, into.join(tool)).unwrap(),
            None => assert!(
                OPTIONAL.contains(tool),
                "the tests need '{tool}' installed on this machine"
            ),
        }
    }
}

/// Write a script that is about to be run. Another process writes it: while
/// this one has a file open for writing, a test on another thread can start a
/// child that holds it too, and the script then "is busy" when it is run.
pub fn program(path: &std::path::Path, script: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut writer = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = writer.stdin.take().unwrap();
    pipe.write_all(script.as_bytes()).unwrap();
    drop(pipe);
    assert!(writer.wait().unwrap().success(), "{}", path.display());
}

/// Copy a program that is about to be run, by another process for the same
/// reason.
pub fn copy_program(from: impl AsRef<std::path::Path>, to: impl AsRef<std::path::Path>) {
    let copied = Command::new("cp")
        .arg("-p")
        .args([from.as_ref(), to.as_ref()])
        .status()
        .unwrap();
    assert!(copied.success(), "{}", to.as_ref().display());
}

pub struct Sandbox {
    pub root: PathBuf,
    pub os: &'static str,
}

pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Ran {
    #[allow(clippy::needless_pass_by_value)] // From takes its argument
    fn from(o: Output) -> Ran {
        Ran {
            code: o.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&o.stdout).into_owned(),
            err: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }

    #[track_caller]
    pub fn ok(self) -> Ran {
        assert_eq!(self.code, 0, "{}{}", self.out, self.err);
        self
    }

    #[track_caller]
    pub fn failed(self, saying: &str) -> Ran {
        assert_ne!(self.code, 0, "should have failed: {}{}", self.out, self.err);
        self.says(saying)
    }

    #[track_caller]
    pub fn says(self, text: &str) -> Ran {
        assert!(
            self.err.contains(text) || self.out.contains(text),
            "no '{text}' in:\n{}{}",
            self.out,
            self.err
        );
        self
    }

    /// The command this output advises: the line that has `words`, from the
    /// program's own path if it is one of its commands, and else from `words`.
    #[track_caller]
    pub fn advised(&self, words: &str) -> String {
        let all = format!("{}{}", self.err, self.out);
        let Some(line) = all.lines().find(|l| l.contains(words)) else {
            panic!("no '{words}' in:\n{all}");
        };
        let at = line.find(words).unwrap();
        let program = env!("CARGO_BIN_EXE_qemumac");
        line[line[..at].find(program).unwrap_or(at)..].to_string()
    }

    #[track_caller]
    pub fn never(self, text: &str) -> Ran {
        assert!(
            !self.err.contains(text) && !self.out.contains(text),
            "'{text}' in:\n{}{}",
            self.out,
            self.err
        );
        self
    }

    /// The QEMU command line has this argument.
    pub fn arg(&self, a: &str) -> bool {
        self.out.lines().any(|l| l == a)
    }

    pub fn started(&self) -> bool {
        self.arg("-monitor")
    }
}

impl Sandbox {
    pub fn new() -> Sandbox {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("t{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in [
            "home/vms",
            "home/iso",
            "home/roms",
            "bin",
            "tools",
            "system-bin",
            "user",
            "tmp",
            "sys",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let root = root.canonicalize().unwrap();
        link_tools(&root.join("tools"));
        let s = Sandbox { root, os: "linux" };
        s.file("home/roms/800.ROM", "rom");
        s.stub("qemu-system-m68k", QEMU);
        s.stub("qemu-system-ppc", QEMU);
        s.stub("qemu-img", QEMU_IMG);
        // Only local files: the tests never touch the network.
        let curl = s.text("tools/curl");
        s.stub(
            "curl",
            &format!("#!/bin/sh\nfor a; do case $a in http*|ftp*) echo \"network: $a\" >&2; exit 97 ;; esac; done\nexec '{curl}' \"$@\"\n"),
        );
        s.stub("hdiutil", "#!/bin/sh\nexit 0\n");
        s
    }

    pub fn macos() -> Sandbox {
        let mut s = Sandbox::new();
        s.os = "macos";
        s
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn text(&self, rel: &str) -> String {
        self.path(rel).to_string_lossy().into_owned()
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).symlink_metadata().is_ok()
    }

    pub fn file(&self, rel: &str, contents: impl AsRef<[u8]>) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    pub fn read(&self, rel: &str) -> Vec<u8> {
        fs::read(self.path(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    /// Names in a folder, sorted.
    pub fn names(&self, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path(rel))
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    pub fn stub(&self, name: &str, script: &str) {
        program(&self.path("bin").join(name), script);
    }

    /// A qcow2 image holding this; with nothing, a blank one.
    pub fn disk(&self, path: &str, holds: &str) {
        self.file(path, [b"QFI\xfb", holds.as_bytes()].concat());
    }

    /// vms/NAME/NAME.conf with these lines, and HD_IMAGE unless one is given.
    pub fn vm(&self, name: &str, lines: &[&str]) {
        let mut text = lines.join("\n");
        if !text.contains("HD_IMAGE=") {
            text += &format!("\nHD_IMAGE=\"vms/{name}/hdd.qcow2\"");
        }
        self.file(&format!("home/vms/{name}/{name}.conf"), text + "\n");
    }

    /// A VM whose hard disk has something on it.
    pub fn installed(&self, name: &str, lines: &[&str]) {
        self.vm(name, lines);
        self.disk(&format!("home/vms/{name}/hdd.qcow2"), "system");
    }

    /// `run NAME` with a CD, which is what an empty disk needs.
    pub fn run_cd(&self, name: &str) -> Ran {
        self.file("cd.iso", "cd");
        self.run(&["run", name, "--iso", "cd.iso"])
    }

    /// The stubs, then the real tools that are allowed.
    pub fn search_path(&self) -> String {
        format!("{}:{}", self.text("bin"), self.text("tools"))
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_qemumac"));
        c.args(args)
            .env_clear()
            .env("PATH", self.search_path())
            .env("QEMUMAC_SYSTEM_BIN", self.path("system-bin"))
            .env("QEMUMAC_SBIN", self.path("system-bin"))
            .env("HOME", self.path("user"))
            .env("TMPDIR", self.path("tmp"))
            .env("LANG", "C.UTF-8")
            .env("DISPLAY", ":0")
            .env("QEMUMAC_HOME", self.path("home"))
            .env("QEMUMAC_OS", self.os)
            .env("QEMUMAC_QEMU_INSTALL_DIR", self.path("no-qemu"))
            .env("QEMUMAC_SYSFS_BLOCK", self.path("sys"))
            .env("QEMUMAC_MOUNTS", self.path("table"))
            .env("QEMUMAC_SOUND_CARDS", self.path("cards"))
            .env("QEMUMAC_MOUNT_POINT", self.path("mnt"))
            .current_dir(&self.root)
            .stdin(Stdio::null());
        c
    }

    pub fn run(&self, args: &[&str]) -> Ran {
        Ran::from(self.command(args).output().unwrap())
    }

    pub fn run_env(&self, env: &[(&str, &str)], args: &[&str]) -> Ran {
        Ran::from(
            self.command(args)
                .envs(env.iter().copied())
                .output()
                .unwrap(),
        )
    }

    /// Run `line` as a person pasting it would: by a shell, where the command
    /// that printed it was typed.
    pub fn shell(&self, line: &str) -> Ran {
        let base = self.command(&[]);
        let mut shell = Command::new("sh");
        shell.args(["-c", line]).env_clear().stdin(Stdio::null());
        for (name, value) in base.get_envs() {
            if let Some(value) = value {
                shell.env(name, value);
            }
        }
        if let Some(dir) = base.get_current_dir() {
            shell.current_dir(dir);
        }
        Ran::from(shell.output().unwrap())
    }

    /// Run at a terminal, so that questions are asked, with these lines typed
    /// there before the first one.
    pub fn answered(&self, input: &str, args: &[&str]) -> Ran {
        let (keyboard, screen) = terminal();
        fs::File::from(keyboard.try_clone().unwrap())
            .write_all(input.as_bytes())
            .unwrap();
        let child = self
            .command(args)
            .stdin(screen)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let ran = Ran::from(child.wait_with_output().unwrap());
        drop(keyboard);
        ran
    }

    /// Run at a terminal with these lines typed at the menus, and then its end
    /// (Control-D, once for a line left open and again for each read after).
    pub fn typed(&self, input: &str, args: &[&str]) -> Ran {
        self.answered(&format!("{input}\x04\x04\x04\x04"), args)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

/// A new terminal: the end that types, and the end a program reads.
pub fn terminal() -> (OwnedFd, OwnedFd) {
    let (mut main, mut side) = (0, 0);
    // SAFETY: openpty fills in two descriptors, which are then owned here.
    unsafe {
        let none = std::ptr::null_mut();
        assert_eq!(
            libc::openpty(&raw mut main, &raw mut side, none, none.cast(), none.cast()),
            0
        );
        (OwnedFd::from_raw_fd(main), OwnedFd::from_raw_fd(side))
    }
}

/// The start of a Mac OS Standard disk with plenty free, as far as QemuMac
/// reads one.
pub fn mac_disk() -> Vec<u8> {
    let mut disk = vec![0u8; 8192];
    disk[1024..1026].copy_from_slice(b"BD");
    disk[1044..1048].copy_from_slice(&4096u32.to_be_bytes());
    disk[1058..1060].copy_from_slice(&u16::MAX.to_be_bytes());
    disk
}

/// Another process that has the file open, until dropped. The test itself never
/// opens it, so no other test's child can inherit the handle.
pub struct Holder(std::process::Child);

pub fn hold_open(file: &std::path::Path) -> Holder {
    let mut child = Command::new("sh")
        .args(["-c", "exec 3<\"$1\" && echo && exec sleep 60", "sh"])
        .arg(file)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = [0; 1];
    std::io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut ready).unwrap();
    Holder(child)
}

impl Holder {
    pub fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Make the command find every disk full: no file may grow, and the write that
/// would fails instead of killing the program.
pub fn full_disk(command: &mut Command) {
    no_file_over(command, 0);
}

/// The same for any file larger than this.
pub fn no_file_over(command: &mut Command, bytes: u64) {
    use std::os::unix::process::CommandExt;
    // SAFETY: only sets a limit and a signal to be ignored, in the child.
    unsafe {
        command.pre_exec(move || {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let none = libc::rlimit {
                rlim_cur: bytes,
                rlim_max: bytes,
            };
            libc::setrlimit(libc::RLIMIT_FSIZE, &raw const none);
            Ok(())
        })
    };
}
