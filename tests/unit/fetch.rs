use super::*;

#[test]
fn a_zip_is_known_by_the_name_in_its_address() {
    for url in [
        "a.zip",
        "a.ZIP",
        "http://x/a.zip?dl=1",
        "http://x/a.zip#top",
    ] {
        assert!(is_zip(url), "{url}");
    }
    for url in ["a.iso", "http://x/a.iso?from=b.zip", "zip"] {
        assert!(!is_zip(url), "{url}");
    }
}
