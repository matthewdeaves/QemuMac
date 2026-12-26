//! `run`: what is checked, what is written, and what QEMU is given.

mod common;
use common::{copy_program, Sandbox};
use std::fs;

const PPC: &str = "ARCH=\"ppc\"";
const M68K: &str = "ARCH=\"m68k\"";

#[test]
fn a_quadra_starts() {
    let s = Sandbox::new();
    s.installed("q", &[M68K]);
    let ran = s
        .run(&["run", "q"])
        .ok()
        .says("Initialise it as Mac OS Standard (HFS)");
    for a in [
        "q800,audiodev=audio0",
        "roms/800.ROM",
        "file=vms/q/hdd.qcow2.pram,format=raw,if=mtd",
    ] {
        assert!(ran.arg(a), "{a}\n{}", ran.out);
    }
    assert!(ran.arg("scsi-hd,scsi-id=6,drive=hd0"));
    assert!(ran.arg("scsi-hd,scsi-id=4,drive=shared0"));
    let pram = s.read("home/vms/q/hdd.qcow2.pram");
    assert_eq!(pram.len(), 256);
    assert_eq!(&pram[120..124], &[0xff, 0xff, 0xff, 0xd9]);
    assert!(s.exists("home/shared/shared-disk.img"), "made on first use");
}

#[test]
fn a_powermac_starts_without_rom_or_pram() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    fs::remove_file(s.path("home/roms/800.ROM")).unwrap();
    let ran = s.run(&["run", "p"]).ok();
    assert!(ran.arg("mac99,via=pmu") && !ran.arg("roms/800.ROM"));
    assert!(!s.exists("home/vms/p/hdd.qcow2.pram"));
}

#[test]
fn a_vm_is_named_by_name_or_by_file_from_where_you_are() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    s.file("elsewhere/cd.iso", "cd");
    for name in ["p", "../home/vms/p/p.conf"] {
        let mut c = s.command(&["run", name, "--iso", "cd.iso"]);
        let out = c.current_dir(s.path("elsewhere")).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{name}: {text}");
        assert!(
            text.contains(&format!("file={},", s.text("elsewhere/cd.iso"))),
            "{text}"
        );
    }
    s.run(&["run", "nobody"])
        .failed("Config file not found (vms/nobody/nobody.conf)");
}

#[test]
fn booting_from_the_cd() {
    let s = Sandbox::new();
    s.installed("q", &[M68K]);
    s.file("x.iso", "cd");
    let ran = s
        .run(&["run", "q", "--iso", "x.iso", "--boot-from-cd"])
        .ok();
    assert!(ran.arg("scsi-cd,scsi-id=3,drive=cd0"));
    assert_eq!(
        &s.read("home/vms/q/hdd.qcow2.pram")[120..124],
        &[0xff, 0xff, 0xff, 0xdc]
    );
    s.run(&["run", "q"]).ok();
    assert_eq!(
        s.read("home/vms/q/hdd.qcow2.pram")[123],
        0xd9,
        "and back again"
    );
    s.run(&["run", "q", "--boot-from-cd"]).failed("needs a CD");
    s.run(&["run", "q", "--iso", "none.iso"])
        .failed("not found");
}

#[test]
fn something_that_is_not_a_pram_file_is_not_patched() {
    let s = Sandbox::new();
    s.installed("q", &[M68K]);
    s.file("home/vms/q/pram.img", "my notes");
    s.run(&["run", "q"]).failed("is not a PRAM file");
    assert_eq!(s.read("home/vms/q/pram.img"), b"my notes");
}

#[test]
fn a_pram_that_cannot_be_written_leaves_no_disk() {
    let s = Sandbox::new();
    s.vm("q", &[M68K, "PRAM_FILE=\"vms/q/in-the-way/pram.img\""]);
    s.file("home/vms/q/in-the-way", "");
    s.run(&["run", "q"]).failed("Failed to create directory");
    assert!(!s.exists("home/vms/q/hdd.qcow2"));
}

#[test]
fn a_disk_qemu_img_cannot_make_leaves_nothing() {
    let s = Sandbox::new();
    s.vm("p", &[PPC]);
    s.file("home/shared/shared-disk.img", "BD");
    s.stub(
        "qemu-img",
        "#!/bin/sh\n[ \"$1\" = create ] && { echo half > \"$4\"; echo no space >&2; exit 1; }\n",
    );
    s.run_cd("p")
        .failed("Failed to create disk image")
        .says("no space");
    assert_eq!(s.names("home/vms/p"), ["hdd.qcow2.qemumac.lock", "p.conf"]);
}

#[test]
fn nothing_is_made_when_a_check_fails() {
    let s = Sandbox::new();
    s.vm("old", &[PPC]);
    s.run_env(&[("QEMU_STUB_VERSION", "8.1.0")], &["run", "old"])
        .failed("too old");
    s.vm("gpu", &[PPC, "DISPLAY_GPU=\"radeon9700\""]);
    s.run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["run", "gpu"])
        .failed("ati-radeon-9700");
    s.vm("audio", &[M68K, "AUDIO_BACKEND=\"alsa\""]);
    s.run(&["run", "audio"]).failed("AUDIO_BACKEND=\"alsa\"");
    s.vm("bad", &[PPC, "RAM_SIZE=\"9G\""]);
    s.run(&["run", "bad"]).failed("at most 2048M");
    s.vm("installer", &[PPC, "DEFAULT_INSTALLER=\"nothing\""]);
    s.run(&["run", "installer"])
        .failed("not in the software database");
    for vm in ["old", "gpu", "audio", "bad", "installer"] {
        assert!(!s.exists(&format!("home/vms/{vm}/hdd.qcow2")), "{vm}");
        assert!(!s.exists(&format!("home/vms/{vm}/pram.img")), "{vm}");
    }
    assert!(!s.exists("home/shared"), "no shared disk either");
}

#[test]
fn settings_are_never_run_and_do_not_leak_between_vms() {
    let s = Sandbox::new();
    s.vm("evil", &[PPC, "DESCRIPTION=\"$(touch ran)\""]);
    s.run(&["run", "evil"]).failed("line 2");
    assert!(!s.exists("home/ran"));
    s.installed("a", &[PPC, "SSH_PORT=\"2222\""]);
    s.installed("b", &[PPC]);
    let ran = s
        .run_env(
            &[("SSH_PORT", "1"), ("RAM_SIZE", "2G"), ("ARCH", "m68k")],
            &["run", "b"],
        )
        .ok();
    assert!(ran.arg("user,id=net0") && ran.arg("512M"), "{}", ran.out);
}

#[test]
fn a_config_may_not_point_two_things_at_one_file() {
    let s = Sandbox::new();
    s.installed("a", &[PPC, "SHARED_DISK=\"vms/a/hdd.qcow2\""]);
    s.run(&["run", "a"])
        .failed("HD_IMAGE and SHARED_DISK are the same file");
    s.installed("c", &[M68K, "PRAM_FILE=\"one\"", "SHARED_DISK=\"one\""]);
    s.run(&["run", "c"])
        .failed("PRAM_FILE and SHARED_DISK are the same file");
    s.installed("b", &[M68K, "PRAM_FILE=\"vms/b/hdd.qcow2\""]);
    s.run(&["run", "b"])
        .failed("PRAM_FILE and HD_IMAGE are the same file");
    assert_eq!(s.read("home/vms/b/hdd.qcow2"), b"QFI\xfbsystem");
    s.vm("c", &[PPC, "HD_IMAGE=\"vms\""]);
    s.run(&["run", "c"]).failed("not a disk image file");
}

#[test]
fn a_first_run_downloads_the_default_installer_and_boots_it() {
    let s = Sandbox::new();
    s.file("installer.iso", "install me");
    let custom = format!(
        r#"{{"cds":{{"macos_x_tiger":{{"url":"file://{}","md5":null}}}}}}"#,
        s.text("installer.iso")
    );
    s.file("home/iso/custom-software.json", custom);
    s.vm("t", &[PPC, "DEFAULT_INSTALLER=\"macos_x_tiger\""]);
    // The real qemu-img cannot map a file that is not there.
    let img = String::from_utf8(s.read("bin/qemu-img")).unwrap();
    s.stub(
        "qemu-img",
        &img.replacen("map) ", "map) [ -e \"$3\" ] || exit 1; ", 1),
    );
    let ran = s
        .run(&["run", "t", "-y"])
        .ok()
        .says("will be downloaded to iso/");
    assert!(
        ran.arg("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=1"),
        "{}",
        ran.out
    );
    ran.says("First boot")
        .says("Disk Utility and initialise the hard disk")
        .says("If you stop before initialising the hard disk, run");
    let isos: Vec<String> = s
        .names("home/iso")
        .into_iter()
        .filter(|n| {
            std::path::Path::new(n)
                .extension()
                .is_some_and(|e| e == "iso")
        })
        .collect();
    assert_eq!(isos.len(), 1);
    // Stopped before installing: the disk is still empty, so it starts again.
    s.run(&["run", "t", "-y"]).ok().says("First boot");
    s.disk("home/vms/t/hdd.qcow2", "system");
    let ran = s.run(&["run", "t", "-y"]).ok().never("First boot");
    assert!(!ran.arg("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=1"));
}

#[test]
fn an_iso_named_wins_over_the_default_installer() {
    let s = Sandbox::new();
    s.vm("t", &[PPC, "DEFAULT_INSTALLER=\"macos_x_tiger\""]);
    s.file("x.iso", "cd");
    let ran = s
        .run(&["run", "t", "--iso", "x.iso"])
        .ok()
        .says("instead of the default installer");
    // The disk is empty, so it boots from the CD without being told to.
    assert!(
        ran.arg("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=1"),
        "{}",
        ran.out
    );
    assert_eq!(s.names("home/iso"), Vec::<String>::new());
}

#[test]
fn first_boot_help_for_each_installer() {
    let s = Sandbox::new();
    for (key, step) in [
        ("macos_x_leopard", "installation failed: that is expected"),
        ("macos_x_tiger", "close the window"),
        ("apple_legacy_recovery", "Install Mac OS 7.6.1 from the CD"),
        ("macos922", "Run the installer onto it"),
    ] {
        let custom = format!(
            r#"{{"cds":{{"{key}":{{"url":"file://{}","md5":null}}}}}}"#,
            s.text("cd")
        );
        s.file("cd", "cd");
        s.file("home/iso/custom-software.json", custom);
        let arch = if key == "apple_legacy_recovery" {
            M68K
        } else {
            PPC
        };
        s.vm(key, &[arch, &format!("DEFAULT_INSTALLER=\"{key}\"")]);
        // The commands are whole: this test runs from outside the folder, so
        // the CD has its full path.
        let ran = s.run(&["run", key, "-y"]).ok();
        let note = "only one kind of volume";
        assert_eq!(
            ran.err.contains(note) || ran.out.contains(note),
            key == "apple_legacy_recovery",
            "{key}"
        );
        ran.says(step)
            .says(&format!("run {key} --iso "))
            // Quoted where its name needs it.
            .says(&format!("{}/", s.text("home/iso")));
    }
}

/// As the menu does: nothing is started, and nothing is made.
#[test]
fn an_empty_disk_without_a_cd_is_not_started() {
    let s = Sandbox::new();
    s.vm("my mac", &[PPC]);
    s.file("home/iso/x.iso", "cd"); // only a CD that is named counts
    for flags in [&[][..], &["--boot-from-cd"]] {
        let args = [&["run", "my mac"][..], flags].concat();
        let ran = s
            .run(&args)
            .failed("no CD to start from")
            .says(" download")
            .says("run 'my mac' --iso CD.iso --boot-from-cd");
        assert!(!ran.started());
    }
    assert!(!s.exists("home/vms/my mac/hdd.qcow2"));
    assert!(!s.exists("home/shared/shared-disk.img"));
}

/// Unknown is not empty.
#[test]
fn a_disk_that_cannot_be_looked_into_is_started_without_a_cd() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    s.stub(
        "qemu-img",
        "#!/bin/sh\n[ \"$1\" = map ] && exit 1\n[ \"$1\" = create ] && echo made > \"$4\"\nexit 0\n",
    );
    let ran = s.run(&["run", "p"]).ok().never("First boot");
    assert!(ran.started());
}

#[test]
fn a_missing_rom_is_downloaded() {
    let s = Sandbox::new();
    fs::remove_file(s.path("home/roms/800.ROM")).unwrap();
    s.file("rom", "the rom");
    s.file(
        "home/iso/custom-software.json",
        format!(
            r#"{{"roms":{{"quadra800":{{"url":"file://{}","md5":null}}}}}}"#,
            s.text("rom")
        ),
    );
    s.installed("q", &[M68K]);
    s.run(&["run", "q"]).ok();
    assert_eq!(s.read("home/roms/800.ROM"), b"the rom");
}

#[test]
fn radeon_firmware_is_written_and_left_alone() {
    let s = Sandbox::new();
    s.installed("g", &[PPC, "DISPLAY_GPU=\"radeon9700\""]);
    s.file("home/roms/radeon/README.md", "mine");
    let ran = s
        .run(&["run", "g"])
        .ok()
        .says("ATI Radeon 9700 PRO (128 MB)");
    assert!(
        ran.arg("ati-radeon-9700,addr=0e.0,vgamem_mb=128,romfile="),
        "{}",
        ran.out
    );
    assert!(s.exists("home/roms/radeon/openbios-ppc"));
    assert_eq!(s.read("home/roms/radeon/README.md"), b"mine");
}

#[test]
fn a_local_build_is_preferred() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    fs::create_dir_all(s.path("no-qemu/bin")).unwrap();
    for tool in ["qemu-system-ppc", "qemu-img"] {
        copy_program(s.path("bin").join(tool), s.path("no-qemu/bin").join(tool));
    }
    s.run(&["run", "p"]).ok().says("Using the local QEMU build");
}

#[test]
fn macos_display_and_audio() {
    let s = Sandbox::macos();
    s.installed("p", &[PPC, "DISPLAY_SMOOTH=\"true\""]);
    let ran = s.run(&["run", "p"]).ok();
    assert!(
        ran.arg("cocoa,zoom-to-fit=on,zoom-interpolation=on"),
        "{}",
        ran.out
    );
    assert!(ran.arg("coreaudio,id=audio0"));
    let ran = s
        .run_env(&[("QEMU_STUB_NO_SMOOTH", "1")], &["run", "p"])
        .ok();
    assert!(ran.arg("cocoa,zoom-to-fit=on"), "{}", ran.out);
}

#[test]
fn a_missing_qemu_says_how_to_get_one() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    fs::remove_file(s.path("bin/qemu-system-ppc")).unwrap();
    let mut c = s.command(&["run", "p"]);
    let out = c.env("PATH", s.path("bin")).output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && text.contains("install"), "{text}");
}

#[test]
fn menus() {
    let s = Sandbox::new();
    s.installed("a", &[PPC, "DESCRIPTION=\"First\""]);
    s.installed("b", &[M68K]);
    s.file("home/iso/x.iso", "cd");
    // VM a, the ISO, boot from the CD.
    let ran = s.typed("1\n2\n2\n", &[]).ok().says("a - First");
    assert!(
        ran.arg("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=1"),
        "{}",
        ran.err
    );
    // VM a, the ISO, boot from the hard disk with the CD beside it.
    let ran = s.typed("1\n2\n1\n", &[]).ok();
    assert!(
        ran.arg("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=2")
            && ran.arg("ide-hd,bus=ide.0,unit=0,drive=hd0,bootindex=1"),
        "{}",
        ran.out
    );
    // VM a, back, VM b, no ISO.
    let ran = s.typed("1\n3\n2\n1\n", &[]).ok();
    assert!(ran.arg("q800,audiodev=audio0"), "{}", ran.err);
    let ran = s.typed("9\nx\n\n3\n", &[]).ok().says("Invalid selection");
    assert!(!ran.started());
    s.typed("", &[]).failed("Exiting");
}

#[test]
fn a_taken_ssh_port_is_named_with_the_setting_before_any_disk() {
    let s = Sandbox::new();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    s.vm("p", &[PPC, &format!("SSH_PORT=\"{port}\"")]);
    s.run(&["run", "p"])
        .failed(&format!("Port {port} cannot be used"))
        .says("Change SSH_PORT in vms/p/p.conf");
    assert!(!s.exists("home/vms/p/hdd.qcow2"));
    drop(taken);
    // A test that started a program meanwhile may hold a copy of it a moment more.
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.run_cd("p").ok();
}

#[test]
fn a_radeon_vm_says_what_each_system_can_do_about_it() {
    for (mut s, told, never) in [
        (Sandbox::new(), "set DISPLAY_GPU=\"std\"", "--method radeon"),
        (
            Sandbox::macos(),
            "install --method radeon",
            "DISPLAY_GPU=\"std\"",
        ),
    ] {
        s.installed("g", &[PPC, "DISPLAY_GPU=\"radeon9700\""]);
        s.run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["run", "g"])
            .failed(told)
            .never(never);
        s.os = "macos";
    }
}

#[test]
fn a_radeon_vm_needs_every_firmware_file() {
    for name in ["openbios-ppc", "ppc-ndrvloader", "qemu_vga.ndrv"] {
        let s = Sandbox::new();
        s.installed("g", &[PPC, "DISPLAY_GPU=\"radeon9700\""]);
        // Something that is no file is where it belongs, and is left there.
        fs::create_dir_all(s.path("home/roms/radeon").join(name)).unwrap();
        let ran = s
            .run(&["run", "g"])
            .failed("Radeon firmware is missing")
            .says(name);
        assert!(!ran.started());
    }
}

#[test]
fn a_new_folder_gets_the_shipped_vms() {
    let s = Sandbox::new();
    fs::remove_dir(s.path("home/vms")).unwrap();
    let ran = s.run(&["list"]).ok();
    assert_eq!(ran.out.lines().count(), 6, "{}", ran.out);
}

/// A first run whose installer download does this meanwhile.
fn meanwhile(what: &str) -> Sandbox {
    meanwhile_for(PPC, what)
}

fn meanwhile_for(arch: &str, what: &str) -> Sandbox {
    let s = Sandbox::new();
    let key = if arch == M68K {
        "apple_legacy_recovery"
    } else {
        "macos_x_tiger"
    };
    s.file("installer.iso", "install me");
    s.file(
        "home/iso/custom-software.json",
        format!(
            r#"{{"cds":{{"{key}":{{"url":"file://{}","md5":null}}}}}}"#,
            s.text("installer.iso")
        ),
    );
    s.vm("t", &[arch, &format!("DEFAULT_INSTALLER=\"{key}\"")]);
    let real = String::from_utf8(s.read("bin/curl")).unwrap();
    let hd = s.text("home/vms/t/hdd.qcow2");
    let script = format!("#!/bin/sh\nhd='{hd}'\n{what}\n");
    s.stub("curl", &real.replacen("#!/bin/sh\n", &script, 1));
    s
}

#[test]
fn a_disk_that_appears_during_the_download_is_not_used_as_new() {
    let s = meanwhile("echo theirs > \"$hd\"");
    let ran = s
        .run(&["run", "t", "-y"])
        .failed("appeared while QemuMac was waiting");
    assert!(!ran.started());
    assert_eq!(s.read("home/vms/t/hdd.qcow2"), b"theirs\n");
}

#[test]
fn a_disk_written_or_opened_during_the_download_stops_the_start() {
    let s = meanwhile("echo theirs > \"$hd\"");
    s.disk("home/vms/t/hdd.qcow2", "");
    s.run(&["run", "t", "-y"])
        .failed("was written to while QemuMac was waiting");
    // Attached while waiting.
    let s = meanwhile("d=$(dirname \"$0\")/../sys/loop0/loop; mkdir -p \"$d\"; echo \"$hd\" > \"$d/backing_file\"");
    s.disk("home/vms/t/hdd.qcow2", "");
    s.run(&["run", "t", "-y"]).failed("already running");
}

#[test]
fn ctrl_c_while_a_disk_is_made_leaves_none() {
    let s = Sandbox::new();
    s.vm("p", &[PPC]);
    s.stub(
        "qemu-img",
        "#!/bin/sh\n[ \"$1\" = create ] && { echo half > \"$4\"; kill -INT $PPID; sleep 1; exit 0; }\n",
    );
    s.file("home/shared/shared-disk.img", "BD");
    let ran = s.run_cd("p");
    assert_eq!(ran.code, 130, "{}", ran.err);
    assert_eq!(s.names("home/vms/p"), ["hdd.qcow2.qemumac.lock", "p.conf"]);
}

#[test]
fn a_disk_qemu_img_will_not_report_on_counts_as_used() {
    let s = Sandbox::new();
    s.vm("t", &[PPC, "DEFAULT_INSTALLER=\"macos_x_tiger\""]);
    s.disk("home/vms/t/hdd.qcow2", "");
    s.stub(
        "qemu-img",
        "#!/bin/sh\n[ \"$1\" = create ] && { : > \"$4\"; exit 0; }\nexit 1\n",
    );
    s.run(&["run", "t"]).ok().never("First boot");
    assert_eq!(s.names("home/iso"), Vec::<String>::new());
}

#[test]
fn the_oldest_version_starts_and_an_unreadable_one_does_not_block() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    s.run_env(&[("QEMU_STUB_VERSION", "8.2.0")], &["run", "p"])
        .ok();
    s.run_env(&[("QEMU_STUB_VERSION", "")], &["run", "p"])
        .ok()
        .says("Could not read the QEMU version");
}

#[test]
fn a_socket_left_by_an_earlier_run_is_removed_and_nothing_else() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    let socket = "home/vms/p/hdd.qcow2.sock";
    drop(std::os::unix::net::UnixListener::bind(s.path(socket)).unwrap());
    s.run(&["run", "p"]).ok();
    assert!(!s.exists(socket));
    s.file(socket, "not a socket");
    s.run(&["run", "p"]).ok();
    assert!(s.exists(socket));
}

#[test]
fn a_printed_command_works_as_printed() {
    let s = Sandbox::new();
    s.vm("my mac's", &[PPC]);
    let ran = s.run(&["run", "my mac's"]).failed("no CD to start from");
    s.file("CD.iso", "cd"); // where the command is typed
    s.shell(&ran.advised("--boot-from-cd")).ok();
}

#[test]
fn a_disk_size_that_cannot_be_made_is_named_and_leaves_nothing() {
    let s = Sandbox::new();
    s.vm("big", &["ARCH=\"ppc\"", "HD_SIZE=\"2T\""]);
    s.stub(
        "qemu-img",
        "#!/bin/sh\n[ \"$1\" = create ] && { echo too large >&2; exit 1; }\nexit 0\n",
    );
    s.run_cd("big").failed("HD_SIZE").says("too large");
    assert!(!s.exists("home/shared/shared-disk.img"));
    assert!(!s.exists("home/vms/big/hdd.qcow2"));
}

/// The shared disk is made after the hard disk and before it is put in place:
/// a blank hard disk left by a failed start would keep the size it was made at.
#[test]
fn a_shared_disk_that_cannot_be_made_leaves_no_hard_disk() {
    let s = Sandbox::new();
    s.vm("t", &[PPC]);
    s.stub(
        "qemu-img",
        "#!/bin/sh\ncase \"$1 $3\" in \"create raw\") echo disk full >&2; exit 1 ;; create*) echo made > \"$4\" ;; esac\n",
    );
    s.file("home/shared/.keep", "");
    s.run_cd("t").failed("SHARED_DISK_SIZE").says("disk full");
    assert!(!s.exists("home/shared/shared-disk.img"));
    assert_eq!(s.names("home/vms/t"), ["hdd.qcow2.qemumac.lock", "t.conf"]);
}

/// A VM that is up holds its own port, so it is asked about first.
#[test]
fn a_running_vm_is_called_running_not_a_port_clash() {
    let s = Sandbox::new();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    s.installed("p", &[PPC, &format!("SSH_PORT=\"{port}\"")]);
    let running = common::hold_open(&s.path("home/vms/p/hdd.qcow2"));
    s.run(&["run", "p"])
        .failed("already running")
        .never("cannot be used");
    drop(running);
}

/// "Cannot tell" about the shared disk is never "free".
#[test]
fn a_shared_disk_of_unknown_use_is_not_attached() {
    let s = Sandbox::new();
    s.installed("p", &["ARCH=\"ppc\""]);
    s.file("home/shared/shared-disk.img", "volume");
    s.stub(
        "lsof",
        "#!/bin/sh\nfor a; do last=$a; done\ncase $last in *shared*) echo trouble >&2 ;; esac\nexit 1\n",
    );
    let ran = s
        .run(&["run", "p"])
        .ok()
        .says("is NOT attached")
        .says("cannot tell whether it is in use");
    assert!(ran.started());
    assert!(!ran.out.contains("id=shared0"), "{}", ran.out);
}

#[test]
fn a_disk_name_that_reads_as_an_option_or_a_protocol_is_a_file() {
    for (given, taken) in [("-x.qcow2", "./-x.qcow2"), ("nbd:x", "./nbd:x")] {
        let s = Sandbox::new();
        s.vm("p", &["ARCH=\"ppc\"", &format!("HD_IMAGE=\"{given}\"")]);
        let ran = s.run_cd("p").ok();
        assert!(ran.out.contains(&format!("file={taken},")), "{}", ran.out);
        assert!(s.exists(&format!("home/{given}")));
    }
}

/// Every value is checked before any disk is made.
#[test]
fn a_shared_disk_size_that_cannot_be_made_stops_before_any_disk() {
    let s = Sandbox::new();
    s.vm("p", &["ARCH=\"ppc\"", "SHARED_DISK_SIZE=\"9999999G\""]);
    s.run(&["run", "p"])
        .failed("vms/p/p.conf")
        .says("SHARED_DISK_SIZE=\"9999999G\"")
        .says("from 1M to 2048G");
    assert!(!s.exists("home/vms/p/hdd.qcow2"));
}

#[test]
fn a_running_vm_that_has_the_shared_disk_is_named() {
    let s = Sandbox::new();
    s.installed("tiger", &["ARCH=\"ppc\""]);
    s.file("home/shared/shared-disk.img", "volume");
    let _disk = common::hold_open(&s.path("home/vms/tiger/hdd.qcow2"));
    let _shared = common::hold_open(&s.path("home/shared/shared-disk.img"));
    s.run(&["shared", "mount"])
        .failed("VM 'tiger' is running with it")
        .says("shut down the Mac in it");
}

/// Nothing that QEMU would refuse, or that would be made in the wrong place, is
/// found out after a disk has been made.
#[test]
fn a_path_or_display_no_start_can_use_stops_before_any_disk() {
    let s = Sandbox::new();
    let long = format!("HD_IMAGE=\"{}/hdd.qcow2\"", "d".repeat(100));
    for (vm, line, said) in [
        ("home", "HD_IMAGE=~bob/disk.qcow2", "is not expanded"),
        ("quoted", "HD_IMAGE=\"~/disk.qcow2\"", "is not expanded"),
        ("shared", "SHARED_DISK=~bob/shared.img", "is not expanded"),
        ("pram", "PRAM_FILE=~bob/pram.img", "is not expanded"),
        ("long", long.as_str(), "too long"),
        ("wide", "DISPLAY_RES=\"99999x768x32\"", "up to 8192"),
    ] {
        s.vm(vm, &[PPC, line]);
        s.run(&["run", vm]).failed(said);
        assert_eq!(s.names(&format!("home/vms/{vm}")), [format!("{vm}.conf")]);
    }
    assert!(!s.exists("home/~bob") && !s.exists("home/~"));
    assert!(!s.exists("home/shared"));
}

/// An earlier QemuMac may have made a disk in a folder of such a name.
#[test]
fn a_disk_already_in_a_folder_of_that_name_is_used() {
    let s = Sandbox::new();
    s.vm("p", &[PPC, "HD_IMAGE=\"~/disk.qcow2\""]);
    s.disk("home/~/disk.qcow2", "system");
    let ran = s.run(&["run", "p"]).ok();
    assert!(ran.out.contains("file=~/disk.qcow2,"), "{}", ran.out);
}

#[test]
fn a_pram_that_cannot_be_used_stops_before_the_disk_is_made() {
    let s = Sandbox::new();
    s.vm("q", &[M68K, "PRAM_FILE=\"notes\""]);
    s.file("home/notes", "not a PRAM");
    s.run(&["run", "q"])
        .failed("vms/q/q.conf': PRAM_FILE")
        .says("is not a PRAM file");
    // Known to `doctor` too, so before anything is downloaded.
    s.run(&["doctor"])
        .says("VM q: Config")
        .says("is not a PRAM file");
    assert!(!s.exists("home/vms/q/hdd.qcow2"));
    assert!(!s.exists("home/shared/shared-disk.img"));
}

/// No AUDIO_BACKEND: PulseAudio where there is one, else no sound, not a
/// QEMU that stops.
#[test]
fn linux_picks_sound_only_where_there_is_some() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    assert!(s.run(&["run", "p"]).ok().arg("none,id=audio0"));
    let alsa = |s: &Sandbox| {
        s.run_env(&[("QEMU_STUB_AUDIO", "alsa")], &["run", "p"])
            .ok()
    };
    // A card, and a QEMU that can play on it: each alone is not enough.
    for none in ["--- no soundcards ---\n", " 2 sound cards\n"] {
        s.file("cards", none);
        assert!(alsa(&s).arg("none,id=audio0"), "{none}");
    }
    s.file("cards", " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n");
    assert!(s.run(&["run", "p"]).ok().arg("none,id=audio0"));
    assert!(alsa(&s).arg("alsa,id=audio0"));
    s.stub("pactl", "#!/bin/sh\nexit 0\n");
    assert!(s.run(&["run", "p"]).ok().arg("pa,id=audio0"));
    // The Quadra's sound chip is always given somewhere to play.
    s.installed("q", &[M68K]);
    assert!(s.run(&["run", "q"]).ok().arg("pa,id=audio0"));
}

#[test]
fn a_quadra_boots_the_installer_it_has_just_downloaded() {
    let s = meanwhile_for(M68K, "");
    s.run(&["run", "t", "-y"])
        .ok()
        .says("to boot from CD-ROM");
}

#[test]
fn a_file_that_takes_the_pram_name_during_the_download_is_not_patched() {
    let s = meanwhile_for(M68K, "echo theirs > \"$hd.pram\"");
    let ran = s.run(&["run", "t", "-y"]).failed("is not a PRAM file");
    assert!(!ran.started());
    assert_eq!(s.read("home/vms/t/hdd.qcow2.pram"), b"theirs\n");
}

#[test]
fn folders_named_for_new_files_are_made() {
    let s = Sandbox::new();
    s.file("cd.iso", "cd");
    s.vm(
        "q",
        &[
            M68K,
            "HD_IMAGE=disks/new/hdd.qcow2",
            "PRAM_FILE=prams/new/q.pram",
        ],
    );
    s.run(&["run", "q", "--iso", "cd.iso"]).ok();
    assert!(s.exists("home/disks/new/hdd.qcow2"));
    assert!(s.exists("home/prams/new/q.pram"));
}

#[test]
fn an_audio_backend_this_qemu_has_is_the_one_used() {
    let s = Sandbox::new();
    s.installed("p", &[PPC, "AUDIO_BACKEND=\"coreaudio\""]);
    let ran = s.run(&["run", "p"]).ok();
    assert!(ran.arg("coreaudio,id=audio0"), "{}", ran.out);
}

/// Smoothing is asked of QEMU for this machine, and only where it would show.
#[test]
fn macos_smooth_zoom_is_asked_about_only_when_wanted() {
    let asked = |settings: &[&str]| {
        let s = Sandbox::macos();
        s.installed("p", settings);
        let real = String::from_utf8(s.read("bin/qemu-system-ppc")).unwrap();
        let note = format!(
            "#!/bin/sh\ncase \" $* \" in *\" -monitor \"*) ;; *zoom-interpolation*) echo \"$*\" >> '{}' ;; esac\n",
            s.text("probe.log")
        );
        s.stub("qemu-system-ppc", &real.replacen("#!/bin/sh\n", &note, 1));
        s.run(&["run", "p"]).ok();
        std::fs::read_to_string(s.path("probe.log")).unwrap_or_default()
    };
    assert_eq!(
        asked(&[PPC, "DISPLAY_SMOOTH=\"true\""]),
        "-M mac99 -display cocoa,zoom-interpolation=on -bios /nonexistent\n"
    );
    assert_eq!(asked(&[PPC, "DISPLAY_SMOOTH=\"false\""]), "");
    assert_eq!(
        asked(&[PPC, "DISPLAY_SMOOTH=\"true\"", "DISPLAY_ZOOM=\"false\""]),
        ""
    );
}

#[test]
fn an_audio_backend_matters_only_where_there_is_a_sound_chip() {
    let s = Sandbox::new();
    s.installed("p", &[PPC, "AUDIO_BACKEND=\"alsa\""]);
    s.run(&["run", "p"]).failed("AUDIO_BACKEND=\"alsa\"");
    let ran = s
        .run_env(&[("QEMU_STUB_NO_RADEON", "1")], &["run", "p"])
        .ok();
    assert!(!ran.out.contains("audio"), "{}", ran.out);
}

/// Only the PowerMac forwards a port.
#[test]
fn a_quadra_takes_no_notice_of_ssh_port() {
    let s = Sandbox::new();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    s.installed("q", &[M68K, &format!("SSH_PORT=\"{port}\"")]);
    s.run(&["run", "q"]).ok();
}

#[test]
fn a_disk_with_anything_written_on_it_is_not_set_up_again() {
    let s = Sandbox::new();
    s.vm("t", &[PPC, "DEFAULT_INSTALLER=\"macos_x_tiger\""]);
    s.disk("home/vms/t/hdd.qcow2", "");
    s.stub(
        "qemu-img",
        "#!/bin/sh\n[ \"$1\" = create ] && { : > \"$4\"; exit 0; }\n\
         [ \"$1\" = map ] && echo '[{\"data\":false},{\"data\":true}]'\nexit 0\n",
    );
    s.run(&["run", "t"]).ok().never("First boot");
}

#[test]
fn a_socket_path_may_be_as_long_as_the_system_holds() {
    let s = Sandbox::new();
    for (name, long) in [("fits", 107), ("over", 108)] {
        let disk = format!("vms/{name}/{}", "d".repeat(long - "vms/xxxx/.sock".len()));
        s.vm(name, &[PPC, &format!("HD_IMAGE=\"{disk}\"")]);
        s.disk(&format!("home/{disk}"), "system");
    }
    s.run(&["run", "fits"]).ok();
    s.run(&["run", "over"]).failed("too long");
}

/// A config is found where the user stands, and $HOME in it is the user's.
#[test]
fn a_config_named_by_its_file_is_the_users() {
    let s = Sandbox::new();
    s.disk("user/disk", "system");
    s.file("mine", "ARCH=\"ppc\"\nHD_IMAGE=\"$HOME/disk\"\n");
    let ran = s.run(&["run", "mine"]).ok();
    assert!(ran.out.contains(&s.text("user/disk")), "{}", ran.out);
    for named in ["some/where", "there.conf"] {
        s.run(&["run", named])
            .failed(&format!("Config file not found ({})", s.text(named)));
    }
}

/// Two blank disks are offered to an installer: their sizes tell them apart.
#[test]
fn a_first_boot_says_which_disk_is_which() {
    let s = Sandbox::new();
    s.vm("t", &[PPC, "HD_SIZE=\"7G\""]);
    let mut shared = vec![0u8; 3 << 20];
    shared[1024..1026].copy_from_slice(b"BD");
    s.file("home/shared/shared-disk.img", shared);
    s.file("cd.iso", "cd");
    s.run(&["run", "t", "--iso", "cd.iso", "--boot-from-cd"])
        .ok()
        .says("the hard disk is the 7G one, the 3M one is the shared disk")
        .says("Do not install onto the shared disk")
        // The usual steps end with the way to the installed system.
        .says("Shut down, then start it from its hard disk with: ");
}

/// Before the window opens: how to get the mouse back, and where SSH is.
#[test]
fn what_to_know_is_said_before_the_window_opens() {
    let port = || {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        free.local_addr().unwrap().port()
    };
    let set = format!("SSH_PORT=\"{}\"", port());
    let s = Sandbox::new();
    s.installed("p", &[PPC, &set]);
    s.run(&["run", "p"])
        .ok()
        .says("Right-Ctrl + G")
        .says("SSH: ssh -p");
    s.installed("q", &[M68K, &set]);
    s.run(&["run", "q"]).ok().never("SSH: ssh");
    s.installed("n", &[PPC]);
    s.run(&["run", "n"]).ok().never("SSH: ssh").never("Radeon");
    let s = Sandbox::macos();
    s.installed("p", &[PPC]);
    s.run(&["run", "p"]).ok().never("Right-Ctrl");
}

/// The menu of disk images is left out only for a new VM with an installer of
/// its own.
#[test]
fn the_menus_offer_an_iso_unless_an_installer_is_about_to_be_used() {
    for (lines, installed) in [
        (&[PPC][..], false),
        (&[PPC, "DEFAULT_INSTALLER=\"macos_x_tiger\""], true),
    ] {
        let s = Sandbox::new();
        if installed {
            s.installed("a", lines);
        } else {
            s.vm("a", lines);
        }
        s.file("home/iso/x.iso", "cd");
        // VM a, the ISO, and on an installed disk: boot from the CD.
        let chosen = if installed { "1\n2\n2\n" } else { "1\n1\n" };
        let ran = s.typed(chosen, &[]).ok().never("First Run");
        assert!(ran.arg("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=1"));
    }
}

/// What qemu-img is asked for: a hard disk that QEMU can grow as it is used,
/// and a shared disk that the host's tools can read byte by byte.
#[test]
fn each_disk_is_made_in_its_own_format() {
    let s = Sandbox::new();
    s.vm("p", &["ARCH=ppc"]);
    let real = fs::read_to_string(s.path("bin/qemu-img")).unwrap();
    let note = format!("#!/bin/sh\necho \"$*\" >> '{}'\n", s.text("img.log"));
    s.stub("qemu-img", &real.replacen("#!/bin/sh\n", &note, 1));
    s.run_cd("p").ok();
    let log = String::from_utf8(s.read("img.log")).unwrap();
    let made: Vec<(&str, &str)> = log
        .lines()
        .filter_map(|l| l.strip_prefix("create -f "))
        .map(|l| {
            let format = l.split(' ').next().unwrap();
            (format, l.rsplit(' ').next().unwrap())
        })
        .collect();
    assert_eq!(made, [("qcow2", "10G"), ("raw", "512M")]);
}

/// An installer for the other processor cannot boot: refused before a disk is
/// made or anything is downloaded, by the start and by doctor alike.
#[test]
fn an_installer_for_the_other_processor_is_refused() {
    let s = Sandbox::new();
    s.vm(
        "t",
        &["ARCH=ppc", "DEFAULT_INSTALLER=\"apple_legacy_recovery\""],
    );
    s.run(&["run", "t", "-y"])
        .failed("is for m68k, not ppc")
        .says("--iso");
    assert!(!s.exists("home/vms/t/hdd.qcow2"));
    s.run(&["doctor"]).says("is for m68k, not ppc");
}

#[test]
fn every_kind_of_cd_image_is_listed_in_either_case() {
    let s = Sandbox::new();
    s.installed("t", &[PPC]);
    let images = ["a.cdr", "b.TOAST", "c.Iso", "d.dmg", "e.IMG", "f.dsk"];
    // Listed by name, whatever order the folder gives them in.
    let sorted = ["m.iso", "n.iso", "v.iso", "x.iso", "y.iso", "z.iso"];
    let others = ["g.zip", "notes", "folder.iso/inside"];
    for name in images.iter().chain(&others).chain(sorted.iter().rev()) {
        s.file(&format!("home/iso/{name}"), "x");
    }
    // Choose the VM, then end the input at the menu of CDs.
    let ran = s
        .typed("1\n", &["run"])
        .says("(.iso, .toast, .cdr, .dmg, .img, .dsk)");
    let said = format!("{}{}", ran.out, ran.err);
    for name in images {
        assert!(said.contains(&format!(") {name}\n")), "{name}: {said}");
    }
    assert!(!said.contains("g.zip") && !said.contains("notes"), "{said}");
    assert!(!said.contains("folder.iso"), "{said}");
    let at = sorted.map(|name| said.find(&format!(") {name}\n")).unwrap());
    assert!(at.is_sorted(), "{said}");
}

/// The command is pasted where the message was read, which may be anywhere.
#[test]
fn the_release_command_names_the_disk_from_any_folder() {
    let s = Sandbox::new();
    s.installed("t", &[PPC, "SHARED_DISK=\"vms/t/my disk.img\""]);
    s.file("home/vms/t/my disk.img", "x");
    let open = common::hold_open(&s.path("home/vms/t/my disk.img"));
    s.run(&["run", "t"]).ok().says(&format!(
        "shared release --disk '{}'",
        s.text("home/vms/t/my disk.img")
    ));
    drop(open);
}

/// Nothing is made for a window that could never open.
#[test]
fn a_qemu_or_a_computer_that_cannot_show_a_window_is_said_first() {
    let s = Sandbox::new();
    s.vm("v", &[PPC]);
    for (env, told) in [
        (("QEMU_STUB_DISPLAYS", "gtk"), "does not list sdl"),
        (("DISPLAY", ""), "no desktop session"),
    ] {
        s.run_env(&[env], &["run", "v"]).failed(told);
        s.run_env(&[env], &["doctor"]).says(told);
        assert!(!s.exists("home/vms/v/hdd.qcow2"), "{told}");
        assert!(!s.exists("home/shared/shared-disk.img"), "{told}");
    }
    s.disk("home/vms/v/hdd.qcow2", "system");
    for name in ["WAYLAND_DISPLAY", "SDL_VIDEODRIVER"] {
        s.run_env(&[("DISPLAY", ""), (name, "x")], &["run", "v"])
            .ok();
    }
    let mac = Sandbox::macos();
    mac.installed("v", &[PPC]);
    mac.run_env(&[("DISPLAY", "")], &["run", "v"]).ok();
    mac.run_env(&[("QEMU_STUB_DISPLAYS", "sdl")], &["run", "v"])
        .failed("does not list cocoa");
}

/// Characters that mean something in a QEMU option. The "=" broke the monitor,
/// whose path was QEMU's first, unnamed key.
#[test]
fn a_disk_path_with_equals_comma_and_space_reaches_qemu_whole() {
    let s = Sandbox::new();
    let disk = "HD_IMAGE=\"vms/v/a=b,c d.qcow2\"";
    s.vm("v", &[PPC, disk, "SHARED_DISK=\"sh=1,2 x/s.img\""]);
    let ran = s.run_cd("v").ok();
    for arg in [
        "unix:path=vms/v/a=b,,c d.qcow2.sock,server=on,wait=off",
        "file=vms/v/a=b,,c d.qcow2,format=qcow2,detect-zeroes=on,if=none,id=hd0",
        "file=sh=1,,2 x/s.img,format=raw,if=none,id=shared0",
    ] {
        assert!(ran.arg(arg), "{arg}: {}", ran.out);
    }
}

/// Refused before anything is made: QEMU would only say so afterwards.
#[test]
fn a_hard_disk_that_is_not_qcow2_is_refused_with_the_way_to_convert_it() {
    let s = Sandbox::new();
    s.vm("v", &[PPC, "HD_IMAGE=\"vms/v/old disk.img\""]);
    s.file("home/vms/v/old disk.img", "a raw disk");
    s.run(&["run", "v"])
        .failed("HD_IMAGE=\"vms/v/old disk.img\" is not a qcow2")
        .says("v.conf")
        .says("qemu-img convert -O qcow2")
        .says("old disk.img-copy.qcow2");
    assert_eq!(s.read("home/vms/v/old disk.img"), b"a raw disk");
    assert!(!s.exists("home/shared/shared-disk.img"));
    assert_eq!(s.names("home/vms/v"), ["old disk.img", "v.conf"]);
    s.run(&["doctor"]).says("is not a qcow2");
}

/// "Boot from hard disk" would start a Mac with nothing to boot.
#[test]
fn an_empty_disk_is_offered_only_cds() {
    let s = Sandbox::new();
    s.vm("a", &[PPC]);
    let ran = s
        .typed("1\n", &[])
        .failed("no CD to start from")
        .says("download");
    assert!(!ran.started());
    assert!(!ran.err.contains("Boot from hard disk"), "{}", ran.err);
    assert!(!s.exists("home/vms/a/hdd.qcow2"));
    s.file("home/iso/x.iso", "cd");
    let ran = s.typed("1\n1\n", &[]).ok().says("boots from the CD");
    assert!(ran.arg("ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=1"));
    assert!(!ran.err.contains("Boot from hard disk"), "{}", ran.err);
}

/// Making the disk would write wherever a link to nothing points, as to a drive
/// that is unplugged.
#[test]
fn a_shared_disk_linked_to_nothing_stops_the_start() {
    let s = Sandbox::new();
    s.vm("p", &[PPC, "SHARED_DISK=\"usb.img\""]);
    std::os::unix::fs::symlink(s.path("unplugged/disk.img"), s.path("home/usb.img")).unwrap();
    s.run(&["run", "p"])
        .failed("SHARED_DISK=\"usb.img\" is a link to something that is not there");
    assert_eq!(s.names("home/vms/p"), ["p.conf"]);
    assert!(!s.exists("unplugged"));
}

#[test]
fn nothing_is_made_of_a_home_that_is_not_set() {
    let s = Sandbox::new();
    for disk in ["$HOME/disk", "~/disk"] {
        s.file("mine", format!("ARCH=\"ppc\"\nHD_IMAGE={disk}\n"));
        let mut command = s.command(&["run", "mine"]);
        let out = command.env_remove("HOME").output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("HOME is not set"), "{disk}: {said}");
    }
    // An installed program's folder is ~/QemuMac: with no HOME there is none.
    let bin = s.path("opt/bin");
    fs::create_dir_all(&bin).unwrap();
    copy_program(env!("CARGO_BIN_EXE_qemumac"), bin.join("qemumac"));
    let out = std::process::Command::new(bin.join("qemumac"))
        .arg("list")
        .env_clear()
        .current_dir(&bin)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("set QEMUMAC_HOME"), "{said}");
    assert_eq!(s.names("opt/bin"), ["qemumac"]);
}

#[test]
fn the_menus_say_where_to_start_and_what_may_be_left_out() {
    let s = Sandbox::new();
    s.vm("68k_quadra_800", &["ARCH=\"m68k\""]);
    s.vm("other", &[PPC]);
    let first = s.typed("", &["run"]);
    assert!(
        first.err.contains("68k_quadra_800 (start here)"),
        "{}",
        first.err
    );
    assert!(!first.err.contains("other (start here)"), "{}", first.err);
    s.vm("three", &[PPC, "DISPLAY_GPU=\"radeon9700\""]);
    let linux = s.typed("", &["run"]);
    assert!(linux.err.contains("three (needs macOS)"), "{}", linux.err);
    s.file("home/iso/a.iso", "cd");
    s.typed("2\n", &["run"])
        .says("Select an ISO file to start from")
        .never("(optional)");
    s.disk("home/vms/other/hdd.qcow2", "system");
    s.typed("2\n", &["run"])
        .says("Select an ISO file to attach (optional)");
}

#[test]
fn without_qemu_img_nothing_is_downloaded_for_the_start() {
    let s = meanwhile("echo asked > \"$HOME/asked\"");
    fs::remove_file(s.path("bin/qemu-img")).unwrap();
    s.run(&["run", "t", "-y"]).failed("Not installed: qemu-img");
    assert!(!s.exists("user/asked"));
}

/// A terminal sends Ctrl-C to qemu-img too; `kill` sends SIGTERM to QemuMac
/// alone, which must not sit until qemu-img is done.
#[test]
fn a_kill_while_the_disk_is_made_is_obeyed_at_once() {
    let s = Sandbox::new();
    s.vm("p", &["ARCH=\"ppc\""]);
    s.stub(
        "qemu-img",
        "#!/bin/sh\n[ \"$1\" = create ] && { echo half > \"$4\"; kill -TERM $PPID; exec sleep 20; }\n",
    );
    let began = std::time::Instant::now();
    let ran = s.run_cd("p");
    assert_eq!(ran.code, 143, "{}", ran.err);
    assert!(began.elapsed().as_secs() < 15, "{:?}", began.elapsed());
}

/// The PRAM file the program picks for itself is written to as well.
#[test]
fn a_shared_disk_where_the_pram_would_go_is_not_written_to() {
    for place in ["vms/q/pram.img", "vms/q/hdd.qcow2.pram"] {
        let s = Sandbox::new();
        s.installed("q", &[M68K, &format!("SHARED_DISK=\"{place}\"")]);
        s.file(&format!("home/{place}"), [7u8; 256]);
        s.run(&["run", "q"])
            .failed("PRAM_FILE and SHARED_DISK are the same file");
        assert_eq!(s.read(&format!("home/{place}")), [7u8; 256], "{place}");
    }
}

#[test]
fn a_ppc_vm_has_no_pram_to_be_refused() {
    let s = Sandbox::new();
    s.installed("p", &[PPC]);
    s.file("home/vms/p/pram.img", "not a PRAM file");
    s.run(&["run", "p"]).ok();
}
