use super::*;

#[test]
fn every_byte_has_its_own_character_and_comes_back() {
    let all: Vec<u8> = (0..=255).collect();
    let text = decode(&all);
    assert_eq!(text.chars().count(), 256);
    assert_eq!(encode(&text).unwrap(), all);
}

#[test]
fn accented_names_as_the_mac_writes_them() {
    assert_eq!(encode("Café").unwrap(), b"Caf\x8e");
    assert_eq!(
        encode("ÄÅÇÉÑÖÜ").unwrap(),
        [0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86]
    );
    assert_eq!(encode("™ƒ•π€").unwrap(), [0xaa, 0xc4, 0xa5, 0xb9, 0xdb]);
    // As macOS gives it: the letter and the accent apart.
    assert_eq!(encode("Cafe\u{301} a\u{30a}").unwrap(), b"Caf\x8e \x8c");
}

#[test]
fn a_name_the_disk_cannot_hold_is_refused() {
    for name in ["日本", "smile 🙂", "x\u{301}"] {
        let message = encode(name).unwrap_err().message;
        assert!(message.contains("cannot hold"), "{message}");
    }
}
