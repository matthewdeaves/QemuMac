//! The shared disk from the host: mounting it, and copying one file to or from
//! it. It is opened only when it is known to be free, and released however the
//! command ends. Through hfsutils on macOS, and on Linux for a Mac OS Standard
//! disk where hfsutils is installed; else through a Linux loop mount. The bytes
//! are copied as they are on every road.

use crate::config::DEFAULT_SHARED_DISK;
use crate::fail::{Context, Fail, Result};
use crate::files::{self, Temp};
use crate::hfs::{self, Entry, Kind, ReadOnly, Standard, VolumeStart};
use crate::hfsutils::Hfsutils;
use crate::host::Host;
use crate::inuse::{disk_use, hfs_volumes, Use};
use crate::lock::{DiskLock, Refused};
use crate::proc::{self, capture};
use crate::{fetch, macroman, run, ui};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const HFS_TOOLS: [&str; 7] = [
    "hmount", "hpwd", "humount", "hls", "hcopy", "hdel", "hrename",
];
const READ_ONLY_HELP: &str = "Linux does this to a volume that was not cleanly unmounted, for \
     example after a VM was stopped without shutting down. To repair it, start a VM, let Mac OS \
     check the disk, and shut down from its menu.";

/// What to say of a disk that Linux mounts read-only, from the reason its
/// header gives. Mac OS Standard is only ever unclean or locked.
fn read_only_help(why: Option<ReadOnly>) -> String {
    const JOURNAL: &str = "run in its Terminal: sudo diskutil disableJournal /Volumes/NAME (NAME is what the Mac calls the disk)";
    match why {
        Some(ReadOnly::Journaled) => format!(
            "It is journaled Mac OS Extended (HFS+), which Mac OS X makes by default and Linux does not write. To write to it from here, start a Mac OS X VM, {JOURNAL}, and shut down. Or copy the files inside a VM."
        ),
        Some(ReadOnly::Locked) => "The volume is marked as locked. Start a VM, unlock it there, and shut down.".into(),
        Some(ReadOnly::Unclean { journaled: true }) => format!(
            "{READ_ONLY_HELP} It is journaled Mac OS Extended (HFS+) as well, which Linux does not write: while the VM is up, {JOURNAL}."
        ),
        _ => READ_ONLY_HELP.into(),
    }
}

/// Said when the file is larger than the room there is.
fn require_room(name: &str, size: u64, free: Option<u64>, old: Option<u64>) -> Result<()> {
    let Some(free) = free.filter(|free| size > *free) else {
        return Ok(());
    };
    let mb = |bytes: u64| bytes.div_ceil(1 << 20);
    let mut message = format!(
        "'{name}' is {} MB and the shared disk has {} MB free, so nothing was copied.",
        mb(size),
        free >> 20
    );
    if let Some(old) = old {
        message += &format!(
            " Replacing needs room for both copies: the one there ({} MB) is kept until the new one is written. Move it to the Trash inside a VM and empty the Trash, or make room otherwise, then run this again.",
            mb(old)
        );
    } else {
        message += " Make room inside a VM, then run this again.";
    }
    Err(Fail::new(message))
}

/// How the disk is opened for a command.
enum Road {
    /// The user has mounted it: that mount is used, and left.
    Mounted,
    /// No sudo, and resource forks are kept.
    Hfsutils,
    Mount,
}

/// The shared disk this command works on, and how to name it to the user.
pub struct Shared<'a> {
    pub host: &'a Host,
    pub disk: String,
}

impl<'a> Shared<'a> {
    /// `--disk`, else SHARED_DISK, else the default.
    pub fn new(host: &'a Host, option: Option<&str>) -> Shared<'a> {
        let disk = option
            .map(|d| host.caller_dir.join(d).to_string_lossy().into_owned())
            .or_else(|| host.shared_override.clone())
            .unwrap_or_else(|| DEFAULT_SHARED_DISK.into());
        Shared { host, disk }
    }

    fn command(&self, what: &str) -> String {
        command_for(self.host, &self.disk, what)
    }

    fn path(&self) -> &Path {
        Path::new(&self.disk)
    }

    fn require_disk(&self) -> Result<()> {
        match fs::metadata(self.path()) {
            Ok(m) if m.is_file() => self.require_openable(),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(self.unreadable(&e)),
            _ => Err(Fail::new(format!(
                "Shared disk not found. Run a VM first to create it. ({})",
                self.disk
            ))),
        }
    }

    /// On a Mac the disk is opened by hfsutils, which reads Mac OS Standard
    /// alone, and would open the wrapper round an Extended volume.
    fn require_openable(&self) -> Result<()> {
        let kind = hfs::volume_kind(|at| self.volume_start(at));
        if self.host.macos && matches!(kind, Kind::Extended | Kind::Wrapped) {
            crate::fail!(
                "The shared disk is Mac OS Extended (HFS+), which QemuMac cannot open on macOS. Copy its files off inside a VM, then initialise it again there as Mac OS Standard (HFS), which erases it. ({})",
                self.disk
            );
        }
        Ok(())
    }

    fn unreadable(&self, why: &dyn std::fmt::Display) -> Fail {
        Fail::new(format!(
            "Could not read the shared disk {}: {why}\nWhat it holds is unknown, so do not initialise it. Check that you may read the file (ls -l) and that its drive is healthy.",
            self.disk
        ))
    }

    /// Which VM has the disk, and what to do about it.
    fn holder_advice(&self) -> String {
        let using: Vec<String> = run::vms()
            .into_iter()
            .filter(|(_, conf)| {
                run::load_config(&conf.to_string_lossy()).is_ok_and(|c| {
                    files::same_file(Path::new(&c.shared_disk), self.path())
                        && matches!(disk_use(self.host, Path::new(&c.hd_image)), Use::Busy(_))
                })
            })
            .map(|(name, _)| format!("'{name}'"))
            .collect();
        if using.is_empty() {
            format!(
                "Close the program that has it open, or run {}, then retry.",
                self.command("release")
            )
        } else {
            format!(
                "VM {} is running with it: shut down the Mac in it, then retry.",
                using.join(" and ")
            )
        }
    }

    fn lock(&self) -> Result<DiskLock> {
        DiskLock::take(self.path()).map_err(|r| match r {
            Refused::Held(who) => Fail::new(format!(
                "The shared disk is in use. {who} {}",
                self.holder_advice()
            )),
            Refused::Unusable(why) => Fail::new(why),
        })
    }

    /// The host may write only when the disk is known to be free.
    fn require_free(&self) -> Result<()> {
        let mut held = String::new();
        match disk_use(self.host, self.path()) {
            Use::Free => return Ok(()),
            Use::Busy(who) if who.is_empty() => {}
            Use::Busy(who) => held = format!("{who} has it open. "),
            Use::Unknown(why) => ui::error(&format!(
                "Cannot tell whether {} is in use. {why}",
                self.disk
            )),
        }
        Err(Fail::new(format!(
            "The shared disk is not free. {held}{}",
            self.holder_advice()
        )))
    }

    /// Why a mount failed.
    fn mount_failure(&self, errors: &str, advice: &str) -> Fail {
        ui::error(errors.trim_end());
        match self.require_volume() {
            Err(e) => e,
            Ok(()) => Fail::new(format!("Failed to mount the shared disk. {advice}")),
        }
    }

    /// Three answers that must not be confused: a disk that cannot be read, one
    /// that is blank, and one that holds something else. Only the blank one is
    /// ever to be initialised.
    fn require_volume(&self) -> Result<()> {
        let start =
            VolumeStart::read(|n| files::head(self.path(), n)).map_err(|e| self.unreadable(&e))?;
        if hfs::is_mac_disk(&start) {
            return Ok(());
        }
        if files::all_zero(self.path()).map_err(|e| self.unreadable(&e))? {
            crate::fail!("The shared disk is not initialised yet (it holds only zeros). Start a VM and initialise it there as Mac OS Standard (HFS).");
        }
        Err(Fail::new(format!(
            "{} holds data but no Mac OS volume, so it was left as it is. Do not initialise it if you want that data: move the file away, and the next VM start makes a new shared disk.",
            self.disk
        )))
    }

    /// What the disk holds at `at`; nothing if it cannot be read there.
    fn volume_start(&self, at: u64) -> VolumeStart {
        VolumeStart::read(|n| files::part(self.path(), at, n)).unwrap_or_default()
    }

    // ---- macOS: hfsutils ------------------------------------------------

    /// The one place that chooses the road, with the Mac OS Standard volume on
    /// the disk if it has one.
    fn road(&self) -> (Road, Option<Standard>) {
        let volume = hfs::standard_volume(|at| self.volume_start(at));
        let tools = || HFS_TOOLS.iter().all(|t| proc::which(t).is_some());
        let road = if !self.host.macos && self.mounted() {
            Road::Mounted
        } else if self.host.macos || (volume.is_some() && tools()) {
            Road::Hfsutils
        } else {
            Road::Mount
        };
        (road, volume)
    }

    /// Open with hfsutils. In your own HOME (`shared mount`) it refuses when a
    /// volume is open there already: releasing ours would leave yours no longer
    /// current. True when the disk can only be read.
    fn hfs_mount(
        &self,
        hfs: &Hfsutils,
        _held: &DiskLock,
        volume: Option<&Standard>,
    ) -> Result<bool> {
        proc::require(&HFS_TOOLS)?;
        self.require_free()?;
        if hfs.done("hpwd", &[""; 0]) {
            ui::error("hfsutils already has a volume of yours open, which is left alone.");
            return Err(Fail::new("Release it, then retry: humount"));
        }
        if let Some(Standard {
            partition: Some(n),
            partitions: partitions @ 2..,
            ..
        }) = volume
        {
            ui::info(&format!(
                "The disk has {partitions} partitions: using partition {n}."
            ));
        }
        match hfs.capture("hmount", &self.hmount_args(volume)) {
            Some(o) if o.ok() => Ok(o.all().contains("\" (locked)")),
            o => {
                let said = o.map_or("hmount did not run".into(), |o| o.all());
                // What a write that was cut off leaves behind. hmount names
                // the disk too, and a path may hold the same word.
                let advice = if said.replace(&self.disk, "").contains("b*-tree") {
                    DAMAGED
                } else {
                    "Is it a Mac OS Standard (HFS) disk?"
                };
                Err(self.mount_failure(&said, advice))
            }
        }
    }

    /// The disk, and the partition of it where it has a map.
    fn hmount_args(&self, volume: Option<&Standard>) -> Vec<String> {
        let partition = volume.and_then(|v| v.partition);
        std::iter::once(self.disk.clone())
            .chain(partition.map(|n| n.to_string()))
            .collect()
    }

    // ---- Linux: a loop mount --------------------------------------------

    fn mounted(&self) -> bool {
        capture(
            "mountpoint",
            ["-q".as_ref(), self.host.mount_point.as_os_str()],
        )
        .is_some_and(|o| o.ok())
    }

    /// The source, file system and options of what is mounted at the mount
    /// point.
    fn mount_entry(&self) -> Option<(String, String, String)> {
        let point = self
            .host
            .mount_point
            .canonicalize()
            .unwrap_or_else(|_| self.host.mount_point.clone());
        let table = fs::read_to_string(&self.host.mount_table).ok()?;
        table
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                (f.len() >= 4 && Path::new(&unescape(f[1])) == point)
                    .then(|| (f[0].into(), f[2].into(), f[3].into()))
            })
            .next_back()
    }

    /// Whether what is mounted there is this disk; None when that cannot be told.
    fn mount_holds(&self) -> Option<bool> {
        let (source, ..) = self.mount_entry()?;
        let Some(device) = source
            .strip_prefix("/dev/")
            .filter(|d| d.starts_with("loop"))
        else {
            return Some(false);
        };
        // loop0p2 is a partition of loop0, which knows the file.
        let whole = match device["loop".len()..].split_once('p') {
            Some((number, _)) => &device[.."loop".len() + number.len()],
            None => device,
        };
        let file = self.host.sys_block.join(whole).join("loop/backing_file");
        let backing = fs::read_to_string(file).ok()?;
        let backing = backing.trim_end_matches('\n');
        (!backing.is_empty()).then(|| files::same_file(Path::new(backing), self.path()))
    }

    /// Some(true) read-only, Some(false) writable, None unknown.
    fn read_only(&self) -> Option<bool> {
        let (.., options) = self.mount_entry()?;
        let has = |o: &str| options.split(',').any(|x| x == o);
        if has("ro") {
            Some(true)
        } else {
            has("rw").then_some(false)
        }
    }

    /// Whether what is mounted takes names as Mac OS Roman bytes: Linux does so
    /// for Mac OS Standard unless it was mounted to translate.
    fn mount_is_roman(&self) -> bool {
        self.mount_entry().is_some_and(|(_, kind, options)| {
            kind == "hfs" && !options.split(',').any(|o| o.starts_with("iocharset="))
        })
    }

    fn require_own_mount(&self) -> Result<()> {
        let point = self.host.mount_point.display().to_string();
        let advice = format!("sudo umount {}", ui::shell_word(&point));
        match self.mount_holds() {
            Some(true) => Ok(()),
            Some(false) => Err(Fail::new(format!(
                "What is mounted at {point} is not {}, so it was left alone. Unmount it with: {advice}",
                self.disk
            ))),
            None => Err(Fail::new(format!(
                "Cannot tell whether what is mounted at {point} is {}, so it was left alone. If it is, unmount it with: {advice}",
                self.disk
            ))),
        }
    }

    /// There is one mount point for every disk, so one mounting at a time: a
    /// second mount would cover the first, and take its files.
    fn lock_mount_point(&self) -> Result<DiskLock> {
        let point = &self.host.mount_point;
        DiskLock::take(point).map_err(|r| match r {
            Refused::Held(who) => Fail::new(format!(
                "Another command is using the mount point {}. {who} Wait for it, then retry.",
                point.display()
            )),
            Refused::Unusable(why) => Fail::new(why),
        })
    }

    /// Mount it, holding the disk's lock. `quiet` says only what went wrong.
    /// The lock returned keeps the mount point ours until it is dropped.
    fn linux_mount(&self, _held: &DiskLock, quiet: bool) -> Result<DiskLock> {
        // Refuse a busy disk, and one with nothing to mount, before asking for
        // a password; look again after it: the prompt may have waited long.
        self.require_free()?;
        self.require_volume()?;
        proc::require_sudo()?;
        say_why_sudo();
        if !sudo(&["-v"])?.success() {
            crate::fail!("Mounting needs sudo");
        }
        let point = &self.host.mount_point;
        let point_lock = self.lock_mount_point()?;
        // Looked at again under the lock: another disk may be there by now.
        if self.mounted() {
            crate::fail!(
                "Something is mounted at {} by now, so nothing was mounted over it. Wait for the other command, or unmount it with: sudo umount {}",
                point.display(),
                ui::shell_word(&point.to_string_lossy())
            );
        }
        fs::create_dir_all(point)
            .context(|| format!("Failed to create directory {}", point.display()))?;
        self.require_free()?;
        if !quiet {
            ui::info(&format!("Mounting shared disk: {}", self.disk));
        }
        // SAFETY: these cannot fail.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let options = format!("loop,rw,uid={uid},gid={gid}");
        let mut errors = String::new();
        for (kind, label) in [
            ("hfsplus", "Mac OS Extended (HFS+)"),
            ("hfs", "Mac OS Standard (HFS)"),
        ] {
            let out = self.mount_as(kind, &options, quiet)?;
            if out.status.success() {
                self.say_mounted(label, quiet);
                return Ok(point_lock);
            }
            errors = String::from_utf8_lossy(&out.stderr).into_owned();
        }
        let _ = fs::remove_dir(point);
        if errors.contains("unknown filesystem type") {
            errors += &hfs_support_hint();
        }
        Err(self.mount_failure(&errors, "The message above says why."))
    }

    /// One `sudo mount` as this type of HFS.
    fn mount_as(&self, kind: &str, options: &str, quiet: bool) -> Result<std::process::Output> {
        let point = &self.host.mount_point;
        if !quiet {
            ui::plain(&format!(
                "+ sudo mount -t {kind} -o {options} {} {}",
                ui::shell_word(&self.disk),
                ui::shell_word(&point.to_string_lossy())
            ));
        }
        Command::new("sudo")
            .args(["mount", "-t", kind, "-o", options])
            // mount's complaints are matched, so ask for them untranslated.
            .env("LC_ALL", "C")
            .arg(&self.disk)
            .arg(point)
            .output()
            .context(|| "Could not run sudo".into())
    }

    /// Linux mounts an unclean volume read-only however it was asked.
    fn say_mounted(&self, label: &str, quiet: bool) {
        match self.read_only() {
            Some(true) => ui::error(&format!(
                "Mounted as {label}, READ-ONLY. {}",
                read_only_help(self.read_only_reason())
            )),
            _ if quiet => {}
            Some(false) => ui::info(&format!("Mounted as {label} (read-write)")),
            None => ui::info(&format!(
                "Mounted as {label} (could not check whether it can be written to)"
            )),
        }
    }

    /// The start of the volume Linux mounts from this disk.
    fn linux_volume(&self) -> Option<VolumeStart> {
        hfs::linux_volume(|at| self.volume_start(at))
    }

    fn read_only_reason(&self) -> Option<ReadOnly> {
        hfs::read_only_reason(&self.linux_volume()?)
    }

    fn linux_umount(&self) -> bool {
        say_why_sudo();
        let done = sudo(&["umount".as_ref(), self.host.mount_point.as_os_str()])
            .is_ok_and(|s| s.success());
        if done {
            let _ = fs::remove_dir(&self.host.mount_point);
        }
        done
    }

    // ---- The commands ---------------------------------------------------

    pub fn mount(&self) -> Result<()> {
        self.require_disk()?;
        if self.host.macos {
            let lock = self.lock()?;
            ui::info(&format!("Opening shared disk with hfsutils: {}", self.disk));
            let locked = self.hfs_mount(&Hfsutils::yours(), &lock, self.road().1.as_ref())?;
            ui::success("Shared disk mounted via hfsutils");
            if locked {
                ui::error("It can only be read (is the file write-protected?).");
            }
            println!();
            ui::info("Use hfsutils commands to access files:");
            println!("  hls               # List files on the disk");
            println!("  hcopy -r file :   # Copy file TO the disk");
            println!("  hcopy -r :file .  # Copy file FROM the disk");
            println!(
                "  hcopy -m :file .  # The same for an application: MacBinary keeps both forks"
            );
            println!(
                "  {}  # Release the disk when done",
                self.command("release")
            );
            return Ok(());
        }
        if self.mounted() {
            self.require_own_mount()?;
            crate::fail!(
                "The shared disk is already mounted at {}. To unmount, run: {}",
                self.host.mount_point.display(),
                self.command("release")
            );
        }
        let lock = self.lock()?;
        let _point = self.linux_mount(&lock, false)?;
        ui::success(&format!(
            "Shared disk mounted at: {}",
            self.host.mount_point.display()
        ));
        ui::info(&format!(
            "Linux shows only the data fork of a file there. To copy an application off, release the disk, then run: {}",
            self.command("get NAME")
        ));
        ui::info(&format!(
            "Release it before starting a VM, or the VM runs without it: {}",
            self.command("release")
        ));
        Ok(())
    }

    pub fn release(&self) -> Result<()> {
        if self.host.macos {
            proc::require(&["humount"])?;
        }
        let volumes = hfs_volumes();
        let ours = volumes.as_ref().ok().and_then(|v| {
            v.iter()
                .find(|v| files::same_file(Path::new(&v.path), self.path()))
        });
        if let Some(ours) = ours {
            let _lock = self.lock()?;
            ui::info("Releasing shared disk");
            if !Hfsutils::yours().done("humount", &[&ours.path]) {
                crate::fail!(
                    "Could not release the shared disk. Try again, or run humount yourself."
                );
            }
        } else if !self.host.macos && self.mounted() {
            self.release_mount()?;
        } else {
            if let Err(why) = &volumes {
                crate::fail!("Cannot tell what hfsutils has open. {why}");
            }
            if volumes.is_ok_and(|v| !v.is_empty()) {
                ui::info("Other hfsutils volumes are left as they are.");
            }
            ui::info("The shared disk is not open");
            return Ok(());
        }
        ui::success("Shared disk released");
        Ok(())
    }

    fn release_mount(&self) -> Result<()> {
        self.require_own_mount()?;
        // Not while another command is copying to or from it.
        let _lock = self.lock()?;
        ui::info("Unmounting shared disk");
        if !self.linux_umount() {
            crate::fail!(
                "The shared disk is still mounted. Close any window, terminal or program using {} (cd out of it), then run again: {}",
                self.host.mount_point.display(),
                self.command("release")
            );
        }
        Ok(())
    }

    pub fn list(&self) -> Result<()> {
        self.require_disk()?;
        // A volume of ours that the user holds open is read as it is.
        let current = proc::which("hls").is_some()
            && hfs_volumes().is_ok_and(|v| {
                v.iter()
                    .any(|v| v.current && files::same_file(Path::new(&v.path), self.path()))
            });
        if current {
            return list_volume(&Hfsutils::yours());
        }
        let session = self.open()?;
        session.list()?;
        session.close()
    }

    /// Lock the disk and open it, for one command.
    fn open(&self) -> Result<Session<'_>> {
        // Before the lock, which would make a folder for a mistyped --disk.
        self.require_disk()?;
        let guard = proc::interruptible();
        let lock = self.lock()?;
        let mut session = Session {
            shared: self,
            release: false,
            via: Via::Mount { roman: false },
            read_only: false,
            hfs: Hfsutils::yours(),
            point: None,
            lock,
            _guard: guard,
        };
        match self.road() {
            (Road::Hfsutils, volume) => {
                session.hfs = Hfsutils::private()?;
                session.read_only = self.hfs_mount(&session.hfs, &session.lock, volume.as_ref())?;
                session.via = Via::Hfsutils;
                session.release = true;
            }
            (Road::Mounted, _) => {
                self.require_own_mount()?;
                ui::info(&format!(
                    "The shared disk is already mounted at {}",
                    self.host.mount_point.display()
                ));
            }
            (Road::Mount, volume) => {
                if volume.is_some() {
                    ui::info("Without hfsutils the disk is mounted with sudo, which carries no resource forks.");
                }
                session.point = Some(self.linux_mount(&session.lock, true)?);
                session.release = true;
            }
        }
        if session.via != Via::Hfsutils {
            session.via = Via::Mount {
                roman: self.mount_is_roman(),
            };
        }
        Ok(session)
    }

    /// Whether the disk can hold a file of this name.
    fn check_name(&self, name: &str) -> Result<()> {
        hfs::check_name(name)?;
        if matches!(self.road().0, Road::Hfsutils) {
            macroman::encode(name)?;
        }
        Ok(())
    }

    fn require_writable(&self, read_only: bool) -> Result<()> {
        if read_only {
            crate::fail!(
                "Linux can only read the shared disk, so nothing was copied or downloaded. {}",
                read_only_help(self.read_only_reason())
            );
        }
        Ok(())
    }

    /// Everything about the disk that can be known before a long download.
    pub fn check_ready(&self, name: &str, size: Option<u64>) -> Result<()> {
        self.check_name(name)?;
        self.require_disk()?;
        self.require_volume()?;
        let (road, volume) = self.road();
        match road {
            Road::Mounted => {
                self.require_own_mount()?;
                return self.require_writable(self.read_only() == Some(true));
            }
            Road::Hfsutils => proc::require(&HFS_TOOLS)?,
            Road::Mount => self.require_writable(self.read_only_reason().is_some())?,
        }
        self.require_free()?;
        let start = match volume {
            Some(volume) => Some(volume.start),
            None => self.linux_volume(),
        };
        let free = start.as_ref().and_then(hfs::free_bytes);
        if let (Some(size), Some(free)) = (size, free) {
            if size > free {
                crate::fail!(
                    "The download is {} MB and the shared disk has {} MB free. Make room inside a VM, then run this again.",
                    size.div_ceil(1 << 20),
                    free >> 20
                );
            }
        }
        Ok(())
    }

    /// Copy `file` onto the disk as `name`. The file is only read. The copy is
    /// made under another name and renamed, so a full disk cannot leave half a
    /// file under the real name, or lose the one that was there.
    pub fn put(&self, file: &Path, name: &str, replace: bool) -> Result<()> {
        // Refused before the disk is opened.
        self.check_name(name)?;
        let shown = file.display();
        // As you would type it: short when it is below where you are.
        let typed = file.strip_prefix(&self.host.caller_dir).unwrap_or(file);
        if file.is_dir() {
            crate::fail!(
                "'{shown}' is a folder, and only single files can be copied. A folder of plain files can be packed into one with:\n  zip -r folder.zip {}\nthen: {}\nA zip loses resource forks: pack Mac applications as .sit or MacBinary.",
                ui::shell_word(&typed.to_string_lossy()),
                self.command("put folder.zip")
            );
        }
        if !file.is_file() {
            crate::fail!("No such file ({shown})");
        }
        if self.host.macos && has_resource_fork(file) {
            crate::fail!(
                "'{shown}' has a resource fork, which this command cannot carry, so nothing was copied. Save it as a StuffIt archive (.sit) or as MacBinary (.bin), which keep the fork, and put that. A zip does not suit: StuffIt Expander cannot put the fork back together from it."
            );
        }
        // A copy says one or two lines.
        let session = self.open()?;
        let same = if session.via == Via::Hfsutils {
            session.put_hfs(file, name, replace)?
        } else {
            session.put_mounted(file, name, replace)?
        };
        session.close()?;
        if same {
            ui::success(&format!("'{name}' is already on the shared disk"));
        } else {
            ui::success(&format!("Copied to the shared disk: {name}"));
        }
        Ok(())
    }

    /// Copy `name` from the disk into `folder`. An existing file is never
    /// replaced.
    pub fn get(&self, name: &str, folder: &Path) -> Result<()> {
        hfs::check_name(name)?;
        if !folder.is_dir() {
            crate::fail!("There is no folder {} to copy into", folder.display());
        }
        let session = self.open()?;
        let temp = Temp::folder(folder)?;
        let copy = temp.path.join("file");
        ui::info(&format!("Copying '{name}' from the shared disk..."));
        let got = session.copy_out(name, &copy)?;
        let dest = match got {
            Got::MacBinary => folder.join(format!("{name}.bin")),
            Got::File | Got::DataFork => folder.join(name),
        };
        // Placed before the disk is released: a failing release must not lose the copy.
        if files::occupied(&dest) {
            if !files::same_contents(&copy, &dest) {
                let again = self.command(&format!("get {} OTHER_FOLDER", ui::shell_word(name)));
                crate::fail!(
                    "{} already exists and is different, so it was left alone.\nRename it and run this again, or copy into another folder that is there: {again}",
                    dest.display()
                );
            }
            ui::success(&format!(
                "{} is already the same as the one on the shared disk; nothing was copied",
                dest.display()
            ));
        } else {
            files::place_new(&copy, &dest)?;
            say_got(&got, name, &dest);
        }
        session.close()
    }
}

/// What a copy from the disk holds.
enum Got {
    File,
    /// Both forks, with the type and creator.
    MacBinary,
    /// From a mount, which shows nothing else.
    DataFork,
}

fn say_got(got: &Got, name: &str, dest: &Path) {
    let dest = dest.display();
    ui::success(&match got {
        Got::File => format!("Copied from the shared disk: {dest}"),
        Got::MacBinary => format!(
            "'{name}' has a resource fork, so it was saved as MacBinary, which keeps both forks: {dest}"
        ),
        Got::DataFork => format!("Copied the data fork of '{name}' from the shared disk: {dest}"),
    });
    if matches!(got, Got::DataFork) {
        ui::info(
            "A mounted disk does not show resource forks; if this file has one, it was not copied.",
        );
    }
}

/// macOS keeps a second fork beside a file's data.
fn has_resource_fork(file: &Path) -> bool {
    fs::metadata(file.join("..namedfork/rsrc")).is_ok_and(|m| m.len() > 0)
}

/// The mount table writes a space, tab, newline and backslash in octal.
fn unescape(field: &str) -> String {
    field
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// A copy that takes seconds is said first, so that it is not taken for a
/// hang and interrupted.
fn say_of_large(file: &Path, doing: impl Fn(u64) -> String) {
    const LARGE: u64 = 16 << 20;
    if let Some(size) = fs::metadata(file).ok().map(|m| m.len()) {
        if size >= LARGE {
            ui::info(&doing(size >> 20));
        }
    }
}

fn say_copying(file: &Path, name: &str) {
    say_of_large(file, |mb| format!("Copying '{name}' ({mb} MB)..."));
}

/// `qemumac shared <what>` for this disk, as the user has to type it.
pub fn command_for(host: &Host, disk: &str, what: &str) -> String {
    let mut out = format!("{} shared {what}", ui::me());
    if disk != DEFAULT_SHARED_DISK {
        out += &format!(" --disk {}", host.typed_path(disk));
    }
    out
}

fn sudo<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Result<std::process::ExitStatus> {
    // Not through proc::run: unmounting must still happen after Ctrl-C.
    Command::new("sudo")
        .args(args)
        .status()
        .context(|| "Could not run sudo".into())
}

/// sudo's own prompt says neither who wants the password nor what for. Said
/// only when it will ask.
fn say_why_sudo() {
    if !capture("sudo", ["-n", "-v"]).is_some_and(|o| o.ok()) {
        ui::info(
            "The shared disk is mounted and released with sudo, which asks for your password.",
        );
    }
}

/// Whether the disk's file `escaped` already holds what `file` holds.
fn same_as_on_disk(hfs: &Hfsutils, escaped: &OsStr, file: &Path, name: &str) -> Result<bool> {
    say_of_large(file, |mb| {
        format!("Comparing '{name}' ({mb} MB) with the one on the shared disk...")
    });
    match hfs.holds(escaped, file)? {
        Some(same) => Ok(same),
        None => Err(Fail::new(format!(
            "Could not read '{name}' on the shared disk, so it was left alone"
        ))),
    }
}

/// For a volume that was cut off while it was written.
const DAMAGED: &str = "It is damaged: write nothing more to it, keep a copy of its file, and see 'The shared disk' in the README.";

/// What to install when the kernel cannot mount HFS.
fn hfs_support_hint() -> String {
    let release = capture("uname", ["-r"])
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
    format!("\nThis kernel has no HFS support. On Ubuntu, add it with:\n  sudo apt install linux-modules-extra-{release}")
}

/// The resource fork of the file that a copy would replace.
#[derive(Clone, Copy)]
enum Fork {
    None,
    There,
    /// A mount on Linux shows only the data fork.
    Unseen,
}

fn confirm_replace(name: &str, fork: Fork, replace: bool) -> Result<()> {
    let fork = match fork {
        Fork::None => "",
        Fork::There => " The one there has a resource fork, which would be lost.",
        Fork::Unseen => {
            " A resource fork of the one there would be lost: a mounted disk does not show it."
        }
    };
    // --replace asks nothing, so it is said on its own.
    if replace && !fork.is_empty() {
        ui::info(fork.trim_start());
    }
    let question =
        format!("'{name}' is already on the shared disk and is different.{fork} Replace it?");
    let agreed = replace || ui::confirm(&question, false, false);
    proc::check_interrupt()?;
    if agreed {
        Ok(())
    } else {
        Err(Fail::new(format!(
            "Left '{name}' on the shared disk as it was.{fork} Pass --replace to replace it."
        )))
    }
}

fn folder_in_the_way(name: &str) -> Fail {
    Fail::new(format!(
        "'{name}' on the shared disk is a folder. Rename your file, or move the folder away inside a VM."
    ))
}

/// How an open disk is reached.
#[derive(Clone, Copy, PartialEq)]
enum Via {
    Hfsutils,
    Mount {
        /// File names are Mac OS Roman bytes there, not text.
        roman: bool,
    },
}

/// The disk, open for one command. Dropping releases what was opened here.
struct Session<'a> {
    shared: &'a Shared<'a>,
    release: bool,
    via: Via,
    read_only: bool,
    /// hfsutils in a HOME of this command's own, on that road.
    hfs: Hfsutils,
    /// Held while our mount is at the mount point.
    point: Option<DiskLock>,
    lock: DiskLock,
    _guard: proc::Interruptible,
}

impl Session<'_> {
    fn release_now(&mut self) -> bool {
        if !std::mem::take(&mut self.release) {
            return true;
        }
        if self.via == Via::Hfsutils {
            // A HOME of this command's own holds only what it opened.
            self.hfs.done("humount", &[""; 0])
        } else {
            self.shared.linux_umount()
        }
    }

    fn close(mut self) -> Result<()> {
        if self.release_now() {
            Ok(())
        } else {
            Err(Fail::new(format!(
                "The work was done, but the shared disk is still open: run {}",
                self.shared.command("release")
            )))
        }
    }

    fn mounted_path(&self, name: &str) -> Result<PathBuf> {
        Ok(self.shared.host.mount_point.join(self.disk_name(name)?))
    }

    /// `name` as the disk is given it.
    fn disk_name(&self, name: &str) -> Result<OsString> {
        if let Via::Hfsutils | Via::Mount { roman: true } = self.via {
            Ok(OsString::from_vec(macroman::encode(name)?))
        } else {
            Ok(name.into())
        }
    }

    /// Print what is on the disk.
    fn list(&self) -> Result<()> {
        let Via::Mount { roman } = self.via else {
            return list_volume(&self.hfs);
        };
        // ls always has lines of its own to show.
        if fs::read_dir(&self.shared.host.mount_point).is_ok_and(|mut d| d.next().is_none()) {
            say_empty();
            return Ok(());
        }
        let mut command = Command::new("ls");
        // Dates in English, so that only names need decoding.
        command
            .arg("-la")
            .arg(&self.shared.host.mount_point)
            .env("LC_ALL", "C");
        print_listing(command, roman)
    }

    fn put_mounted(&self, file: &Path, name: &str, replace: bool) -> Result<bool> {
        if self.shared.read_only() == Some(true) {
            crate::fail!(
                "The shared disk is mounted read-only, so nothing was copied. {}",
                read_only_help(self.shared.read_only_reason())
            );
        }
        let dest = self.mounted_path(name)?;
        if dest.is_dir() {
            return Err(folder_in_the_way(name));
        }
        let size = fs::metadata(file).map_or(0, |m| m.len());
        let free = fetch::free_bytes(&self.shared.host.mount_point);
        // The link itself, not what it points at: the rename replaces the link.
        let there = fs::symlink_metadata(&dest).ok();
        // Another length is another file, with nothing to read.
        if there
            .as_ref()
            .is_some_and(|m| m.is_file() && m.len() == size)
        {
            say_of_large(file, |mb| {
                format!("Comparing '{name}' ({mb} MB) with the one on the shared disk...")
            });
            if files::same_contents(file, &dest) {
                return Ok(true);
            }
        }
        require_room(name, size, free, there.as_ref().map(fs::Metadata::len))?;
        if there.is_some() {
            let fork = if !self.shared.host.macos {
                Fork::Unseen
            } else if has_resource_fork(&dest) {
                Fork::There
            } else {
                Fork::None
            };
            confirm_replace(name, fork, replace)?;
        }
        say_copying(file, name);
        let full = || "Could not copy the file to the shared disk (is it full?)".to_string();
        let partial = Temp::file(&self.shared.host.mount_point).context(full)?;
        copy_into(file, &partial.path).context(full)?;
        proc::check_interrupt()?;
        fs::rename(&partial.path, &dest)
            .context(|| "Could not copy the file to the shared disk".into())?;
        Ok(false)
    }

    fn put_hfs(&self, file: &Path, name: &str, replace: bool) -> Result<bool> {
        if self.read_only {
            crate::fail!("The shared disk can only be read (is the file write-protected?), so nothing was copied.");
        }
        let disk_name = self.disk_name(name)?;
        let escaped = OsString::from_vec(hfs::path_of(disk_name.as_bytes()));
        let there = self.hfs.entry(&escaped)?;
        if there == Entry::Folder {
            return Err(folder_in_the_way(name));
        }
        let size = fs::metadata(file).map_or(0, |m| m.len());
        let free = self.shared.road().1.and_then(|v| hfs::free_bytes(&v.start));
        if there == Entry::File {
            let (resource, data) = self.hfs.fork_sizes(&escaped)?;
            if resource == 0 && data == size && same_as_on_disk(&self.hfs, &escaped, file, name)? {
                return Ok(true);
            }
            require_room(name, size, free, Some(resource + data))?;
            let fork = if resource > 0 {
                Fork::There
            } else {
                Fork::None
            };
            confirm_replace(name, fork, replace)?;
        } else {
            require_room(name, size, free, None)?;
        }
        say_copying(file, name);
        // Random, so that it is no file of anybody's.
        let partial = format!(".partial-{}", files::hex(&files::random_bytes::<6>()?));
        let target = format!(":{partial}");
        // The last moment at which stopping costs nothing.
        proc::check_interrupt()?;
        let copied = self.hfs.copy_to(file.as_os_str(), target.as_ref());
        let stopped = proc::check_interrupt();
        if !matches!(copied, Ok(true)) || stopped.is_err() {
            // A copy that did not finish, or one no longer wanted.
            let removed = self.hfs.done("hdel", &[&target]);
            if !removed && !matches!(self.hfs.entry(target.as_ref()), Ok(Entry::None)) {
                ui::error(&format!(
                    "The unfinished copy could not be removed from the shared disk: {partial}"
                ));
            }
            self.require_readable()?;
            if stopped.is_err() && removed {
                ui::info("Stopped: the shared disk holds what it held before.");
            }
            stopped?;
            copied?;
            crate::fail!("Could not copy the file to the shared disk (is it full?)");
        }
        // From here the new copy is kept whatever happens.
        if there == Entry::File && !self.hfs.done("hdel", &[&escaped]) {
            crate::fail!(
                "Could not replace '{name}'. The new copy is on the shared disk as {partial}"
            );
        }
        let mut real = OsString::from(":");
        real.push(&disk_name);
        if !self.hfs.done("hrename", &[OsStr::new(&target), &real]) {
            crate::fail!("Could not rename the new copy: it is on the shared disk as {partial}");
        }
        Ok(false)
    }

    /// After a put that did not end well: whether the volume can still be
    /// opened, since a write that was cut off can leave one that cannot.
    fn require_readable(&self) -> Result<()> {
        // Opened afresh: what hfsutils noted of this session may be what is
        // broken, and not the disk.
        let fresh = Hfsutils::private()?;
        let args = self.shared.hmount_args(self.shared.road().1.as_ref());
        if fresh.done("hmount", &args) && fresh.done("hls", &["-a"]) {
            return Ok(());
        }
        Err(Fail::new(format!(
            "The shared disk can no longer be read. {DAMAGED}"
        )))
    }

    fn copy_out(&self, name: &str, to: &Path) -> Result<Got> {
        let folder = || {
            Fail::new(format!(
                "'{name}' on the shared disk is a folder, and get copies one file. Start a VM, pack the folder into one file there, then get that."
            ))
        };
        let missing = || {
            Fail::new(format!(
                "Not on the shared disk: {name}. See what is there with: {}",
                self.shared.command("list")
            ))
        };
        if self.via == Via::Hfsutils {
            let disk_name = self.disk_name(name)?;
            let escaped = OsString::from_vec(hfs::path_of(disk_name.as_bytes()));
            match self.hfs.entry(&escaped)? {
                Entry::None => return Err(missing()),
                Entry::Folder => return Err(folder()),
                Entry::File => {}
            }
            let (mode, got) = if self.hfs.fork_sizes(&escaped)?.0 > 0 {
                ("-m", Got::MacBinary)
            } else {
                ("-r", Got::File)
            };
            if !self.hfs.copy_from(mode, &escaped, to.as_os_str())? {
                crate::fail!("Could not copy '{name}' from the shared disk");
            }
            return Ok(got);
        }
        let from = self.mounted_path(name)?;
        if from.is_dir() {
            return Err(folder());
        }
        if !from.is_file() {
            return Err(missing());
        }
        copy_into(&from, to).context(|| "Could not copy the file from the shared disk".into())?;
        proc::check_interrupt()?;
        if fs::metadata(to).is_ok_and(|m| m.len() == 0) {
            crate::fail!(
                "'{name}' has nothing in its data fork and a mount shows nothing else, so nothing was copied: an application lives in its resource fork. If the disk is Mac OS Standard (HFS), install hfsutils, release the disk and get it again. Or pack it into an archive inside a VM."
            );
        }
        Ok(Got::DataFork)
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        if !self.release_now() {
            ui::error(&format!(
                "The shared disk is still open: run {}",
                self.shared.command("release")
            ));
        }
    }
}

fn say_empty() {
    ui::info("The shared disk is empty");
}

/// The volume hfsutils has current.
fn list_volume(hfs: &Hfsutils) -> Result<()> {
    let mut command = hfs.command("hls");
    command.arg("-la");
    print_listing(command, true)
}

/// Run a listing, its names as text. It is read here, never shown by `ls`
/// itself: at a terminal `ls` turns an accented name into escapes.
fn print_listing(mut command: Command, roman: bool) -> Result<()> {
    let failed = || "Could not list the shared disk".to_string();
    let out = command.output().context(failed)?;
    let _ = std::io::stderr().write_all(&out.stderr);
    if !out.status.success() {
        return Err(Fail::new(failed()));
    }
    // A name must not steer the terminal: a Mac's "Icon" file ends in a
    // carriage return, and a downloaded disk could name a file anything.
    let text = if roman {
        macroman::decode(&out.stdout)
    } else {
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    if text.is_empty() {
        say_empty();
    }
    let shown = text.replace(|c: char| c.is_control() && c != '\n' && c != '\t', "?");
    std::io::stdout()
        .write_all(shown.as_bytes())
        .context(failed)
}

/// Contents only; `to` is a file of ours or does not exist. HFS keeps no Unix
/// permissions, so none are carried over.
fn copy_into(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = fs::File::open(from)?;
    let mut target = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(to)?;
    std::io::copy(&mut source, &mut target)?;
    target.sync_all()
}

#[cfg(test)]
#[path = "../tests/unit/shared.rs"]
mod tests;
