use super::*;
use crate::config::load;

struct Case {
    conf: &'static str,
    macos: bool,
    smooth: bool,
    screamer: bool,
    shared: bool,
    cd: Option<&'static str>,
    boot_cd: bool,
}

const PPC: &str = "ARCH=ppc\nHD_IMAGE=vms/p/hdd.qcow2\n";
const M68K: &str = "ARCH=m68k\nHD_IMAGE=vms/q/hdd.qcow2\nPRAM_FILE=vms/q/pram.img\n";

fn case(conf: &'static str) -> Case {
    Case {
        conf,
        macos: false,
        smooth: true,
        screamer: false,
        shared: true,
        cd: None,
        boot_cd: false,
    }
}

fn line(c: Case) -> Vec<String> {
    let config = load("c", c.conf, "/h").unwrap();
    command(&Start {
        config: &config,
        facts: Facts {
            macos: c.macos,
            smooth: c.smooth,
            audio: "pa",
            screamer: c.screamer,
        },
        binary: "qemu",
        monitor_socket: "vms/p/monitor.sock",
        shared_disk: c.shared.then_some("shared/s,d.img"),
        cd: c.cd,
        boot_cd: c.boot_cd,
    })
}

fn has(args: &[String], option: &str, value: &str) -> bool {
    args.windows(2).any(|w| w[0] == option && w[1] == value)
}

#[test]
fn quadra() {
    let args = line(case(M68K));
    assert!(has(&args, "-M", "q800,audiodev=audio0"));
    assert!(has(&args, "-cpu", "m68040"));
    assert!(has(&args, "-bios", "roms/800.ROM"));
    assert!(has(&args, "-g", "1152x870x8"));
    assert!(has(&args, "-audiodev", "pa,id=audio0"));
    assert!(has(
        &args,
        "-nic",
        "user,model=dp83932,mac=08:00:07:12:34:56"
    ));
    assert!(has(
        &args,
        "-drive",
        "file=vms/q/pram.img,format=raw,if=mtd"
    ));
    assert!(has(&args, "-device", "scsi-hd,scsi-id=6,drive=hd0"));
    assert!(has(&args, "-device", "scsi-hd,scsi-id=4,drive=shared0"));
    assert!(has(
        &args,
        "-drive",
        "file=shared/s,,d.img,format=raw,if=none,id=shared0"
    ));
    assert!(has(
        &args,
        "-monitor",
        "unix:vms/p/monitor.sock,server,nowait"
    ));
    assert!(!args.iter().any(|a| a.contains("cd0") || a.contains("ide-")));
}

#[test]
fn quadra_with_cd_and_without_shared_disk() {
    let args = line(Case {
        cd: Some("iso/a,b.iso"),
        shared: false,
        ..case(M68K)
    });
    assert!(has(&args, "-device", "scsi-cd,scsi-id=3,drive=cd0"));
    assert!(args
        .iter()
        .any(|a| a.starts_with("file=iso/a,,b.iso,") && a.contains("media=cdrom")));
    assert!(!args.iter().any(|a| a.contains("shared0")));
}

#[test]
fn powermac() {
    let args = line(case(PPC));
    assert!(has(&args, "-M", "mac99,via=pmu"));
    assert!(has(&args, "-cpu", "7400_v2.9"));
    assert!(has(&args, "-vga", "std"));
    assert!(has(&args, "-g", "1024x768x32"));
    assert!(has(&args, "-netdev", "user,id=net0"));
    assert!(has(&args, "-device", "sungem,netdev=net0"));
    assert!(has(&args, "-device", "usb-kbd,bus=ohci.0"));
    assert!(has(
        &args,
        "-device",
        "ide-hd,bus=ide.0,unit=0,drive=hd0,bootindex=1"
    ));
    assert!(has(
        &args,
        "-device",
        "ide-hd,bus=ide.1,unit=0,drive=shared0"
    ));
    assert!(!args
        .iter()
        .any(|a| a.contains("audiodev") || a.contains("800.ROM") || a.contains("scsi")));
}

#[test]
fn powermac_options() {
    const CONF: &str = "ARCH=ppc\nHD_IMAGE=h\nSSH_PORT=2222\nMAC_ADDRESS=08:00:07:aa:bb:cc\n";
    let args = line(Case {
        cd: Some("x.iso"),
        boot_cd: true,
        screamer: true,
        ..case(CONF)
    });
    assert!(has(
        &args,
        "-netdev",
        "user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22"
    ));
    assert!(has(
        &args,
        "-device",
        "sungem,netdev=net0,mac=08:00:07:aa:bb:cc"
    ));
    assert!(has(
        &args,
        "-device",
        "ide-hd,bus=ide.0,unit=0,drive=hd0,bootindex=2"
    ));
    assert!(has(
        &args,
        "-device",
        "ide-cd,bus=ide.0,unit=1,drive=cd0,bootindex=1"
    ));
    assert!(has(&args, "-audiodev", "pa,id=audio0"));
    assert!(has(&args, "-global", "screamer.audiodev=audio0"));
}

#[test]
fn a_cd_is_read_on_threads_with_the_host_cache() {
    for conf in [M68K, PPC] {
        let args = line(Case {
            cd: Some("x.iso"),
            ..case(conf)
        });
        let cd = args.iter().find(|a| a.starts_with("file=x.iso,")).unwrap();
        for option in [
            "format=raw",
            "cache=writeback",
            "aio=threads",
            "media=cdrom",
        ] {
            assert!(cd.split(',').any(|o| o == option), "{option}: {cd}");
        }
    }
}

#[test]
fn radeon() {
    let args = line(case("ARCH=ppc\nHD_IMAGE=h\nDISPLAY_GPU=radeon9700\n"));
    assert!(has(&args, "-L", "roms/radeon"));
    assert!(has(&args, "-vga", "none"));
    assert!(has(
        &args,
        "-device",
        "ati-radeon-9700,addr=0e.0,vgamem_mb=128,romfile="
    ));
    assert!(has(&args, "-global", "uni-north-pci.agp-capable=on"));
    let boot = args
        .iter()
        .find(|a| a.starts_with("boot-command="))
        .unwrap();
    assert!(boot.contains("h# 8000000 encode-int") && boot.ends_with("init-program go"));
    let card = args
        .iter()
        .position(|a| a.starts_with("ati-radeon"))
        .unwrap();
    let nic = args.iter().position(|a| a.starts_with("sungem")).unwrap();
    assert!(card < nic, "the card comes first, so none takes its slot");
}

#[test]
fn display() {
    let shown = |c: Case| {
        let args = line(c);
        args[args.iter().position(|a| a == "-display").unwrap() + 1].clone()
    };
    assert_eq!(shown(case(PPC)), "sdl,grab-mod=rctrl");
    assert_eq!(
        shown(case("ARCH=ppc\nHD_IMAGE=h\nDISPLAY_FULLSCREEN=true\n")),
        "sdl,grab-mod=rctrl,full-screen=on"
    );
    let mac = |conf, smooth| {
        shown(Case {
            macos: true,
            smooth,
            ..case(conf)
        })
    };
    assert_eq!(mac(PPC, true), "cocoa,zoom-to-fit=on");
    const ALL: &str = "ARCH=ppc\nHD_IMAGE=h\nDISPLAY_SMOOTH=true\nDISPLAY_FULLSCREEN=true\nKEYBOARD_SWAP_OPT_CMD=true\n";
    assert_eq!(
        mac(ALL, true),
        "cocoa,swap-opt-cmd=on,zoom-to-fit=on,zoom-interpolation=on,full-screen=on"
    );
    assert_eq!(
        mac(ALL, false),
        "cocoa,swap-opt-cmd=on,zoom-to-fit=on,full-screen=on"
    );
    assert_eq!(
        mac(
            "ARCH=ppc\nHD_IMAGE=h\nDISPLAY_ZOOM=false\nDISPLAY_SMOOTH=true\n",
            true
        ),
        "cocoa"
    );
}

#[test]
fn what_probes_say() {
    assert_eq!(
        version_of("QEMU emulator version 8.2.2 (Debian)\nx").unwrap(),
        "8.2.2"
    );
    assert_eq!(version_of("garbage"), None);
    assert_eq!(version_of("QEMU emulator version x"), None);
    for (v, ok) in [
        ("8.2", true),
        ("10.1.0", true),
        ("11.0.3", true),
        ("8.1.9", false),
        ("7.2", false),
    ] {
        assert_eq!(version_supported(v), ok, "{v}");
    }
    let help = "Available audio drivers:\nnone\npa\n";
    assert!(has_audiodev(help, "pa") && !has_audiodev(help, "alsa"));
    assert!(
        has_audiodev("unknown option", "alsa"),
        "a QEMU that will not say is not refused"
    );
    assert!(has_radeon("name \"ati-radeon-9700\", bus PCI"));
    assert!(!has_radeon("name \"VGA\""));
    assert!(has_screamer("  audiodev=<str>"));
    assert!(!has_screamer("'screamer' is not a valid device model name"));
}
