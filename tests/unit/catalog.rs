use super::*;
use crate::db::Kind;

/// A first use that stops part way leaves no folder, so the next one does it
/// all.
#[test]
fn a_folder_is_made_whole_or_not_at_all() {
    let root = std::env::temp_dir().join(format!("qemumac-catalog-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let folder = root.join("vms");
    let inside = |rest: &str| folder.join(rest).to_string_lossy().into_owned();
    let (a, under_a) = (inside("a"), inside("a/b"));
    // The second cannot be written: the first is in the way of its folder.
    let broken: [(&str, &[u8]); 2] = [(&a, b"1"), (&under_a, b"2")];
    assert!(new_folder(&folder, &broken).is_err());
    assert!(!folder.exists(), "half a folder");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0, "nothing left over");
    let whole: [(&str, &[u8]); 1] = [(&a, b"1")];
    // A file of that name is in the way, and is said.
    fs::write(&folder, b"mine").unwrap();
    assert!(new_folder(&folder, &whole).is_err());
    assert_eq!(fs::read(&folder).unwrap(), b"mine");
    fs::remove_file(&folder).unwrap();
    new_folder(&folder, &whole).unwrap();
    assert_eq!(fs::read(folder.join("a")).unwrap(), b"1");
    fs::remove_dir_all(root).unwrap();
}

/// What the shipped configs name is there to be downloaded.
#[test]
fn every_shipped_vm_loads_and_names_an_installer_that_exists() {
    let db = Database::load(crate::db::BUILT_IN, None).unwrap();
    for (name, bytes) in SHIPPED_VMS {
        let text = std::str::from_utf8(bytes).unwrap();
        let config = crate::config::load(name, text, "/home/u").unwrap();
        let key = config.default_installer;
        if !key.is_empty() {
            let item = db.find(&key, Kind::Cd);
            assert!(item.is_some(), "{name}: {key}");
            item.unwrap().checked().unwrap();
        }
    }
}
