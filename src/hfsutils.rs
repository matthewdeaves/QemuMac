//! Running hfsutils. It keeps the volumes it has open, and which one is
//! current, in ~/.hcwd: one current volume to a user, whatever disk a command
//! means. So a command of ours gets a HOME of its own, and meets neither
//! another of ours on another disk nor what you hold open yourself.

use crate::fail::{Context, Fail, Result};
use crate::files::{self, Compared, Temp};
use crate::hfs::{self, Entry};
use crate::proc::{self, Output};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Hfsutils {
    /// Ours, with its own ~/.hcwd; None for yours.
    home: Option<Temp>,
}

impl Hfsutils {
    /// What you have open: `shared mount` leaves a volume there for you.
    pub fn yours() -> Hfsutils {
        Hfsutils { home: None }
    }

    /// A HOME of this command's own.
    pub fn private() -> Result<Hfsutils> {
        let home = Temp::folder(&std::env::temp_dir())?;
        Ok(Hfsutils { home: Some(home) })
    }

    pub fn command(&self, tool: &str) -> Command {
        let mut command = Command::new(tool);
        if let Some(home) = &self.home {
            command.env("HOME", &home.path);
        }
        command
    }

    /// Run and collect what it says. None when it could not be started. Any
    /// of these may write to the disk (hdel, hrename, hmount of one that was
    /// not closed cleanly), so each is shielded and waited for.
    pub fn capture<S: AsRef<OsStr>>(&self, tool: &str, args: &[S]) -> Option<Output> {
        proc::output_of(proc::shield(&mut self.command(tool)).args(args))
    }

    /// Whether it ran and said all was well.
    pub fn done<S: AsRef<OsStr>>(&self, tool: &str, args: &[S]) -> bool {
        self.capture(tool, args).is_some_and(|o| o.ok())
    }

    /// Copy from the disk. `mode`: -r for the data fork alone, -m for
    /// MacBinary.
    pub fn copy_from(&self, mode: &str, from: &OsStr, to: &OsStr) -> Result<bool> {
        Ok(proc::run(self.command("hcopy").arg(mode).arg(from).arg(to))?.success())
    }

    /// Copy the data of `from` to the disk, to its end whatever signal comes.
    pub fn copy_to(&self, from: &OsStr, to: &OsStr) -> Result<bool> {
        let mut command = self.command("hcopy");
        command.arg("-r").arg(from).arg(to);
        Ok(proc::run_to_its_end(&mut command)?.success())
    }

    /// The same open volume, under one more HOME: for a tool that is killed.
    /// hfsutils writes ~/.hcwd anew as it ends, and one killed in that moment
    /// leaves it empty, with no volume open for whatever comes next.
    fn apart(&self) -> Result<Hfsutils> {
        let from = self
            .home
            .as_ref()
            .map(|home| home.path.clone())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from));
        let apart = Hfsutils::private()?;
        if let (Some(from), Some(to)) = (from, &apart.home) {
            // Without it the tool finds no volume, and says so.
            let _ = std::fs::copy(from.join(".hcwd"), to.path.join(".hcwd"));
        }
        Ok(apart)
    }

    /// Whether the file `path` on the disk holds what `file` holds, compared
    /// as hcopy writes it out, so that the first difference ends it. None
    /// when it could not be read.
    pub fn holds(&self, path: &OsStr, file: &Path) -> Result<Option<bool>> {
        let apart = self.apart()?;
        let mut child = apart
            .command("hcopy")
            .arg("-r")
            .arg(path)
            .arg("-")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .context(|| "Could not run hcopy".into())?;
        let ours = std::fs::File::open(file);
        let compared = child
            .stdout
            .take()
            .zip(ours.ok())
            .map_or(Compared::EndedEarly, |(theirs, ours)| {
                files::compare(theirs, ours)
            });
        // Nothing more is wanted of it after a difference. One that stopped by
        // itself has to have ended well to be believed.
        if compared == Compared::Differ {
            let _ = child.kill();
        }
        let status = child.wait().context(|| "Could not wait for hcopy".into())?;
        proc::check_interrupt()?;
        Ok(match compared {
            Compared::Differ => Some(false),
            _ if !status.success() && compared == Compared::EndedEarly => None,
            compared => Some(compared == Compared::Same),
        })
    }

    /// File, folder or nothing under that name.
    pub fn entry(&self, path: &OsStr) -> Result<Entry> {
        let out = self.capture("hls", &[OsStr::new("-1dF"), path]);
        let text = out.as_ref().map(Output::all).unwrap_or_default();
        hfs::entry_of(&text)
            .filter(|_| out.is_some_and(|o| o.ok()))
            .ok_or_else(|| {
                Fail::new(format!(
                    "Could not read the shared disk: {}",
                    text.trim_end()
                ))
            })
    }

    /// The sizes of the resource and data forks of a file.
    pub fn fork_sizes(&self, path: &OsStr) -> Result<(u64, u64)> {
        let out = self.command("hls").arg("-ld").arg(path).output();
        out.ok()
            .filter(|o| o.status.success())
            .and_then(|o| hfs::fork_sizes(&o.stdout))
            .ok_or_else(|| Fail::new("Could not read the shared disk"))
    }
}
