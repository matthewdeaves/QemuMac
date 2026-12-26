//! The database on disk, and what is built into the program so that one
//! downloaded file is enough.

use crate::db::{Database, BUILT_IN, CUSTOM, DATABASE};
use crate::fail::{Context, Result};
use crate::files;
use std::fs;
use std::io::Write;
use std::path::Path;

pub fn database() -> Result<Database> {
    let read = |path: &str| -> Result<Option<String>> {
        if !files::occupied(Path::new(path)) {
            return Ok(None);
        }
        fs::read_to_string(path)
            .map(Some)
            .context(|| format!("Could not read {path}"))
    };
    Database::load(
        read(DATABASE)?.as_deref().unwrap_or(BUILT_IN),
        read(CUSTOM)?.as_deref(),
    )
}

macro_rules! built_in {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!("../", $path)))),*]
    };
}

const FIRMWARE: &[(&str, &[u8])] = built_in!(
    "roms/radeon/openbios-ppc",
    "roms/radeon/ppc-ndrvloader",
    "roms/radeon/qemu_vga.ndrv",
    "roms/radeon/README.md",
    "roms/radeon/COPYING.GPL-2",
    "roms/radeon/LICENSE.ppc-ndrvloader",
);

const SHIPPED_VMS: &[(&str, &[u8])] = built_in!(
    "vms/68k_quadra_800/68k_quadra_800.conf",
    "vms/68k_quadra_800_os753/68k_quadra_800_os753.conf",
    "vms/power_mac_g4_leopard/power_mac_g4_leopard.conf",
    "vms/power_mac_g4_os9/power_mac_g4_os9.conf",
    "vms/power_mac_g4_tiger/power_mac_g4_tiger.conf",
    "vms/power_mac_g4_tiger_3d/power_mac_g4_tiger_3d.conf",
);

/// Write what is missing; a file that is there is left as it is.
fn write_missing(all: &[(&str, &[u8])]) -> Result<()> {
    for (name, bytes) in all {
        let path = Path::new(name);
        if files::occupied(path) {
            continue;
        }
        let cannot = || format!("Could not write {name} (set QEMUMAC_HOME to a folder of yours)");
        // Made without a line for each: main says where the folder is.
        fs::create_dir_all(files::parent(path)).context(cannot)?;
        let temp = files::Temp::file(files::parent(path))?;
        fs::File::create(&temp.path)
            .and_then(|mut f| f.write_all(bytes))
            .context(cannot)?;
        files::place_new(&temp.path, path)?;
    }
    Ok(())
}

pub fn radeon_firmware() -> Result<()> {
    write_missing(FIRMWARE)
}

/// A new QemuMac folder gets the shipped VMs. One that has a vms folder is the
/// user's to arrange.
pub fn first_use() -> Result<()> {
    new_folder(Path::new("vms"), SHIPPED_VMS)
}

/// Make `folder` with all of `files` in it, or not at all: it is filled under
/// another name and renamed, so that a first use that is interrupted or fails
/// is simply done again by the next.
fn new_folder(folder: &Path, files: &[(&str, &[u8])]) -> Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    let temp = files::Temp::folder(files::parent(folder))?;
    for (name, bytes) in files {
        let cannot = || format!("Could not write {name} (set QEMUMAC_HOME to a folder of yours)");
        let below = Path::new(name).strip_prefix(folder).context(cannot)?;
        let path = temp.path.join(below);
        fs::create_dir_all(files::parent(&path)).context(cannot)?;
        fs::write(&path, bytes).context(cannot)?;
    }
    match fs::rename(&temp.path, folder) {
        // Another QemuMac made it meanwhile.
        Err(_) if folder.is_dir() => Ok(()),
        done => done.context(|| format!("Could not make the folder {}", folder.display())),
    }
}

#[cfg(test)]
#[path = "../tests/unit/catalog.rs"]
mod tests;
