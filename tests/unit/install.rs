use super::*;

const ALWAYS: [&str; 6] = [
    "--prefix=/p",
    "--target-list=m68k-softmmu,ppc-softmmu",
    "--disable-docs",
    "--disable-guest-agent",
    "--enable-slirp",
    "--disable-nettle",
];

fn expected(more: &[&str]) -> Vec<String> {
    ALWAYS.iter().chain(more).map(ToString::to_string).collect()
}

/// The whole line: a target or a flag that is lost gives a QEMU that cannot
/// run a VM, after a build of half an hour.
#[test]
fn the_configure_line_with_every_library_and_with_none() {
    let none = |_: &[&str]| false;
    let all = |_: &[&str]| true;
    let features = [
        "--enable-sdl",
        "--enable-sdl-image",
        "--enable-gtk",
        "--enable-curses",
        "--enable-gnutls",
        "--enable-png",
        "--enable-libusb",
        "--enable-usb-redir",
        "--enable-libssh",
    ];
    assert_eq!(
        configure_args("/p", false, &none),
        expected(&["--audio-drv-list=alsa"])
    );
    assert_eq!(
        configure_args("/p", true, &none),
        expected(&["--enable-cocoa", "--audio-drv-list=coreaudio"])
    );
    let linux = [&features[..], &["--audio-drv-list=alsa,pa,pipewire"]].concat();
    assert_eq!(configure_args("/p", false, &all), expected(&linux));
    let macos = [
        &["--enable-cocoa"][..],
        &features,
        &["--audio-drv-list=coreaudio"],
    ]
    .concat();
    assert_eq!(configure_args("/p", true, &all), expected(&macos));
}

/// What configure is told to have must have been installed first, and nothing
/// is installed for what it is told to leave out.
#[test]
fn the_packages_are_those_of_the_configure_line() {
    let has = |list: &str, package: &str| words(list).any(|w| w == package);
    assert!(has(APT_BUILD, "libslirp-dev") && has(APT_BUILD, "libasound2-dev"));
    assert!(has(MAC_BUILD, "libslirp"));
    assert_eq!(
        optional_packages(true),
        "sdl2 sdl2_image gnutls libpng libusb libssh"
    );
    assert_eq!(
        optional_packages(false),
        "libsdl2-dev libsdl2-image-dev libgtk-3-dev libncurses-dev libgnutls28-dev libpng-dev \
         libusb-1.0-0-dev libusbredirhost-dev libusbredirparser-dev libssh-dev libpulse-dev \
         libpipewire-0.3-dev"
    );
}
