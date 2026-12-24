use super::*;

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
    new_folder(&folder, &whole).unwrap();
    assert_eq!(fs::read(folder.join("a")).unwrap(), b"1");
    fs::remove_dir_all(root).unwrap();
}
