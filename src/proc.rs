//! Running other programs.

use crate::fail::{Context, Fail, Result};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn note_signal(signal: libc::c_int) {
    SIGNAL.store(signal, Ordering::SeqCst);
}

const SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

/// While one of these lives, Ctrl-C is noted instead of ending the program, so
/// that partial files and mounts are cleared away on the way out.
pub struct Interruptible([libc::sighandler_t; 3]);

pub fn interruptible() -> Interruptible {
    let note = note_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    Interruptible(SIGNALS.map(|s| {
        // SAFETY: the handler only stores an atomic.
        let old = unsafe { libc::signal(s, note) };
        // A signal ignored for us, as nohup does with SIGHUP, stays ignored.
        if old == libc::SIG_IGN {
            // SAFETY: putting back what was there.
            unsafe { libc::signal(s, old) };
        }
        old
    }))
}

impl Drop for Interruptible {
    fn drop(&mut self) {
        // Whoever noted a signal leaves by it: see `check_interrupt`.
        for (s, old) in SIGNALS.into_iter().zip(self.0) {
            // SAFETY: putting back what was there.
            unsafe { libc::signal(s, old) };
        }
    }
}

/// Err, with the usual status (130 for Ctrl-C), once a signal was noted.
pub fn check_interrupt() -> Result<()> {
    match SIGNAL.load(Ordering::SeqCst) {
        0 => Ok(()),
        s => Err(Fail::quiet(128 + s)),
    }
}

/// Said before anything needs sudo: bare containers and some Debian installs
/// have none, and "No such file or directory" sends nobody anywhere.
pub fn require_sudo() -> Result<()> {
    if which("sudo").is_none() {
        crate::fail!("sudo is not installed, and this step needs it. As root (su -), run this with your user name in place of NAME, then log in again:\n  apt-get update && apt-get install -y sudo && usermod -aG sudo NAME");
    }
    Ok(())
}

pub fn which(name: &str) -> Option<PathBuf> {
    let executable = |p: &PathBuf| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(executable);
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|d| d.join(name))
            .find(executable)
    })
}

/// `which`, and then the system folders: lsof and fuser are in one, which not
/// every PATH has.
pub fn which_admin(name: &str) -> Option<PathBuf> {
    which(name).or_else(|| {
        let folders = std::env::var_os("QEMUMAC_SBIN").unwrap_or_else(|| "/usr/sbin:/sbin".into());
        std::env::split_paths(&folders).find_map(|d| which(&d.join(name).to_string_lossy()))
    })
}

pub fn require(tools: &[&str]) -> Result<()> {
    let missing: Vec<&str> = tools
        .iter()
        .copied()
        .filter(|t| which(t).is_none())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Fail::new(format!(
            "Not installed: {}. Run '{} install'.",
            missing.join(" "),
            crate::ui::me()
        )))
    }
}

/// Run with the terminal as it is. A signal noted meanwhile is passed on.
pub fn run(command: &mut Command) -> Result<ExitStatus> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .spawn()
        .context(|| format!("Could not run {name}"))?;
    wait(&mut child, &name)
}

/// `run`, keeping what the program says on stderr.
pub fn run_keeping_errors(command: &mut Command) -> Result<(ExitStatus, String)> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context(|| format!("Could not run {name}"))?;
    let pipe = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut said = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut said);
        }
        String::from_utf8_lossy(&said).into_owned()
    });
    let status = wait(&mut child, &name)?;
    Ok((status, reader.join().unwrap_or_default()))
}

/// Wait, soon at first and then less often; a signal noted meanwhile ends the
/// program waited for.
fn wait(child: &mut Child, name: &str) -> Result<ExitStatus> {
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = child
            .try_wait()
            .context(|| format!("Could not wait for {name}"))?
        {
            check_interrupt()?;
            return Ok(status);
        }
        if SIGNAL.load(Ordering::SeqCst) != 0 {
            let _ = child.kill();
            let _ = child.wait();
            check_interrupt()?;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(30));
    }
}

#[derive(Clone)]
pub struct Output {
    /// None when a signal ended it.
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.status == Some(0)
    }
    /// Both streams, for probes whose answers move between them.
    pub fn all(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

/// Run and collect what it says. None when it could not be started.
pub fn capture<I, S>(program: impl AsRef<OsStr>, args: I) -> Option<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    output_of(Command::new(program).args(args))
}

/// `capture`, for a command made ready by the caller.
pub fn output_of(command: &mut Command) -> Option<Output> {
    let out = command.stdin(Stdio::null()).output().ok()?;
    Some(Output {
        status: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}
