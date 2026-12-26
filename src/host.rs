//! This computer: the operating system, the QemuMac folder, and the places
//! looked at. The QEMUMAC_* variables are for unusual setups and the tests.

/// Where Linux mounts the shared disk; the help of `shared` says it too.
macro_rules! mount_point {
    () => {
        "/tmp/qemu-shared"
    };
}
pub(crate) use mount_point;

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct Host {
    pub home: PathBuf,
    /// Where the user ran the command; relative arguments start here.
    pub caller_dir: PathBuf,
    pub macos: bool,
    pub sys_block: PathBuf,
    pub mount_table: PathBuf,
    /// The kernel's list of sound cards.
    pub sound_cards: PathBuf,
    pub mount_point: PathBuf,
    pub qemu_install_dir: PathBuf,
    /// Where the system's own tools are (Apple's compiler tools on macOS).
    pub system_bin: PathBuf,
    /// There is a desktop to open a window on.
    pub desktop: bool,
    /// SHARED_DISK, made absolute.
    pub shared_override: Option<String>,
}

fn var(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|v| !v.is_empty())
}

/// The folder of the binary. A build in a checkout (target/.../release) uses
/// the checkout, and an installed binary (in a bin folder) uses ~/QemuMac.
pub fn home_of(exe: &Path, user_home: &Path) -> PathBuf {
    let own = exe.parent().unwrap_or(Path::new("."));
    let checkout = own
        .ancestors()
        .skip(1)
        .take(2)
        .find(|d| d.file_name().is_some_and(|n| n == "target"))
        .and_then(Path::parent)
        .filter(|d| d.join("Cargo.toml").is_file());
    match checkout {
        Some(dir) => dir.to_path_buf(),
        None if own.file_name().is_some_and(|n| n == "bin") => user_home.join("QemuMac"),
        None => own.to_path_buf(),
    }
}

/// Paths are handled as text from here on.
fn text(path: &Path) -> crate::fail::Result<&str> {
    path.to_str().ok_or_else(|| {
        crate::fail::Fail::new(format!(
            "This path is not UTF-8 text, which qemumac needs: {}. Rename it, then run this again.",
            path.display()
        ))
    })
}

impl Host {
    pub fn detect() -> crate::fail::Result<Host> {
        use crate::fail::Context;
        let caller_dir = env::current_dir().context(|| "Cannot tell the current folder".into())?;
        let absolute = |p: OsString| caller_dir.join(PathBuf::from(p));
        let home = match var("QEMUMAC_HOME") {
            Some(h) => absolute(h),
            None => {
                let exe = env::current_exe()
                    .and_then(|p| p.canonicalize())
                    .context(|| {
                        "Cannot find this program; set QEMUMAC_HOME to your QemuMac folder".into()
                    })?;
                let home = home_of(&exe, &PathBuf::from(var("HOME").unwrap_or_default()));
                // Only an empty HOME makes it so: never a folder made wherever you are.
                if home.is_relative() {
                    crate::fail!("HOME is not set; set QEMUMAC_HOME to your QemuMac folder");
                }
                home
            }
        };
        let macos = match var("QEMUMAC_OS").as_deref().and_then(|v| v.to_str()) {
            Some("macos") => true,
            Some("linux") => false,
            _ => cfg!(target_os = "macos"),
        };
        let shared_override = var("SHARED_DISK")
            .map(|v| text(&absolute(v)).map(str::to_owned))
            .transpose()?;
        let qemu_install_dir =
            var("QEMUMAC_QEMU_INSTALL_DIR").map_or_else(|| "qemu-install".into(), &absolute);
        // Refused here, once: further in they would be changed and not found.
        for path in [&caller_dir, &home, &qemu_install_dir] {
            text(path)?;
        }
        Ok(Host {
            macos,
            sys_block: var("QEMUMAC_SYSFS_BLOCK").map_or_else(|| "/sys/block".into(), &absolute),
            mount_table: var("QEMUMAC_MOUNTS").map_or_else(|| "/proc/mounts".into(), &absolute),
            sound_cards: var("QEMUMAC_SOUND_CARDS")
                .map_or_else(|| "/proc/asound/cards".into(), &absolute),
            mount_point: var("QEMUMAC_MOUNT_POINT")
                .map_or_else(|| mount_point!().into(), &absolute),
            qemu_install_dir,
            system_bin: var("QEMUMAC_SYSTEM_BIN").map_or_else(|| "/usr/bin".into(), &absolute),
            desktop: macos
                || ["DISPLAY", "WAYLAND_DISPLAY", "SDL_VIDEODRIVER"]
                    .into_iter()
                    .any(|name| var(name).is_some()),
            // As --disk, and as it was typed: from the folder you are in.
            shared_override,
            caller_dir,
            home,
        })
    }

    /// A path, as configs write it, as a word of a command typed where the user
    /// is: from any other folder than QemuMac's, a relative one is made whole.
    pub fn typed_path(&self, path: &str) -> String {
        if self.caller_dir == self.home {
            crate::ui::shell_word(path)
        } else {
            crate::ui::shell_word(&self.home.join(path).to_string_lossy())
        }
    }

    /// Work from the QemuMac folder, so that relative paths in configs mean the
    /// same from anywhere.
    pub fn enter(&self) -> crate::fail::Result<()> {
        use crate::fail::Context;
        env::set_current_dir(&self.home)
            .context(|| format!("Cannot open the QemuMac folder {}", self.home.display()))
    }
}

#[cfg(test)]
#[path = "../tests/unit/host.rs"]
mod tests;
