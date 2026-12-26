use super::*;

/// A file that fills the disk to the last byte is let through.
#[test]
fn a_file_that_just_fits_is_not_refused() {
    require_room("f", 10, Some(10), None).unwrap();
    require_room("f", 11, Some(10), None).unwrap_err();
}

#[test]
fn the_octal_of_the_mount_table_is_read_back() {
    assert_eq!(unescape(r"a\040b\011c\012d\134e"), "a b\tc\nd\\e");
}
