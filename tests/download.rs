//! `download`: a file appears only complete and checked, and nothing of yours
//! is replaced.

mod common;
use common::Sandbox;
use std::fs;
use std::process::Command;

const GOOD: &str = "321c3cf486ed509164edec1e1981fec8"; // md5 of "payload"

/// A list with one item, "t", served from a local file.
fn item(s: &Sandbox, served: &str, filename: &str, md5: &str) {
    let json = format!(
        r#"{{"cds":{{"t":{{"name":"Test","filename":"{filename}","url":"file://{}","md5":"{md5}"}}}}}}"#,
        s.text(served)
    );
    s.file("home/iso/custom-software.json", json);
}

fn isos(s: &Sandbox) -> Vec<String> {
    let mut names = s.names("home/iso");
    names.retain(|n| n != "custom-software.json");
    names
}

#[test]
fn a_good_download_is_put_in_place() {
    let s = Sandbox::new();
    s.file("src", "payload");
    item(&s, "src", "t.iso", GOOD);
    s.run(&["download", "t", "-y"])
        .ok()
        .says("Checksum verified")
        .says("run' and pick");
    assert_eq!(isos(&s), ["t.iso"]);
    assert_eq!(s.read("home/iso/t.iso"), b"payload");
    s.run(&["download", "t"])
        .ok()
        .says("already there and its checksum matches");
}

#[test]
fn a_wrong_checksum_keeps_nothing() {
    let s = Sandbox::new();
    s.file("src", "tampered");
    item(&s, "src", "t.iso", GOOD);
    s.run(&["download", "t", "-y"]).failed("Checksum mismatch");
    assert!(isos(&s).is_empty(), "{:?}", isos(&s));
}

#[test]
fn a_damaged_file_that_is_there_is_refused_and_kept() {
    let s = Sandbox::new();
    s.file("src", "payload");
    s.file("home/iso/t.iso", "damaged");
    item(&s, "src", "t.iso", GOOD);
    s.run(&["download", "t"]).failed("does not match");
    assert_eq!(s.read("home/iso/t.iso"), b"damaged");
    // A link that goes nowhere is in the way too.
    fs::remove_file(s.path("home/iso/t.iso")).unwrap();
    std::os::unix::fs::symlink("/nowhere", s.path("home/iso/t.iso")).unwrap();
    s.run(&["download", "t", "-y"]).failed("is not a file");
}

#[test]
fn no_checksum_is_said_aloud() {
    let s = Sandbox::new();
    s.file("src", "payload");
    item(&s, "src", "t.iso", "");
    s.run(&["download", "t", "-y"])
        .ok()
        .says("NOT verified")
        .says(GOOD);
}

#[test]
fn a_download_that_fails_or_is_interrupted_leaves_nothing() {
    let s = Sandbox::new();
    item(&s, "absent", "t.iso", GOOD);
    s.run(&["download", "t", "-y"])
        .failed("Download failed")
        .says("run the command again");
    assert!(isos(&s).is_empty());
    // curl writes half the file, then a signal reaches QemuMac: Ctrl-C, a
    // logout or kill, a closed terminal.
    for (signal, status) in [("INT", 130), ("TERM", 143), ("HUP", 129)] {
        s.stub(
            "curl",
            &format!("#!/bin/sh\ncase $1 in -sIL) exit 0 ;; esac\nwhile [ $# -gt 1 ]; do [ \"$1\" = -o ] && echo half > \"$2\"; shift; done\nkill -{signal} $PPID\nsleep 1\n"),
        );
        let ran = s.run(&["download", "t", "-y"]);
        assert_eq!(ran.code, status, "{signal}: {}", ran.err);
        assert!(isos(&s).is_empty(), "{:?}", isos(&s));
    }
}

/// archive.org answers 500 under load: curl is told to try again.
#[test]
fn a_download_is_retried() {
    let s = Sandbox::new();
    s.stub(
        "curl",
        "#!/bin/sh\ncase $1 in -sIL) exit 0 ;; esac\necho \"$*\" > \"$HOME/asked\"\nexit 22\n",
    );
    item(&s, "src", "t.iso", GOOD);
    s.run(&["download", "t", "-y"]).failed("Download failed");
    let asked = String::from_utf8_lossy(&s.read("user/asked")).into_owned();
    assert!(asked.contains("--retry 3"), "{asked}");
}

#[test]
fn a_file_made_while_downloading_is_left_alone() {
    let s = Sandbox::new();
    s.file("src", "payload");
    item(&s, "src", "t.iso", GOOD);
    let real = fs::read_to_string(s.path("bin/curl")).unwrap();
    let meanwhile = format!("#!/bin/sh\necho theirs > '{}'\n", s.text("home/iso/t.iso"));
    s.stub("curl", &real.replacen("#!/bin/sh\n", &meanwhile, 1));
    s.run(&["download", "t", "-y"]).failed("left alone");
    assert_eq!(s.read("home/iso/t.iso"), b"theirs\n");
    assert_eq!(isos(&s), ["t.iso"]);
}

#[test]
fn a_zip_is_unpacked_only_for_the_named_file() {
    let s = Sandbox::new();
    s.file("src/actual.iso", "payload");
    let zipped = Command::new("zip")
        .args(["-q", "../a.zip", "actual.iso"])
        .current_dir(s.path("src"))
        .status()
        .unwrap();
    assert!(zipped.success());
    item(&s, "a.zip", "wrong.iso", "");
    s.run(&["download", "t", "-y"])
        .failed("does not contain 'wrong.iso'")
        .says("actual.iso");
    assert!(isos(&s).is_empty());
    item(&s, "a.zip", "actual.iso", "");
    s.run(&["download", "t", "-y"]).ok();
    assert_eq!(s.read("home/iso/actual.iso"), b"payload");
    s.file("junk.zip", "not a zip");
    fs::remove_file(s.path("home/iso/actual.iso")).unwrap();
    item(&s, "junk.zip", "actual.iso", "");
    s.run(&["download", "t", "-y"]).failed("Failed to extract");
    assert!(isos(&s).is_empty());
}

#[test]
fn what_cannot_be_downloaded() {
    let s = Sandbox::new();
    s.run(&["download", "no_such_item"])
        .failed("No item 'no_such_item'");
    for (filename, url) in [("", "file:///x"), ("../x", "file:///x"), ("x", "")] {
        let json = format!(r#"{{"cds":{{"t":{{"filename":"{filename}","url":"{url}"}}}}}}"#);
        s.file("home/iso/custom-software.json", json);
        let ran = s.run(&["download", "t", "-y"]);
        assert_ne!(ran.code, 0);
        ran.never("network:");
    }
    s.file("home/iso/custom-software.json", "{oops");
    s.run(&["download", "t"])
        .failed("not a usable software list");
    assert_eq!(s.read("home/iso/custom-software.json"), b"{oops");
}

#[test]
fn onto_the_shared_disk_it_is_checked_first() {
    let s = Sandbox::new();
    s.file("src", "payload");
    let json = format!(
        r#"{{"cds":{{"t":{{"filename":"App","url":"file://{}","md5":"{GOOD}","delivery":"shared"}}}}}}"#,
        s.text("src")
    );
    s.file("home/iso/custom-software.json", &json);
    s.stub(
        "curl",
        "#!/bin/sh\necho downloaded >> \"$HOME/curl.log\"\nexit 1\n",
    );
    s.run(&["download", "t", "-y"])
        .failed("Shared disk not found");
    s.file("home/shared/shared-disk.img", vec![0u8; 8192]);
    s.run(&["download", "t", "-y"]).failed("not initialised");
    // Busy, and too small.
    let mut hfs = vec![0u8; 8192];
    hfs[1024..1026].copy_from_slice(b"BD");
    s.file("home/shared/shared-disk.img", &hfs);
    let open = fs::File::open(s.path("home/shared/shared-disk.img")).unwrap();
    s.run(&["download", "t", "-y"]).failed("not free");
    drop(open);
    // The only call to curl was for the size.
    s.stub(
        "curl",
        "#!/bin/sh\ncase $1 in -sIL) echo 'Content-Length: 5000000' ;; *) exit 1 ;; esac\n",
    );
    s.run(&["download", "t", "-y"])
        .failed("The download is 5 MB and the shared disk has 0 MB free");
    // One that just fits is fetched.
    hfs[1044..1048].copy_from_slice(&5_000_000u32.to_be_bytes());
    hfs[1058..1060].copy_from_slice(&1u16.to_be_bytes());
    s.file("home/shared/shared-disk.img", &hfs);
    s.run(&["download", "t", "-y"]).failed("").never("MB free");
}

#[test]
fn menus() {
    let s = Sandbox::new();
    let ran = s
        .typed("1\n99\n", &["download"])
        .failed("Select a Category");
    ran.says("Back").says("Invalid selection");
    s.typed("", &["download"]).failed("Exiting");
    // Category 1, back, then quit.
    let ran = s.run(&["list", "software"]).ok();
    assert!(
        ran.out.contains("macos_x_tiger\tOperating Systems\t"),
        "{}",
        ran.out
    );
}

/// curl would otherwise fetch `a[1-3]` as three files.
#[test]
fn brackets_and_braces_in_an_address_are_the_address() {
    let s = Sandbox::new();
    s.file("a[1-3]{x,y}", "payload");
    item(&s, "a[1-3]{x,y}", "t.iso", GOOD);
    s.run(&["download", "t", "-y"]).ok();
    assert_eq!(s.read("home/iso/t.iso"), b"payload");
}

/// The download is swapped for a pipe, so that the signal comes while the
/// checksum is being read and not before.
#[test]
fn ctrl_c_while_the_checksum_is_verified_stops_there() {
    let s = Sandbox::new();
    item(&s, "src", "macos_x_tiger.iso", GOOD);
    let json = String::from_utf8(s.read("home/iso/custom-software.json")).unwrap();
    s.file(
        "home/iso/custom-software.json",
        json.replace("\"t\"", "\"macos_x_tiger\""),
    );
    s.vm(
        "t",
        &["ARCH=\"ppc\"", "DEFAULT_INSTALLER=\"macos_x_tiger\""],
    );
    let mkfifo = common::find("mkfifo").expect("mkfifo");
    s.stub(
        "curl",
        &format!(
            "#!/bin/sh\nwhile [ $# -gt 1 ]; do [ \"$1\" = -o ] && out=$2; shift; done\nrm \"$out\"\n'{}' \"$out\"\n( exec 3>\"$out\"; kill -INT $PPID; sleep 1; printf payload >&3 ) >/dev/null 2>&1 &\n",
            mkfifo.display()
        ),
    );
    let ran = s.run(&["run", "t", "-y"]);
    assert_eq!(ran.code, 130, "{}{}", ran.out, ran.err);
    assert!(!ran.started(), "{}", ran.out);
    assert!(isos(&s).is_empty(), "{:?}", isos(&s));
    assert!(!s.exists("home/vms/t/hdd.qcow2"));
}

#[test]
fn a_name_the_shared_disk_cannot_hold_is_refused_before_the_download() {
    let s = Sandbox::new();
    let name = "n".repeat(32);
    let json = format!(
        r#"{{"cds":{{"t":{{"filename":"{name}","url":"file:///x","md5":"{GOOD}","delivery":"shared"}}}}}}"#
    );
    s.file("home/iso/custom-software.json", json);
    s.stub(
        "curl",
        // Asking the size is allowed; fetching is not.
        "#!/bin/sh\n[ \"$1\" = -sIL ] || echo downloaded >> \"$HOME/curl.log\"\nexit 1\n",
    );
    s.run(&["download", "t", "-y"]).failed("31");
    assert!(!s.exists("user/curl.log"));
}

/// The user's own list, of entries that all download the file `src`: the
/// section, the key and what else each says.
fn custom(s: &Sandbox, entries: &[(&str, &str, &str)]) {
    let url = format!("file://{}", s.text("src"));
    let section = |wanted: &str| -> String {
        let ext = if wanted == "roms" { "rom" } else { "iso" };
        let of = entries.iter().filter(|e| e.0 == wanted);
        of.map(|(_, key, more)| {
            format!(
                r#""{key}":{{{more}"name":"Test","filename":"{key}.{ext}","url":"{url}","md5":"{GOOD}"}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",")
    };
    s.file(
        "home/iso/custom-software.json",
        format!(
            r#"{{"cds":{{{}}},"roms":{{{}}}}}"#,
            section("cds"),
            section("roms")
        ),
    );
}

#[test]
fn a_serial_number_and_a_description_are_shown_when_there_are_any() {
    let s = Sandbox::new();
    s.file("src", "payload");
    custom(
        &s,
        &[
            (
                "cds",
                "t",
                r#""serial":"SN-42","description":"A test disc.","#,
            ),
            ("cds", "bare", ""),
        ],
    );
    s.run(&["download", "t", "-y"])
        .ok()
        .says("Serial number: SN-42")
        .says("About Test:\n  A test disc.");
    let bare = s.run(&["download", "bare", "-y"]).ok();
    let said = format!("{}{}", bare.out, bare.err);
    assert!(
        !said.contains("Serial number") && !said.contains("About"),
        "{said}"
    );
}

#[test]
fn only_a_cd_that_is_not_there_is_asked_about() {
    let s = Sandbox::new();
    s.file("src", "payload");
    custom(&s, &[("cds", "t", ""), ("roms", "r", "")]);
    // Without a terminal a CD needs --yes; a warning about its size shows that
    // the question was reached.
    let warning = "This download is 1 MB.";
    let rom = s.run(&["download", "r"]).ok();
    assert!(!rom.err.contains(warning), "{}", rom.err);
    assert_eq!(s.read("home/roms/r.rom"), b"payload");
    s.run(&["download", "t"])
        .failed("There is no terminal to ask at: pass --yes")
        .says(warning);
    assert!(!s.exists("home/iso/t.iso"));
    s.run(&["download", "t", "-y"]).ok();
    let there = s.run(&["download", "t"]).ok();
    assert!(!there.err.contains(warning), "{}", there.err);
}

/// The question and the room check need the size; the server is asked once,
/// and the wait is explained before it starts.
#[test]
fn the_size_of_a_download_is_asked_once_and_said_first() {
    let s = Sandbox::new();
    s.stub(
        "curl",
        "#!/bin/sh\ncase $1 in -sIL) echo >> \"$HOME/asked\" ;; *) exit 23 ;; esac\n",
    );
    item(&s, "src", "t.iso", GOOD);
    s.run(&["download", "t"])
        .failed("")
        .says("Asking the server how big the download is");
    assert_eq!(s.read("user/asked"), b"\n");
}

#[test]
fn shared_disk_options_do_not_go_with_other_downloads() {
    let s = Sandbox::new();
    s.file("src", "payload");
    item(&s, "src", "t.iso", GOOD);
    for option in [&["--replace"][..], &["--disk", "other.img"]] {
        let args = [&["download", "t", "-y"], option].concat();
        s.run(&args).failed("is not put on the shared disk");
        assert!(isos(&s).is_empty(), "{:?}", isos(&s));
    }
}

/// Without --fail curl saves the server's error page and calls it a success.
#[test]
fn an_error_page_is_never_kept_as_the_download() {
    let s = Sandbox::new();
    item(&s, "src", "t.iso", "");
    // A server that answers 404: curl's exit status 22 with --fail.
    s.stub(
        "curl",
        r#"#!/bin/sh
fail=
out=
while [ $# -gt 0 ]; do
    case $1 in --fail) fail=1 ;; -o) out=$2; shift ;; esac
    shift
done
[ -n "$fail" ] && exit 22
echo "<html>Not Found</html>" > "$out"
"#,
    );
    s.run(&["download", "t", "-y"]).failed("Download failed");
    assert!(isos(&s).is_empty(), "{:?}", isos(&s));
}

#[test]
fn a_no_to_a_cd_download_fetches_nothing() {
    let s = Sandbox::new();
    s.file("src", "payload");
    item(&s, "src", "t.iso", GOOD);
    s.answered("n\n", &["download", "t"])
        .says("Download 'Test' now?")
        .failed("Nothing downloaded");
    assert!(isos(&s).is_empty());
    s.vm("v", &["ARCH=ppc", "DEFAULT_INSTALLER=\"t\""]);
    s.answered("n\n", &["run", "v"])
        .says("Download it now?")
        .failed("Nothing downloaded");
    assert!(isos(&s).is_empty() && !s.exists("home/vms/v/hdd.qcow2"));
}

/// The question's default is yes, shown as [Y/n].
#[test]
fn enter_alone_takes_the_default_answer() {
    let s = Sandbox::new();
    s.file("src", "payload");
    item(&s, "src", "t.iso", GOOD);
    s.answered("\n", &["download", "t"]).ok().says("[Y/n]");
    assert_eq!(isos(&s), ["t.iso"]);
}

/// Trying again, or another address, would not help.
#[test]
fn a_full_disk_is_named_as_such() {
    let s = Sandbox::new();
    s.file("src", "payload");
    item(&s, "src", "t.iso", GOOD);
    s.stub(
        "curl",
        "#!/bin/sh\ncase $1 in -sIL) exit 0 ;; *) exit 23 ;; esac\n",
    );
    s.run(&["download", "t", "-y"])
        .failed("the disk is full")
        .says(&s.text("home/iso"))
        .never("Check the connection");
}

/// Told before the download, not by curl after half of it.
#[test]
fn a_download_larger_than_the_free_space_is_not_started() {
    let s = Sandbox::new();
    // Onto the shared disk, which by its own account has room enough: the
    // folder the download passes through does not.
    let mut hfs = vec![0u8; 8192];
    hfs[1024..1026].copy_from_slice(b"BD");
    hfs[1044..1048].copy_from_slice(&u32::MAX.to_be_bytes());
    hfs[1058..1060].copy_from_slice(&u16::MAX.to_be_bytes());
    s.file("home/shared/shared-disk.img", hfs);
    // The larger size is one that cannot be added to without overflowing i64.
    for (size, key) in [
        ("9000000000000000000", "myst"),
        ("200000000000000", "myst"),
        ("200000000000000", "simcity2000"),
    ] {
        s.stub(
            "curl",
            &format!("#!/bin/sh\ncase $1 in -sIL) echo 'Content-Length: {size}'; exit 0 ;; esac\necho fetched >&2; exit 96\n"),
        );
        let ran = s.run(&["download", key, "-y"]);
        let ran = ran
            .failed("Not enough free space")
            .says("Nothing was downloaded")
            .says("Only the download is checked");
        assert!(!ran.err.contains("fetched"), "{}", ran.err);
    }
}

/// Without a terminal, a download of 100 MB or more needs --yes; a smaller one
/// does not.
#[test]
fn only_a_large_download_to_the_shared_disk_needs_a_yes_without_a_terminal() {
    let s = Sandbox::new();
    let mut hfs = vec![0u8; 8192];
    hfs[1024..1026].copy_from_slice(b"BD");
    hfs[1044..1048].copy_from_slice(&u32::MAX.to_be_bytes());
    hfs[1058..1060].copy_from_slice(&u16::MAX.to_be_bytes());
    s.file("home/shared/shared-disk.img", hfs);
    let json = format!(
        r#"{{"cds":{{"t":{{"filename":"App","url":"file:///x","md5":"{GOOD}","delivery":"shared"}}}}}}"#
    );
    s.file("home/iso/custom-software.json", json);
    for (size, asks) in [(100 << 20, true), ((100 << 20) - 1, false)] {
        s.stub(
            "curl",
            &format!("#!/bin/sh\ncase $1 in -sIL) echo 'Content-Length: {size}'; exit 0 ;; esac\necho fetched >&2; exit 96\n"),
        );
        let ran = s.run(&["download", "t"]);
        let ran = ran.failed("");
        assert_eq!(ran.err.contains("Nothing downloaded"), asks, "{}", ran.err);
        assert_eq!(ran.err.contains("fetched"), !asks, "{}", ran.err);
    }
    // A size the server will not say may be anything, and 0 says nothing.
    for answer in ["exit 22", "echo 'Content-Length: 0'; exit 0"] {
        s.stub(
            "curl",
            &format!("#!/bin/sh\ncase $1 in -sIL) {answer} ;; esac\necho fetched >&2; exit 96\n"),
        );
        s.run(&["download", "t"])
            .failed("Nothing downloaded")
            .never("fetched");
    }
}

/// A connection that breaks goes on from where it was, not from the start.
#[test]
fn a_broken_download_is_resumed() {
    let s = Sandbox::new();
    s.stub(
        "curl",
        r#"#!/bin/sh
case $1 in -sIL) exit 0 ;; esac
echo "$*" >> "$HOME/asked"
resume=
while [ $# -gt 1 ]; do [ "$1" = -C ] && resume=1; [ "$1" = -o ] && out=$2; shift; done
[ "$resume" ] && { printf load >> "$out"; exit 0; }
printf pay > "$out"
exit 18
"#,
    );
    item(&s, "src", "t.iso", GOOD);
    s.run(&["download", "t", "-y"])
        .ok()
        .says("going on from 0 MB")
        .says("Checksum verified");
    assert_eq!(s.read("home/iso/t.iso"), b"payload");
    assert_eq!(
        String::from_utf8_lossy(&s.read("user/asked"))
            .lines()
            .count(),
        2
    );
}

#[test]
fn a_download_that_gets_nowhere_is_given_up() {
    let s = Sandbox::new();
    s.stub(
        "curl",
        r#"#!/bin/sh
case $1 in -sIL) exit 0 ;; esac
echo >> "$HOME/asked"
while [ $# -gt 1 ]; do [ "$1" = -o ] && out=$2; shift; done
printf x >> "$out"
exit 18
"#,
    );
    item(&s, "src", "t.iso", GOOD);
    s.run(&["download", "t", "-y"]).failed("Download failed");
    assert_eq!(
        String::from_utf8_lossy(&s.read("user/asked"))
            .lines()
            .count(),
        6
    );
    assert!(isos(&s).is_empty(), "{:?}", isos(&s));
    // And one that brings nothing new is not asked for again.
    s.stub(
        "curl",
        "#!/bin/sh\ncase $1 in -sIL) exit 0 ;; esac\necho >> \"$HOME/nothing\"\nexit 18\n",
    );
    s.run(&["download", "t", "-y"]).failed("Download failed");
    assert_eq!(
        String::from_utf8_lossy(&s.read("user/nothing"))
            .lines()
            .count(),
        1
    );
}

/// A zip of "t.iso", holding "payload" uncompressed, that says it is `claimed`
/// bytes long (zip64, so that it can say anything).
fn zip_claiming(claimed: u64) -> Vec<u8> {
    const NAME: &[u8] = b"t.iso";
    const DATA: &[u8] = b"payload";
    let length = u32::try_from(DATA.len()).unwrap().to_le_bytes();
    let name = u16::try_from(NAME.len()).unwrap().to_le_bytes();
    // Version, flags, method (stored), time, date, CRC-32 of DATA, its size.
    let fields: [&[u8]; 7] = [
        &[45, 0],
        &[0; 2],
        &[0; 2],
        &[0; 4],
        &0x422c_6a15_u32.to_le_bytes(),
        &length,
        &[0xff; 4],
    ];
    let mut zip = [b"PK\x03\x04".as_slice(), &fields.concat(), &name, &[0; 2]].concat();
    zip.extend([NAME, DATA].concat());
    let central = zip.len();
    let extra = [[1, 0, 8, 0].as_slice(), &claimed.to_le_bytes()].concat();
    let extra_length = u16::try_from(extra.len()).unwrap().to_le_bytes();
    zip.extend([b"PK\x01\x02\x2d\x03".as_slice(), &fields.concat(), &name].concat());
    // Extra length, then comment, disk, attributes and the header's offset.
    zip.extend([&extra_length[..], &[0; 14], NAME, &extra].concat());
    let size = u32::try_from(zip.len() - central).unwrap().to_le_bytes();
    let at = u32::try_from(central).unwrap().to_le_bytes();
    zip.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    zip.extend([&size[..], &at, &[0; 2]].concat());
    zip
}

#[test]
fn a_zip_is_not_unpacked_past_the_size_it_says_nor_past_the_room() {
    let s = Sandbox::new();
    item(&s, "a.zip", "t.iso", "");
    for (claimed, refusal) in [
        (3, "holds more than it says"),
        (1 << 60, "Not enough free space"),
    ] {
        s.file("a.zip", zip_claiming(claimed));
        s.run(&["download", "t", "-y"]).failed(refusal);
        assert!(isos(&s).is_empty(), "{:?}", isos(&s));
    }
    s.file("a.zip", zip_claiming(7));
    s.run(&["download", "t", "-y"]).ok();
    assert_eq!(s.read("home/iso/t.iso"), b"payload");
}

/// What a server says on the way to the file, or instead of it, is not the
/// size of the file.
#[test]
fn only_the_size_of_the_file_itself_is_believed() {
    for answer in [
        "echo 'HTTP/1.1 503 Busy'; echo 'Content-Length: 1000000000000000'; exit 22",
        "printf 'HTTP/1.1 302 Found\\r\\nContent-Length: 1000000000000000\\r\\n\\r\\nHTTP/1.1 200 OK\\r\\n\\r\\n'; exit 0",
    ] {
        let s = Sandbox::new();
        item(&s, "src", "t.iso", GOOD);
        s.stub(
            "curl",
            &format!("#!/bin/sh\ncase $1 in -sIL) {answer} ;; esac\necho fetched >&2; exit 96\n"),
        );
        s.run(&["download", "t", "-y"])
            .failed("fetched")
            .never("Not enough free space");
    }
}

#[test]
fn a_sha256_is_checked_and_counts_for_more_than_the_md5() {
    const SHA: &str = "239f59ed55e737c77147cf55ad0c1b030b6d7ee748a7426952f9b852d5a935e5"; // of "payload"
    let list = |s: &Sandbox, md5: &str, sha: &str| {
        let json = format!(
            r#"{{"cds":{{"t":{{"name":"Test","filename":"t.iso","url":"file://{}","md5":"{md5}","sha256":"{sha}"}}}}}}"#,
            s.text("src")
        );
        s.file("home/iso/custom-software.json", json);
    };
    let s = Sandbox::new();
    s.file("src", "payload");
    list(&s, GOOD, &"0".repeat(64));
    s.run(&["download", "t", "-y"]).failed("Checksum mismatch");
    assert!(isos(&s).is_empty(), "{:?}", isos(&s));
    list(&s, "", SHA);
    s.run(&["download", "t", "-y"])
        .ok()
        .says("Checksum verified");
    s.run(&["download", "t"])
        .ok()
        .says("already there and its checksum matches");
    s.file("home/iso/t.iso", "damaged");
    s.run(&["download", "t"]).failed("does not match");
}
