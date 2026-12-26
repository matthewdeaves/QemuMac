//! The software database: the shipped list with the user's own merged over it.
//! Pure: works on the text of the two files.

use crate::config::Arch;
use crate::fail::{Fail, Result};
use serde_json::Value;

pub const DATABASE: &str = "iso/software-database.json";
pub const CUSTOM: &str = "iso/custom-software.json";
pub const BUILT_IN: &str = include_str!("../iso/software-database.json");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cd,
    Rom,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    pub key: String,
    pub name: String,
    pub category: String,
    pub filename: String,
    pub nice_filename: String,
    pub url: String,
    pub md5: String,
    /// Checked instead of the MD5 where there is one.
    pub sha256: String,
    pub shared: bool,
    pub serial: String,
    pub description: String,
    pub architectures: Vec<String>,
    /// The Mac OS it has to be run on; empty for a system, or a ROM.
    pub needs: String,
    /// For an installer: what to do in its window, in order. `{run}` stands
    /// for the command that starts the VM.
    pub first_boot: Vec<String>,
    /// Said after those steps.
    pub first_boot_note: String,
}

impl Item {
    /// The Macs it is for, as their owner would call them.
    pub fn macs(&self) -> String {
        let named: Vec<&str> = self
            .architectures
            .iter()
            .map(|a| match a.as_str() {
                "m68k" => "68k Quadra",
                "ppc" => "Power Mac",
                other => other,
            })
            .collect();
        named.join(" or ")
    }

    /// The name, then what it takes to use it.
    pub fn label(&self) -> String {
        let mut takes = vec![self.macs(), self.needs.clone()];
        takes.retain(|t| !t.is_empty());
        if takes.is_empty() {
            return self.name.clone();
        }
        format!("{} [{}]", self.name, takes.join(", "))
    }

    /// Where it is kept, relative to the QemuMac folder.
    pub fn destination(&self) -> String {
        match self.kind {
            Kind::Rom if self.key == "quadra800" => crate::qemu::M68K_ROM.into(),
            Kind::Rom => format!("roms/{}", self.filename),
            Kind::Cd => format!("iso/{}", self.nice_filename),
        }
    }

    /// It must say where it comes from and what the file is called. Only an
    /// item that does can be downloaded.
    pub fn checked(&self) -> Result<Checked<'_>> {
        let key = &self.key;
        if self.url.is_empty() {
            crate::fail!("Database entry '{key}' has no download URL (\"url\").");
        }
        for name in [&self.filename, &self.nice_filename] {
            if name.is_empty() || name == "." || name == ".." || name.contains('/') {
                crate::fail!("Database entry '{key}' needs a \"filename\" (and any \"nice_filename\") that is a plain file name.");
            }
        }
        Ok(Checked(self))
    }
}

/// An entry with an address and plain file names.
#[derive(Debug, Clone, Copy)]
pub struct Checked<'a>(&'a Item);

impl std::ops::Deref for Checked<'_> {
    type Target = Item;

    fn deref(&self) -> &Item {
        self.0
    }
}

pub struct Database(Value);

/// jq's `*`: objects merge key by key, anything else is replaced.
fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                merge(b.entry(k).or_insert(Value::Null), v);
            }
        }
        (b, o) => *b = o,
    }
}

/// A shipped sha256 is of the shipped file: an item given another address or
/// md5 is another file.
fn forget_replaced_sums(shipped: &mut Value, custom: &Value) {
    for table in ["cds", "roms"] {
        let Some(Value::Object(items)) = custom.get(table) else {
            continue;
        };
        for (key, mine) in items {
            let replaces = mine.get("url").is_some() || mine.get("md5").is_some();
            let theirs = shipped.get_mut(table).and_then(|t| t.get_mut(key));
            if let Some(Value::Object(theirs)) = theirs.filter(|_| replaces) {
                theirs.remove("sha256");
            }
        }
    }
}

fn is_software_list(v: &Value) -> bool {
    let table = |t: Option<&Value>| match t {
        None | Some(Value::Null) => true,
        Some(Value::Object(m)) => m.values().all(Value::is_object),
        _ => false,
    };
    v.is_object() && table(v.get("cds")) && table(v.get("roms"))
}

impl Database {
    pub fn load(shipped: &str, custom: Option<&str>) -> Result<Database> {
        let mut db: Value = serde_json::from_str(shipped).map_err(|e| {
            Fail::new(format!(
                "Could not read the software database {DATABASE}: {e}"
            ))
        })?;
        if let Some(text) = custom {
            match serde_json::from_str::<Value>(text) {
                Ok(v) if is_software_list(&v) => {
                    forget_replaced_sums(&mut db, &v);
                    merge(&mut db, v);
                }
                other => {
                    let why = other.err().map(|e| format!(" ({e})")).unwrap_or_default();
                    crate::fail!("{CUSTOM} is not a usable software list{why}: it must be JSON of the form {{\"cds\": {{\"my_key\": {{...}}}}, \"roms\": {{}}}}. Correct it, or move it away with 'mv {CUSTOM} {CUSTOM}.bad'.");
                }
            }
        }
        Ok(Database(db))
    }

    fn table(&self, kind: Kind) -> Vec<Item> {
        let name = if kind == Kind::Cd { "cds" } else { "roms" };
        let Some(Value::Object(table)) = self.0.get(name) else {
            return Vec::new();
        };
        table.iter().map(|(k, v)| item(kind, k, v)).collect()
    }

    /// Every item, CDs before ROMs.
    pub fn items(&self) -> Vec<Item> {
        let mut all = self.table(Kind::Cd);
        all.extend(self.table(Kind::Rom));
        all
    }

    pub fn find(&self, key: &str, kind: Kind) -> Option<Item> {
        self.table(kind).into_iter().find(|i| i.key == key)
    }

    pub fn find_any(&self, key: &str) -> Option<Item> {
        self.find(key, Kind::Cd)
            .or_else(|| self.find(key, Kind::Rom))
    }

    pub fn categories(&self) -> Vec<String> {
        let mut c: Vec<String> = self.items().into_iter().map(|i| i.category).collect();
        c.sort();
        c.dedup();
        c
    }

    pub fn in_category(&self, category: &str) -> Vec<Item> {
        let mut items = self.items();
        items.retain(|i| i.category == category);
        items.sort_by(|a, b| a.name.cmp(&b.name));
        items
    }

    /// The operating systems that run on this architecture.
    pub fn installers(&self, arch: Arch) -> Vec<Item> {
        let mut items = self.table(Kind::Cd);
        items.retain(|i| {
            i.category == "Operating Systems" && i.architectures.iter().any(|a| a == arch.name())
        });
        items
    }
}

fn item(kind: Kind, key: &str, v: &Value) -> Item {
    let text = |field: &str| match v.get(field) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let or = |value: String, fallback: &str| {
        if value.is_empty() {
            fallback.to_string()
        } else {
            value
        }
    };
    let sum = |name: &str| match text(name) {
        none if none == "null" => String::new(),
        sum => sum,
    };
    let filename = text("filename");
    Item {
        kind,
        key: key.into(),
        name: or(text("name"), key),
        category: or(text("category"), "Miscellaneous"),
        nice_filename: or(text("nice_filename"), &filename),
        filename,
        url: text("url"),
        md5: sum("md5"),
        sha256: sum("sha256"),
        shared: text("delivery") == "shared",
        first_boot: v
            .get("first_boot")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default(),
        first_boot_note: text("first_boot_note"),
        serial: text("serial"),
        description: text("description"),
        needs: text("needs"),
        architectures: v
            .get("architectures")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

#[cfg(test)]
#[path = "../tests/unit/db.rs"]
mod tests;
