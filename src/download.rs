//! The downloader: operating systems, games, utilities and the ROM.

use crate::db::{Checked, Database, Item, Kind};
use crate::fail::Result;
use crate::files::Temp;
use crate::host::Host;
use crate::shared::Shared;
use crate::ui::{self, Choice};
use crate::{catalog, fetch, proc};
use std::path::Path;

pub struct Options {
    pub key: Option<String>,
    pub yes: bool,
    pub replace: bool,
    pub disk: Option<String>,
}

fn fetch_item(host: &Host, o: &Options, item: &Item) -> Result<()> {
    let item = item.checked()?;
    ui::info(&format!("Preparing to download {}", item.label()));
    if !item.serial.is_empty() {
        ui::info(&format!("Serial number: {}", item.serial));
    }
    if item.shared {
        to_shared_disk(host, o, item)?;
    } else if o.replace || o.disk.is_some() {
        crate::fail!(
            "'{}' is not put on the shared disk, so --replace and --disk do not go with it",
            item.name
        );
    } else {
        to_folder(o, item)?;
    }
    if !item.description.trim().is_empty() {
        ui::plain(&format!("\nAbout {}:\n  {}", item.name, item.description));
    }
    Ok(())
}

fn to_shared_disk(host: &Host, o: &Options, item: Checked) -> Result<()> {
    let shared = Shared::new(host, o.disk.as_deref());
    // Before the download: a disk that cannot take the file is known now.
    let size = fetch::size_of(&item.url);
    shared.check_ready(&item.filename, size)?;
    if size.is_none_or(|n| n >= 100 << 20) {
        fetch::no_terminal_no_download(o.yes, "Nothing downloaded.")?;
    }
    let _guard = proc::interruptible();
    fetch::require_room(&std::env::temp_dir(), size)?;
    let temp = Temp::file(&std::env::temp_dir())?;
    fetch::to_file(&item.url, &item.md5, &temp.path)?;
    let file = fetch::unpacked(&item, temp, &item.filename)?;
    shared.put(&file.path, &item.filename, o.replace)?;
    ui::info("Next: start a VM and open it on the shared disk.");
    Ok(())
}

fn to_folder(o: &Options, item: Checked) -> Result<()> {
    let dest = item.destination();
    let dest = Path::new(&dest);
    if item.kind == Kind::Cd && !dest.is_file() {
        let question = format!("Download '{}' now?", item.name);
        fetch::confirm_cd(&item.url, &question, o.yes, "Nothing downloaded.")?;
    }
    fetch::item_to(item, dest)?;
    if item.kind == Kind::Cd {
        ui::info(&format!(
            "Next: run '{} run' and pick it in the ISO list.",
            ui::me()
        ));
    }
    Ok(())
}

fn browse(db: &Database) -> Result<Item> {
    let instead = format!(
        "name what to download, as in {} download KEY ({} list software shows the keys)",
        ui::me(),
        ui::me()
    );
    loop {
        ui::header("Select a Category");
        let categories = db.categories();
        let Choice::Item(c) = ui::menu("Choose a category:", &categories, false, &instead)? else {
            continue;
        };
        ui::header("Select an item to download");
        let mut items = db.in_category(&categories[c]);
        let names: Vec<String> = items.iter().map(Item::label).collect();
        if let Choice::Item(i) = ui::menu(
            "Select the software you want to download:",
            &names,
            true,
            &instead,
        )? {
            return Ok(items.swap_remove(i));
        }
    }
}

pub fn download(host: &Host, o: &Options) -> Result<()> {
    proc::require(&["curl"])?;
    let db = catalog::database()?;
    let item = match &o.key {
        Some(key) => match db.find_any(key) {
            Some(item) => item,
            None => crate::fail!(
                "No item '{key}' in the database (see '{} list software')",
                ui::me()
            ),
        },
        None => browse(&db)?,
    };
    fetch_item(host, o, &item)
}
