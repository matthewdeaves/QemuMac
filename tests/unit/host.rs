use super::*;

/// A wrong answer here would look for, and write, VMs and disks in a folder
/// that is not the user's QemuMac folder.
#[test]
fn the_folder_follows_from_where_the_binary_is() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let user = Path::new("/home/someone");
    let home = |exe: PathBuf| home_of(&exe, user);
    // A build in a checkout, with or without a target triple.
    assert_eq!(home(root.join("target/release/qemumac")), root);
    assert_eq!(
        home(root.join("target/x86_64-unknown-linux-gnu/release/qemumac")),
        root
    );
    // An installed binary.
    assert_eq!(
        home("/home/someone/.local/bin/qemumac".into()),
        user.join("QemuMac")
    );
    assert_eq!(home("/usr/local/bin/qemumac".into()), user.join("QemuMac"));
    // A downloaded file, run where it is.
    assert_eq!(
        home("/home/someone/Macs/qemumac".into()),
        Path::new("/home/someone/Macs")
    );
    // A folder that only happens to be called target is no checkout.
    assert_eq!(
        home("/home/someone/target/release/qemumac".into()),
        Path::new("/home/someone/target/release")
    );
    // The checkout's own folder, and a folder too deep below target.
    assert_eq!(home(root.join("qemumac")), root);
    assert_eq!(
        home(root.join("target/a/b/c/qemumac")),
        root.join("target/a/b/c")
    );
}
