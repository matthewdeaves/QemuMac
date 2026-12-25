use super::*;

const HOME: &str = "/home/u";

fn minimal(extra: &str) -> String {
    format!("ARCH=\"ppc\"\nHD_IMAGE=\"vms/a/hdd.qcow2\"\n{extra}")
}

fn refused(text: &str) -> String {
    load("c.conf", text, HOME).expect_err(text).message
}

fn one(line: &str) -> String {
    parse("c.conf", line, HOME).expect(line)["DESCRIPTION"].clone()
}

#[test]
fn quoting_is_read_as_a_shell_reads_one_assignment() {
    for (written, read) in [
        ("plain", "plain"),
        ("\"two words\"", "two words"),
        ("'single $x `y`'", "single $x `y`"),
        ("a\\ b", "a b"),
        ("\"a \\\"q\\\" \\$z \\n\"", "a \"q\" $z \\n"),
        ("\"a\"'b'c", "abc"),
        ("\"$HOME/x\"", "/home/u/x"),
        ("${HOME}/x", "/home/u/x"),
        ("~/x", "/home/u/x"),
        ("\"~/x\"", "~/x"),
        ("\"v\"   # a comment", "v"),
        ("\"v\";", "v"),
        ("\"\"", ""),
    ] {
        assert_eq!(one(&format!("DESCRIPTION={written}")), read, "{written}");
    }
    assert_eq!(one("  export   DESCRIPTION=x"), "x");
    assert_eq!(
        one("DESCRIPTION=a\nDESCRIPTION=b"),
        "b",
        "the last line wins"
    );
}

#[test]
fn what_a_shell_would_run_is_refused_with_file_and_line() {
    for bad in [
        "DESCRIPTION=$(touch /tmp/x)",
        "DESCRIPTION=\"$(touch x)\"",
        "DESCRIPTION=`id`",
        "DESCRIPTION=\"`id`\"",
        "DESCRIPTION=\"$USER\"",
        "DESCRIPTION=$HOMEX",
        "DESCRIPTION=a b",
        "DESCRIPTION=a; rm -rf x",
        "DESCRIPTION=a && b",
        "DESCRIPTION=a>b",
        "DESCRIPTION=(a b)",
        "DESCRIPTION=\"open",
        "DESCRIPTION='open",
        "DESCRIPTION=end\\",
        "DESCRIPTION = x",
        "rm -rf /",
        "1X=y",
        "=y",
        "DESCRIPTION=\"a\"#no space",
    ] {
        let message = parse("c.conf", &format!("# one\n{bad}"), HOME)
            .expect_err(bad)
            .message;
        assert!(
            message.starts_with("Config 'c.conf' line 2 "),
            "{bad}: {message}"
        );
    }
}

#[test]
fn unknown_settings_and_windows_lines_are_refused() {
    let message = refused(&minimal("RAMSIZE=1G"));
    assert!(
        message.contains("line 3: unknown setting RAMSIZE"),
        "{message}"
    );
    assert!(refused(&minimal("PATH=/x")).contains("unknown setting PATH"));
    assert!(refused("ARCH=ppc\r\nHD_IMAGE=a\r\n").contains("Windows"));
}

#[test]
fn arch_and_hard_disk_are_required() {
    assert!(refused("HD_IMAGE=a").contains("does not set ARCH"));
    assert!(refused("ARCH=\"\"\nHD_IMAGE=a").contains("does not set ARCH"));
    assert!(refused("ARCH=sparc\nHD_IMAGE=a").contains("unsupported ARCH=\"sparc\""));
    assert!(refused("ARCH=ppc").contains("does not set HD_IMAGE"));
}

#[test]
fn defaults_fill_what_is_not_said() {
    let c = load("c.conf", &minimal("RAM_SIZE=\"\""), HOME).unwrap();
    assert_eq!(c.machine_type, "mac99");
    assert_eq!((c.ram_size.as_str(), c.hd_size.as_str()), ("512M", "10G"));
    assert_eq!(c.pram_file, "", "found when the VM starts");
    assert_eq!(c.shared_disk, DEFAULT_SHARED_DISK);
    assert_eq!(c.display_res, "1024x768x32");
    assert_eq!(c.mac_address, "");
    assert_eq!((c.hd_scsi_id, c.cd_scsi_id, c.shared_scsi_id), (6, 3, 4));
    assert!(c.display_zoom && !c.display_smooth && !c.display_fullscreen);
    assert_eq!(c.card, Card::Std);

    let c = load("c.conf", "ARCH=m68k\nHD_IMAGE=disk", HOME).unwrap();
    assert_eq!(c.machine_type, "q800");
    assert_eq!(c.ram_size, "128M");
    assert_eq!(c.display_res, "1152x870x8");
    assert_eq!(c.mac_address, "08:00:07:12:34:56");
    assert_eq!(c.hd_image, "disk");
}

#[test]
fn bad_values_are_refused() {
    for bad in [
        "MACHINE_TYPE=pc",
        "RAM_SIZE=1",
        "RAM_SIZE=0M",
        "RAM_SIZE=01M",
        "RAM_SIZE=1T",
        "HD_SIZE=G",
        "HD_SIZE=0G",
        "HD_SIZE=0.0G",
        "HD_SIZE=1.5.5G",
        "HD_SIZE=-1G",
        "HD_SIZE=10",
        "SHARED_DISK_SIZE=1T",
        "SHARED_DISK_SIZE=512K",
        "SHARED_DISK_SIZE=4096G",
        "HD_SIZE=99999999T",
        "HD_SIZE=3T",
        "HD_SIZE=0.0000001M",
        "HD_SIZE=1e3M",
        "HD_SIZE=+1G",
        "AUDIO_BACKEND=Pa",
        "AUDIO_BACKEND=p_a",
        "DISPLAY_RES=800x600x3",
        "HD_SCSI_ID=1\nSHARED_SCSI_ID=1",
        "CD_SCSI_ID=1\nSHARED_SCSI_ID=1",
        "HD_SCSI_ID=1\nCD_SCSI_ID=1",
        "MAC_ADDRESS=01:00:00:00:00:00",
        "MAC_ADDRESS=08:00:07:aa:bb",
        "MAC_ADDRESS=08:00:07:aa:bb:cg",
        "HD_SCSI_ID=7",
        "CD_SCSI_ID=a",
        "SHARED_SCSI_ID=10",
        "DISPLAY_RES=800x600",
        "DISPLAY_RES=800x600x32,x=1",
        "DISPLAY_ZOOM=yes",
        "DISPLAY_SMOOTH=1",
        "DISPLAY_FULLSCREEN=TRUE",
        "DISPLAY_GPU=vga",
        "KEYBOARD_SWAP_OPT_CMD=on",
        "AUDIO_BACKEND=pa,x=1",
        "SSH_PORT=0",
        "SSH_PORT=65536",
        "SSH_PORT=22-:22",
    ] {
        let message = refused(&minimal(bad));
        assert!(message.starts_with("Config 'c.conf'"), "{bad}: {message}");
    }
    for good in [
        "HD_SIZE=1.5G",
        "HD_SIZE=0.5T",
        "HD_SIZE=2048K",
        "HD_SIZE=4096M",
        "SHARED_DISK_SIZE=2048K",
        "SHARED_DISK_SIZE=512M",
        "SHARED_DISK_SIZE=1G",
        "RAM_SIZE=1G",
        "AUDIO_BACKEND=my-card2",
        "RAM_SIZE=2G",
        "RAM_SIZE=2048M",
        "SSH_PORT=65535",
        "DISPLAY_RES=800x600x24",
    ] {
        load("c.conf", &minimal(good), HOME).expect(good);
    }
}

#[test]
fn a_refusal_says_what_is_allowed() {
    let message = refused(&minimal("SHARED_DISK_SIZE=4096G"));
    assert!(message.contains("'c.conf': SHARED_DISK_SIZE"), "{message}");
    assert!(message.contains("from 1M to 2048G"), "{message}");
    let message = refused(&minimal("COLOUR=red"));
    assert!(message.contains("RAM_SIZE, HD_IMAGE"), "{message}");
    assert!(!message.contains("docs/"), "{message}");
}

#[test]
fn a_path_that_reads_as_an_option_or_a_protocol_is_made_plain() {
    for (given, taken) in [
        ("-x.img", "./-x.img"),
        ("nbd:host", "./nbd:host"),
        ("-d/disk", "./-d/disk"),
        ("vms/a:b.img", "vms/a:b.img"),
        ("/tmp/a:b", "/tmp/a:b"),
    ] {
        let lines = format!("ARCH=ppc\nHD_IMAGE='{given}'\nSHARED_DISK='{given}'");
        let c = load("c.conf", &lines, HOME).unwrap();
        assert_eq!(
            (c.hd_image.as_str(), c.shared_disk.as_str()),
            (taken, taken)
        );
    }
}

#[test]
fn what_qemu_would_refuse_later_is_refused_first() {
    assert!(refused(&minimal("RAM_SIZE=2049M")).contains("at most 2048M"));
    assert!(refused(&minimal("RAM_SIZE=3G")).contains("at most 2048M"));
    assert!(refused(&minimal("MACHINE_TYPE=q800")).contains("does not fit"));
    let m68k = "ARCH=m68k\nHD_IMAGE=a\n";
    assert!(refused(&format!("{m68k}RAM_SIZE=1025M")).contains("at most 1024M"));
    assert!(refused(&format!("{m68k}DISPLAY_RES=1024x768x32")).contains("DISPLAY_RES"));
    assert!(refused(&format!("{m68k}DISPLAY_GPU=radeon9700")).contains("GPU"));
    assert!(refused(&format!("{m68k}CD_SCSI_ID=6")).contains("SCSI"));
    load("c.conf", &format!("{m68k}DISPLAY_RES=640x480x24"), HOME).unwrap();
}

#[test]
fn a_written_config_reads_back() {
    for (arch, card, installer) in [
        (Arch::M68k, Card::Std, None),
        (Arch::Ppc, Card::Radeon, Some("macos_x_tiger")),
    ] {
        let description = "it's a \"test\" $HOME `x` \\ done";
        let text = write(&NewVm {
            name: "My Mac",
            arch,
            card,
            installer,
            description,
            mac_tail: [1, 2, 255],
        });
        let c = load("c.conf", &text, HOME).expect(&text);
        assert_eq!(crate::config::description(&text), description);
        assert_eq!(c.hd_image, "vms/My Mac/hdd.qcow2");
        assert_eq!(c.card, card);
        assert_eq!(c.default_installer, installer.unwrap_or(""));
        assert!(c.mac_address.ends_with(":01:02:ff"), "{}", c.mac_address);
    }
}

#[test]
fn shipped_configs_load() {
    let vms = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vms");
    let mut seen = 0;
    for dir in std::fs::read_dir(vms).unwrap().flatten() {
        let name = dir.file_name().into_string().unwrap();
        let path = dir.path().join(format!("{name}.conf"));
        if let Ok(text) = std::fs::read_to_string(&path) {
            let c = load(&name, &text, HOME).unwrap_or_else(|e| panic!("{e}"));
            assert!(c.hd_image.starts_with(&format!("vms/{name}/")), "{name}");
            assert!(!crate::config::description(&text).is_empty(), "{name}");
            seen += 1;
        }
    }
    assert!(seen >= 6);
}

/// The manual's tables say what the code allows.
#[test]
fn the_manual_shows_the_machines_and_modes_of_the_tables() {
    let manual = include_str!("../../docs/CONFIG.md");
    let machines = format!(
        "`{}` (m68k), `{}` (ppc)",
        Arch::M68k.machine(),
        Arch::Ppc.machine()
    );
    assert!(manual.contains(&machines), "{machines}");
    for (sizes, depths) in M68K_MODES {
        for size in *sizes {
            let row = format!("| {size} | {} |", depths.join(", "));
            assert!(manual.contains(&row), "{row}");
        }
    }
    let depths = format!("ppc depths: {}", choices(PPC_DEPTHS));
    assert!(manual.contains(&depths), "{depths}");
}

/// Every setting has a row, no row is of a setting that is not one, and each
/// row gives the defaults and size limits of the code.
#[test]
fn the_manual_shows_every_setting_and_its_default() {
    let manual = include_str!("../../docs/CONFIG.md");
    let table = manual.split("## Settings").nth(1).unwrap();
    let rows: Vec<Vec<&str>> = table
        .lines()
        .skip_while(|l| !l.starts_with("| `"))
        .take_while(|l| l.starts_with('|'))
        .map(|l| l.split('|').map(str::trim).collect())
        .collect();
    let mut shown: Vec<&str> = rows.iter().map(|r| r[1].trim_matches('`')).collect();
    let mut known: Vec<&str> = SETTINGS.iter().map(|s| s.0).collect();
    shown.sort_unstable();
    known.sort_unstable();
    assert_eq!(shown, known);
    for &(name, m68k, ppc, ..) in SETTINGS {
        let row = rows.iter().find(|r| r[1] == format!("`{name}`")).unwrap();
        let default = match (m68k, ppc) {
            ("", "") if name == "SHARED_DISK" => format!("`{DEFAULT_SHARED_DISK}`"),
            // No value of its own: the cell says what happens instead.
            ("", "") => {
                assert!(!row[2].contains('`'), "{name}: {}", row[2]);
                continue;
            }
            (a, "") => format!("`{a}` (m68k), none (ppc)"),
            (a, b) if a == b => format!("`{a}`"),
            (a, b) => format!("`{a}` (m68k), `{b}` (ppc)"),
        };
        assert_eq!(row[2], default, "{name}");
    }
    for name in ["HD_SIZE", "SHARED_DISK_SIZE"] {
        let row = rows.iter().find(|r| r[1] == format!("`{name}`")).unwrap();
        assert!(row[3].contains("1M to 2T"), "{name}: {}", row[3]);
    }
}

#[test]
fn the_refusal_of_a_mode_lists_the_modes() {
    let m68k = "ARCH=m68k\nHD_IMAGE=a\nDISPLAY_RES=1152x870x24";
    let message = refused(m68k);
    let modes =
        "Allowed: 640x480 or 800x600 at depth 1, 2, 4, 8 or 24, or 1152x870 at depth 1, 2, 4 or 8,";
    assert!(message.contains(modes), "{message}");
    assert_eq!(choices(&["a"]), "a");
}

/// A comment or a `;` may follow a value, as far as a shell would read it so.
#[test]
fn what_may_follow_a_value() {
    for good in ["\"v\"; # c", "\"v\" ;", "v ; # c"] {
        assert_eq!(one(&format!("DESCRIPTION={good}")), "v", "{good}");
    }
    for bad in ["\"v\";#c", "\"v\"; x"] {
        refused(&minimal(&format!("DESCRIPTION={bad}")));
    }
}

#[test]
fn a_home_in_another_line_does_not_hide_the_description() {
    for line in [
        r#"HD_IMAGE="$HOME/disk""#,
        "HD_IMAGE=~/disk",
        r#"PRAM_FILE="${HOME}/p""#,
    ] {
        let text = format!("ARCH=\"ppc\"\n{line}\nDESCRIPTION=\"My Mac\"\n");
        assert_eq!(crate::config::description(&text), "My Mac", "{line}");
    }
}
