//! VM config files: what may be set in one, how one is read and written.
//! Pure: nothing here touches a file, and nothing in a config is ever run.

use crate::fail::{Fail, Result};
use std::collections::BTreeMap;

pub const DEFAULT_SHARED_DISK: &str = "shared/shared-disk.img";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    M68k,
    Ppc,
}

impl Arch {
    pub fn parse(s: &str) -> Option<Arch> {
        match s {
            "m68k" => Some(Arch::M68k),
            "ppc" => Some(Arch::Ppc),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Arch::M68k => "m68k",
            Arch::Ppc => "ppc",
        }
    }
    /// The one QEMU machine that is this Mac.
    pub const fn machine(self) -> &'static str {
        match self {
            Arch::M68k => "q800",
            Arch::Ppc => "mac99",
        }
    }
    pub fn max_ram_mib(self) -> u64 {
        match self {
            Arch::M68k => 1024,
            Arch::Ppc => 2048,
        }
    }
}

/// The display card of a VM.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Card {
    Std,
    Radeon,
}

impl Card {
    pub fn parse(s: &str) -> Option<Card> {
        match s {
            "std" => Some(Card::Std),
            "radeon9700" => Some(Card::Radeon),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Card::Std => "std",
            Card::Radeon => "radeon9700",
        }
    }
}

type Check = fn(&str) -> bool;

/// Name, m68k default, ppc default ("" is none), the check on a value and how a
/// refusal describes what passes it.
const SETTINGS: &[(&str, &str, &str, Check, &str)] = &[
    ("ARCH", "", "", |v| Arch::parse(v).is_some(), "m68k or ppc"),
    // Judged against ARCH, in check_machine.
    (
        "MACHINE_TYPE",
        Arch::M68k.machine(),
        Arch::Ppc.machine(),
        any,
        "",
    ),
    (
        "RAM_SIZE",
        "128M",
        "512M",
        |v| sized(v, "MGmg"),
        "a whole number of M or G, such as 512M",
    ),
    ("HD_IMAGE", "", "", any, ""),
    ("HD_SIZE", "2G", "10G", disk_size, SIZES),
    ("PRAM_FILE", "", "", any, ""),
    ("SHARED_DISK", "", "", any, ""),
    (
        "SHARED_DISK_SIZE",
        "512M",
        "512M",
        shared_size,
        "a whole number of K, M or G from 1M to 2048G, such as 512M",
    ),
    (
        "MAC_ADDRESS",
        "08:00:07:12:34:56",
        "",
        mac_address,
        "six pairs of hex digits such as 08:00:07:12:34:56, the first pair even",
    ),
    ("HD_SCSI_ID", "6", "6", scsi_id, SCSI),
    ("CD_SCSI_ID", "3", "3", scsi_id, SCSI),
    ("SHARED_SCSI_ID", "4", "4", scsi_id, SCSI),
    (
        "DISPLAY_RES",
        "1152x870x8",
        "1024x768x32",
        resolution,
        "WIDTHxHEIGHTxDEPTH, such as 1024x768x32, width and height up to 8192",
    ),
    ("DISPLAY_ZOOM", "true", "true", boolean, BOOLEANS),
    ("DISPLAY_SMOOTH", "false", "false", boolean, BOOLEANS),
    ("DISPLAY_FULLSCREEN", "false", "false", boolean, BOOLEANS),
    (
        "DISPLAY_GPU",
        "std",
        "std",
        |v| Card::parse(v).is_some(),
        "std or radeon9700",
    ),
    ("KEYBOARD_SWAP_OPT_CMD", "false", "false", boolean, BOOLEANS),
    (
        "AUDIO_BACKEND",
        "",
        "",
        audio_name,
        "a QEMU audio driver such as pa, pipewire, alsa, coreaudio or none",
    ),
    ("SSH_PORT", "", "", port, "a port from 1 to 65535"),
    ("DEFAULT_INSTALLER", "", "", any, ""),
    ("DESCRIPTION", "", "", any, ""),
];

/// No display is wider or taller, and QEMU takes no number a u32 cannot hold.
const MAX_PIXELS: u32 = 8192;
const SIZES: &str = "a number of K, M, G or T from 1M to 2T, such as 10G or 1.5G";
const SCSI: &str = "0 to 6";
const BOOLEANS: &str = "true or false";

fn any(_: &str) -> bool {
    true
}

fn boolean(v: &str) -> bool {
    v == "true" || v == "false"
}

/// Digits, not starting with 0.
fn whole(v: &str) -> bool {
    !v.is_empty() && !v.starts_with('0') && v.bytes().all(|b| b.is_ascii_digit())
}

fn sized(v: &str, units: &str) -> bool {
    v.chars().last().is_some_and(|u| units.contains(u)) && whole(&v[..v.len() - 1])
}

/// From 1M to 2T: smaller holds no Mac, larger neither Mac OS Standard nor
/// qemu-img will make, and qemu-img says so only once the start is under way.
fn in_range(number: &str, unit: char) -> bool {
    let shift = match unit.to_ascii_uppercase() {
        'K' => 10,
        'M' => 20,
        'G' => 30,
        _ => 40,
    };
    let range = 1_048_576.0..=2_199_023_255_552.0;
    number
        .parse::<f64>()
        .is_ok_and(|n| range.contains(&(n * f64::from(shift).exp2())))
}

fn shared_size(v: &str) -> bool {
    sized(v, "KMGkmg")
        && v.chars()
            .last()
            .is_some_and(|unit| in_range(&v[..v.len() - 1], unit))
}

/// A number, perhaps with a fraction, and a unit.
fn disk_size(v: &str) -> bool {
    let Some(unit) = v.chars().last().filter(|u| "KMGTkmgt".contains(*u)) else {
        return false;
    };
    let number = &v[..v.len() - unit.len_utf8()];
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (int, frac) = match number.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (number, None),
    };
    digits(int) && frac.is_none_or(digits) && in_range(number, unit)
}

fn mac_address(v: &str) -> bool {
    let parts: Vec<&str> = v.split(':').collect();
    parts.len() == 6
        && parts.iter().all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
        // Unicast: the low bit of the first byte is clear.
        && u8::from_str_radix(parts[0], 16).is_ok_and(|b| b & 1 == 0)
}

fn scsi_id(v: &str) -> bool {
    v.len() == 1 && matches!(v.as_bytes()[0], b'0'..=b'6')
}

fn resolution(v: &str) -> bool {
    let parts: Vec<&str> = v.split('x').collect();
    let dot = |p: &&str| whole(p) && p.parse::<u32>().is_ok_and(|n| n <= MAX_PIXELS);
    parts.len() == 3 && parts[..2].iter().all(dot) && whole(parts[2])
}

fn audio_name(v: &str) -> bool {
    v.starts_with(|c: char| c.is_ascii_lowercase())
        && v.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn port(v: &str) -> bool {
    whole(v) && v.len() <= 5 && v.parse::<u32>().is_ok_and(|p| p <= 65535)
}

/// Sizes of screen and the colour depths they have.
type Modes = &'static [(&'static [&'static str], &'static [&'static str])];

/// The modes the Quadra's frame buffer accepts. QEMU exits on any other.
/// docs/CONFIG.md shows this table, and a test holds it to it.
pub const M68K_MODES: Modes = &[
    (&["640x480", "800x600"], &["1", "2", "4", "8", "24"]),
    (&["1152x870"], &["1", "2", "4", "8"]),
];

/// The colour depths of a PowerPC Mac's display, at any size.
pub const PPC_DEPTHS: &[&str] = &["1", "2", "4", "8", "15", "16", "24", "32"];

fn m68k_mode(v: &str) -> bool {
    v.rsplit_once('x').is_some_and(|(size, depth)| {
        M68K_MODES
            .iter()
            .any(|(sizes, depths)| sizes.contains(&size) && depths.contains(&depth))
    })
}

/// "1, 2 or 4"
pub fn choices(of: &[&str]) -> String {
    match of.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => of.concat(),
    }
}

/// M68K_MODES as a sentence.
fn m68k_modes() -> String {
    let each: Vec<String> = M68K_MODES
        .iter()
        .map(|(sizes, depths)| format!("{} at depth {}", choices(sizes), choices(depths)))
        .collect();
    each.join(", or ")
}

const EXPANDS: &str = "uses $ or `, which a shell would expand (only $HOME is); \
                       put the value in single quotes to use it as written";
// An empty one would make "$HOME/disk" a path from the root.
const NO_HOME: &str = "uses $HOME, and HOME is not set or is not UTF-8";
const MALFORMED: &str = "is not NAME=\"value\"";

type Word<'a> = std::result::Result<&'a str, &'static str>;

/// The length of $HOME or ${HOME} at the start of `s`.
fn home_at(s: &str) -> Option<usize> {
    if s.starts_with("${HOME}") {
        return Some(7);
    }
    let longer = |c: char| c.is_ascii_alphanumeric() || c == '_';
    (s.starts_with("$HOME") && !s[5..].starts_with(longer)).then_some(5)
}

/// The $HOME that `rest` starts with. Anything else after a $ is refused.
fn expand<'a>(rest: &'a str, home: &str, value: &mut String) -> Word<'a> {
    let n = home_at(rest).ok_or(EXPANDS)?;
    if home.is_empty() {
        return Err(NO_HOME);
    }
    value.push_str(home);
    Ok(&rest[n..])
}

/// The character that `rest` starts with, as it is.
fn literal<'a>(rest: &'a str, value: &mut String) -> Word<'a> {
    let c = rest.chars().next().ok_or(MALFORMED)?;
    value.push(c);
    Ok(&rest[c.len_utf8()..])
}

/// What follows an opening double quote, up to and past the closing one.
fn double_quoted<'a>(mut rest: &'a str, home: &str, value: &mut String) -> Word<'a> {
    loop {
        rest = match rest.chars().next().ok_or(MALFORMED)? {
            '"' => return Ok(&rest[1..]),
            '\\' => {
                // Inside double quotes a backslash escapes only these.
                if !rest[1..].starts_with(['"', '\\', '$', '`']) {
                    value.push('\\');
                }
                literal(&rest[1..], value)?
            }
            '$' => expand(rest, home, value)?,
            '`' => return Err(EXPANDS),
            _ => literal(rest, value)?,
        };
    }
}

/// An unquoted character a shell would not take as part of the word.
fn ends_word(c: char) -> bool {
    c.is_ascii_whitespace() || ";&|<>()[]".contains(c)
}

/// What a shell would take as one assignment's value, without running anything.
/// Returns the value and what is left of the line.
fn value_of<'a>(text: &'a str, home: &str) -> std::result::Result<(String, &'a str), &'static str> {
    let mut value = String::new();
    let mut rest = text;
    if let Some(after) = rest.strip_prefix("~/") {
        if home.is_empty() {
            return Err(NO_HOME);
        }
        value.push_str(home);
        value.push('/');
        rest = after;
    }
    while let Some(c) = rest.chars().next() {
        rest = match c {
            '\'' => {
                let (quoted, after) = rest[1..].split_once('\'').ok_or(MALFORMED)?;
                value.push_str(quoted);
                after
            }
            '"' => double_quoted(&rest[1..], home, &mut value)?,
            '\\' => literal(&rest[1..], &mut value)?,
            '$' => expand(rest, home, &mut value)?,
            '`' => return Err(EXPANDS),
            c if ends_word(c) => break,
            _ => literal(rest, &mut value)?,
        };
    }
    Ok((value, rest))
}

/// One line: nothing, or a name and its value.
fn read_line_of(line: &str, home: &str) -> std::result::Result<Option<(String, String)>, String> {
    let space = |c: char| c.is_ascii_whitespace();
    let mut rest = line.trim_start_matches(space);
    if rest.is_empty() || rest.starts_with('#') {
        return Ok(None);
    }
    if let Some(after) = rest.strip_prefix("export") {
        if after.starts_with(space) {
            rest = after.trim_start_matches(space);
        }
    }
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let name = &rest[..end];
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(MALFORMED.into());
    }
    let after = rest[end..].strip_prefix('=').ok_or(MALFORMED)?;
    let (value, tail) = value_of(after, home)?;
    let mut left = tail.trim_start_matches(space);
    let mut spaced = left.len() < tail.len();
    if let Some(after) = left.strip_prefix(';') {
        left = after.trim_start_matches(space);
        spaced = left.len() < after.len();
    }
    if !(left.is_empty() || (spaced && left.starts_with('#'))) {
        return Err(MALFORMED.into());
    }
    Ok(Some((name.to_string(), value)))
}

/// The settings a config file makes, before defaults and checks. A later line
/// wins, as it did when the shell read these files.
pub fn parse(conf: &str, text: &str, home: &str) -> Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    for (i, line) in text.split('\n').enumerate() {
        let n = i + 1;
        if line.ends_with('\r') {
            return Err(Fail::new(format!(
                "Config '{conf}' line {n} ends as Windows lines do. Save the file with Unix line endings."
            )));
        }
        match read_line_of(line, home) {
            Ok(None) => {}
            Ok(Some((name, value))) => {
                if !SETTINGS.iter().any(|s| s.0 == name) {
                    return Err(Fail::new(format!(
                        "Config '{conf}' line {n}: unknown setting {name}. The settings are: {}.",
                        names()
                    )));
                }
                found.insert(name, value);
            }
            Err(why) => {
                return Err(Fail::new(format!("Config '{conf}' line {n} {why}: {line}")));
            }
        }
    }
    Ok(found)
}

/// A VM, with every default filled in and every value checked.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // one per setting, each on its own
pub struct Config {
    pub arch: Arch,
    pub machine_type: String,
    pub ram_size: String,
    pub hd_image: String,
    pub hd_size: String,
    pub pram_file: String,
    pub shared_disk: String,
    pub shared_disk_size: String,
    pub mac_address: String,
    pub hd_scsi_id: u8,
    pub cd_scsi_id: u8,
    pub shared_scsi_id: u8,
    pub display_res: String,
    pub display_zoom: bool,
    pub display_smooth: bool,
    pub display_fullscreen: bool,
    pub card: Card,
    pub swap_opt_cmd: bool,
    pub audio_backend: String,
    pub ssh_port: String,
    pub default_installer: String,
}

/// Just the DESCRIPTION, for menus; "" when the file cannot be read as one.
pub fn description(text: &str) -> String {
    parse("", text, "~")
        .ok()
        .and_then(|mut m| m.remove("DESCRIPTION"))
        .unwrap_or_default()
}

fn names() -> String {
    SETTINGS.iter().map(|s| s.0).collect::<Vec<_>>().join(", ")
}

pub fn default_of(name: &str, arch: Arch) -> &'static str {
    SETTINGS
        .iter()
        .find(|s| s.0 == name)
        .map(|s| if arch == Arch::M68k { s.1 } else { s.2 })
        // A misspelt name is a fault of this program, and every test says so.
        .expect("a setting of the table")
}

/// A path every tool takes for a path: a leading "-" reads as an option, and a
/// colon before the first "/" as a protocol to QEMU.
fn plain_path(path: String) -> String {
    let first = path.split('/').next().unwrap_or_default();
    if first.starts_with('-') || first.contains(':') {
        format!("./{path}")
    } else {
        path
    }
}

/// Read a VM config. SHARED_DISK never comes from the environment here.
pub fn load(conf: &str, text: &str, home: &str) -> Result<Config> {
    let mut set = parse(conf, text, home)?;
    set.retain(|_, v| !v.is_empty());

    let arch = match set.get("ARCH").map(String::as_str) {
        None => crate::fail!("Config '{conf}' does not set ARCH (expected \"m68k\" or \"ppc\")"),
        Some(v) => match Arch::parse(v) {
            Some(a) => a,
            None => crate::fail!(
                "Config '{conf}' has unsupported ARCH=\"{v}\" (expected \"m68k\" or \"ppc\")"
            ),
        },
    };
    if !set.contains_key("HD_IMAGE") {
        crate::fail!("Config '{conf}' does not set HD_IMAGE (the hard disk file)");
    }
    for (name, _, _, check, allowed) in SETTINGS {
        match set.get(*name) {
            Some(value) if !check(value) => crate::fail!(
                "Config '{conf}': {name}=\"{value}\" is not a valid value. Allowed: {allowed}."
            ),
            Some(_) => {}
            None => {
                set.insert((*name).into(), default_of(name, arch).into());
            }
        }
    }
    // Every setting is in by now; a misspelt name stops the program.
    let get = |name: &str| set[name].clone();
    let id = |name: &str| get(name).parse::<u8>().unwrap_or(0);
    let on = |name: &str| get(name) == "true";

    let mut c = Config {
        arch,
        machine_type: get("MACHINE_TYPE"),
        ram_size: get("RAM_SIZE"),
        hd_image: get("HD_IMAGE"),
        hd_size: get("HD_SIZE"),
        pram_file: get("PRAM_FILE"),
        shared_disk: get("SHARED_DISK"),
        shared_disk_size: get("SHARED_DISK_SIZE"),
        mac_address: get("MAC_ADDRESS"),
        hd_scsi_id: id("HD_SCSI_ID"),
        cd_scsi_id: id("CD_SCSI_ID"),
        shared_scsi_id: id("SHARED_SCSI_ID"),
        display_res: get("DISPLAY_RES"),
        display_zoom: on("DISPLAY_ZOOM"),
        display_smooth: on("DISPLAY_SMOOTH"),
        display_fullscreen: on("DISPLAY_FULLSCREEN"),
        // The table's check has let only a card's name through.
        card: Card::parse(&get("DISPLAY_GPU")).unwrap_or(Card::Std),
        swap_opt_cmd: on("KEYBOARD_SWAP_OPT_CMD"),
        audio_backend: get("AUDIO_BACKEND"),
        ssh_port: get("SSH_PORT"),
        default_installer: get("DEFAULT_INSTALLER"),
    };
    if c.shared_disk.is_empty() {
        c.shared_disk = DEFAULT_SHARED_DISK.into();
    }
    // An unset PRAM_FILE stays unset: which file it then is depends on what is
    // there when the VM starts.
    for path in [&mut c.hd_image, &mut c.pram_file, &mut c.shared_disk] {
        if !path.is_empty() {
            *path = plain_path(std::mem::take(path));
        }
    }
    check_machine(conf, &c)?;
    check_agreement(conf, &c)?;
    Ok(c)
}

/// What QEMU would refuse, by which time the disks have been made.
fn check_machine(conf: &str, c: &Config) -> Result<()> {
    let (arch, machine) = (c.arch.name(), c.arch.machine());
    if c.machine_type != machine {
        crate::fail!(
            "Config '{conf}': MACHINE_TYPE=\"{}\" does not fit ARCH=\"{arch}\", which needs \"{machine}\"",
            c.machine_type
        );
    }
    let (number, unit) = c.ram_size.split_at(c.ram_size.len() - 1);
    let mut mib = number.parse::<u64>().unwrap_or(u64::MAX);
    if unit.eq_ignore_ascii_case("g") {
        mib = mib.saturating_mul(1024);
    }
    if mib > c.arch.max_ram_mib() {
        crate::fail!(
            "Config '{conf}': RAM_SIZE=\"{}\" is more than this Mac can have (at most {}M)",
            c.ram_size,
            c.arch.max_ram_mib()
        );
    }
    let depth = c.display_res.rsplit('x').next().unwrap_or("");
    if c.arch == Arch::Ppc && !PPC_DEPTHS.contains(&depth) {
        crate::fail!(
            "Config '{conf}': DISPLAY_RES=\"{}\" has a colour depth QEMU does not have (use {})",
            c.display_res,
            choices(PPC_DEPTHS)
        );
    }
    Ok(())
}

/// The settings that depend on one another.
fn check_agreement(conf: &str, c: &Config) -> Result<()> {
    if c.arch == Arch::M68k && !m68k_mode(&c.display_res) {
        crate::fail!(
            "Config '{conf}': DISPLAY_RES=\"{}\" is not a mode the Quadra has. Allowed: {}, as in 800x600x8.",
            c.display_res,
            m68k_modes()
        );
    }
    if c.hd_scsi_id == c.cd_scsi_id
        || c.hd_scsi_id == c.shared_scsi_id
        || c.cd_scsi_id == c.shared_scsi_id
    {
        crate::fail!("Config '{conf}': HD_SCSI_ID, CD_SCSI_ID and SHARED_SCSI_ID must differ");
    }
    if c.card == Card::Radeon && c.arch != Arch::Ppc {
        crate::fail!(
            "Config '{conf}' sets DISPLAY_GPU=\"{}\", a PowerMac G4 card, on ARCH=\"{}\"",
            c.card.name(),
            c.arch.name()
        );
    }
    Ok(())
}

/// NAME="value" for a config file. Anything a shell would act on goes in single
/// quotes, which the parser takes literally.
pub fn line(name: &str, value: &str) -> String {
    if value.contains(['"', '$', '`', '\\']) {
        format!("{name}='{}'\n", value.replace('\'', "'\\''"))
    } else {
        format!("{name}=\"{value}\"\n")
    }
}

pub struct NewVm<'a> {
    pub name: &'a str,
    pub arch: Arch,
    pub card: Card,
    pub installer: Option<&'a str>,
    pub description: &'a str,
    /// Three random bytes for the MAC address.
    pub mac_tail: [u8; 3],
}

/// The text of a new VM's config.
pub fn write(vm: &NewVm) -> String {
    let arch = vm.arch;
    let dir = format!("vms/{}", vm.name);
    let default = |name: &str| line(name, default_of(name, arch));
    let mut out = format!("# VM Configuration for {} ({})\n", vm.name, arch.name());
    out += &line("ARCH", arch.name());
    out += &default("MACHINE_TYPE");
    out += &default("RAM_SIZE");
    out += &default("HD_SIZE");
    if arch == Arch::M68k {
        out += &line("PRAM_FILE", &format!("{dir}/pram.img"));
    }
    out += &line("HD_IMAGE", &format!("{dir}/hdd.qcow2"));
    out += &line("DESCRIPTION", vm.description);
    let [a, b, c] = vm.mac_tail;
    // Apple's own prefix, 08:00:07.
    out += &line("MAC_ADDRESS", &format!("08:00:07:{a:02x}:{b:02x}:{c:02x}"));
    out.push('\n');
    if arch == Arch::M68k {
        out += "# SCSI IDs. 7 is the host adapter; these three must not collide.\n";
        out += &default("HD_SCSI_ID");
        out += &default("CD_SCSI_ID");
        out += &default("SHARED_SCSI_ID");
        out.push('\n');
        out += "# Display. A mode the Quadra does not have is refused with those it does.\n";
    } else {
        out += "# Initial display mode - the guest can change it once booted.\n";
    }
    out += &default("DISPLAY_RES");
    out += "# Resizable window that scales the guest display (macOS only).\n";
    out += &default("DISPLAY_ZOOM");
    if arch == Arch::Ppc {
        out += &format!(
            "# Display card: \"{}\" or \"{}\" (needs the Radeon build, on macOS).\n",
            Card::Std.name(),
            Card::Radeon.name()
        );
        out += &line("DISPLAY_GPU", vm.card.name());
    }
    if let Some(key) = vm.installer {
        out += &line("DEFAULT_INSTALLER", key);
    }
    out
}

#[cfg(test)]
#[path = "../tests/unit/config.rs"]
mod tests;
