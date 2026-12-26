use super::*;

fn shipped() -> Database {
    Database::load(BUILT_IN, None).unwrap()
}

#[test]
fn every_shipped_item_can_be_downloaded_and_has_a_safe_place() {
    let items = shipped().items();
    assert!(items.len() > 10);
    let mut places = std::collections::BTreeSet::new();
    for item in items {
        item.checked().unwrap_or_else(|e| panic!("{e}"));
        assert!(
            !item.name.is_empty() && !item.category.is_empty(),
            "{}",
            item.key
        );
        assert!(
            item.url.starts_with("http") || item.url.starts_with("ftp"),
            "{}",
            item.key
        );
        assert!(
            item.md5.len() == 32 && item.md5.bytes().all(|b| b.is_ascii_hexdigit()),
            "{} has no checksum",
            item.key
        );
        assert!(
            places.insert(item.destination()),
            "{} shares a file",
            item.key
        );
        for arch in &item.architectures {
            assert!(Arch::parse(arch).is_some(), "{}", item.key);
        }
        if item.shared {
            crate::hfs::check_name(&item.filename).unwrap_or_else(|e| panic!("{e}"));
        }
    }
}

/// A field or a delivery that is misspelt is otherwise silently ignored.
#[test]
fn every_shipped_field_is_one_the_program_reads() {
    let all: serde_json::Value = serde_json::from_str(BUILT_IN).unwrap();
    let known = [
        "name",
        "category",
        "filename",
        "nice_filename",
        "url",
        "md5",
        "sha256",
        "delivery",
        "serial",
        "description",
        "architectures",
        "needs",
        "first_boot",
        "first_boot_note",
    ];
    for (key, item) in ["cds", "roms"]
        .iter()
        .flat_map(|t| all[t].as_object().unwrap())
    {
        for field in item.as_object().unwrap().keys() {
            assert!(known.contains(&field.as_str()), "{key}: {field}");
        }
        if let Some(delivery) = item.get("delivery") {
            assert_eq!(delivery, "shared", "{key}");
        }
    }
    let items = shipped().items();
    for key in ["warcraft2", "simcity2000", "stuffit_expander_55_img"] {
        let goes = items.iter().any(|i| i.key == key && i.shared);
        assert!(goes, "{key} goes to the shared disk");
    }
}

#[test]
fn installers_of_the_shipped_vms_exist() {
    let db = shipped();
    for key in [
        "apple_legacy_recovery",
        "macos922",
        "macos_x_tiger",
        "macos_x_leopard",
    ] {
        assert!(db.find(key, Kind::Cd).is_some(), "{key}");
    }
    assert_eq!(
        db.find("quadra800", Kind::Rom).unwrap().destination(),
        "roms/800.ROM"
    );
    assert!(db
        .installers(Arch::M68k)
        .iter()
        .all(|i| i.category == "Operating Systems"));
    assert!(!db.installers(Arch::Ppc).is_empty());
}

#[test]
fn the_users_list_is_merged_field_by_field() {
    let custom = r#"{"cds":{"macos_x_tiger":{"url":"file:///t.iso"},
        "mine":{"name":"Mine","url":"file:///m","filename":"m.iso","md5":null}}}"#;
    let db = Database::load(BUILT_IN, Some(custom)).unwrap();
    let tiger = db.find("macos_x_tiger", Kind::Cd).unwrap();
    assert_eq!(tiger.url, "file:///t.iso");
    assert_eq!(
        tiger.name,
        shipped().find("macos_x_tiger", Kind::Cd).unwrap().name
    );
    let mine = db.find_any("mine").unwrap();
    assert_eq!(
        (mine.category.as_str(), mine.md5.as_str()),
        ("Miscellaneous", "")
    );
    assert_eq!(mine.destination(), "iso/m.iso");
    assert!(db.categories().contains(&"Miscellaneous".to_string()));
}

#[test]
fn a_broken_custom_list_is_reported_with_a_way_out() {
    for bad in [
        "{\"cds\": {",
        "[]",
        "{\"cds\": {\"a\": \"b\"}}",
        "{\"roms\": []}",
    ] {
        let message = Database::load(BUILT_IN, Some(bad))
            .err()
            .expect(bad)
            .message;
        assert!(
            message.contains("iso/custom-software.json is not a usable"),
            "{message}"
        );
        assert!(message.contains("mv iso/custom-software.json"), "{message}");
    }
}

#[test]
fn entries_that_could_write_elsewhere_are_refused() {
    for (field, value) in [
        ("filename", ""),
        ("filename", ".."),
        ("filename", "../x"),
        ("nice_filename", "/etc/x"),
        ("url", ""),
    ] {
        let mut entry = serde_json::json!({"url": "file:///a", "filename": "a"});
        entry[field] = value.into();
        let custom = serde_json::json!({"cds": {"x": entry}}).to_string();
        let item = Database::load("{}", Some(&custom))
            .unwrap()
            .find_any("x")
            .unwrap();
        assert!(item.checked().is_err(), "{field}={value}");
    }
}

/// The Quadra's ROM goes where QEMU is told to look for it.
#[test]
fn where_each_kind_of_file_is_kept() {
    let db = shipped();
    let rom = db.find("quadra800", Kind::Rom).unwrap();
    assert_eq!(rom.destination(), crate::qemu::M68K_ROM);
    // Whatever the user's list calls the file it comes from.
    let custom = r#"{"roms":{"other":{"filename":"o.rom","name":7},
        "quadra800":{"filename":"dump.bin"}}}"#;
    let db = Database::load(BUILT_IN, Some(custom)).unwrap();
    let other = db.find("other", Kind::Rom).unwrap();
    assert_eq!(other.destination(), "roms/o.rom");
    assert_eq!(other.name, "7");
    let rom = db.find("quadra800", Kind::Rom).unwrap();
    assert_eq!(rom.destination(), crate::qemu::M68K_ROM);
}

#[test]
fn a_category_holds_its_own_in_order_of_name() {
    let db = shipped();
    let games = db.in_category("Games");
    assert!(!games.is_empty());
    assert!(games.iter().all(|i| i.category == "Games"));
    assert!(games.windows(2).all(|w| w[0].name <= w[1].name));
}

/// MD5 alone does not hold against somebody on the way, and over http or ftp
/// nothing else does.
#[test]
fn what_is_fetched_in_the_clear_is_held_to_a_sha256() {
    let mut clear = 0;
    for item in shipped().items() {
        if item.url.starts_with("https:") {
            continue;
        }
        clear += 1;
        assert!(
            item.sha256.len() == 64 && item.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "{} has no sha256",
            item.key
        );
    }
    assert!(clear > 0);
}

/// A list written before there was a sha256 says `url` and `md5` for a file of
/// its own, which the shipped sha256 knows nothing about.
#[test]
fn another_address_or_md5_takes_the_shipped_sha256_with_it() {
    for mine in [r#""url":"file:///x""#, r#""md5":null"#, r#""md5":"0""#] {
        let custom = format!(r#"{{"cds":{{"myst":{{{mine}}}}}}}"#);
        let db = Database::load(BUILT_IN, Some(&custom)).unwrap();
        let items = db.items();
        let myst = items.iter().find(|i| i.key == "myst").unwrap();
        assert_eq!(myst.sha256, "", "{mine}");
    }
    let db = Database::load(BUILT_IN, Some(r#"{"cds":{"myst":{"name":"Mine"}}}"#)).unwrap();
    assert!(db
        .items()
        .iter()
        .any(|i| i.name == "Mine" && !i.sha256.is_empty()));
}
