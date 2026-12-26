use super::*;

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(String::from).collect()
}

fn refused(line: &str) -> String {
    parse(&words(line)).err().expect(line).message
}

#[test]
fn run_options() {
    let Ok(Command::Run(o)) = parse(&words("run a --iso=x.iso --boot-from-cd -y")) else {
        panic!("run");
    };
    assert_eq!(o.vm.as_deref(), Some("a"));
    assert_eq!(o.iso.as_deref(), Some("x.iso"));
    assert!(o.boot_cd && o.yes);
    let Ok(Command::Run(o)) = parse(&words("run -c b -i y")) else {
        panic!("run");
    };
    assert_eq!((o.vm.as_deref(), o.iso.as_deref()), (Some("b"), Some("y")));
    assert!(matches!(parse(&[]), Ok(Command::Run(_))));
}

#[test]
fn what_is_not_understood_is_refused() {
    for line in [
        "nonsense",
        "--nonsense",
        "run --nonsense",
        "run a b",
        "run a --config b",
        "run --iso",
        "run --iso=",
        "run --boot-from-cd=1",
        "run -i=x",
        "new",
        "list disks",
        "shared",
        "shared put",
        "shared mount release",
        "install extra",
        "install --method brew",
        "install --location here",
        "doctor --fix",
        "download a b",
    ] {
        assert!(!refused(line).is_empty(), "{line}");
    }
}

#[test]
fn yes_alone_is_the_menus_that_do_not_ask() {
    for line in ["-y", "--yes"] {
        let Ok(Command::Run(o)) = parse(&words(line)) else {
            panic!("{line}");
        };
        assert!(o.yes && o.vm.is_none(), "{line}");
    }
    assert!(refused("-y x").contains("Unknown option: -y"));
    assert!(refused("--nonsense").contains("Unknown option"));
}

#[test]
fn a_word_after_two_dashes_is_not_an_option() {
    let Ok(Command::Shared(o)) = parse(&words("shared put -- --help")) else {
        panic!("shared");
    };
    assert_eq!(o.action, Action::Put(vec!["--help".into()]));
    assert!(!o.replace);
}

#[test]
fn help_for_every_command() {
    let Err(refused) = parse(&words("help bogus")) else {
        panic!("help bogus was accepted");
    };
    assert_eq!(refused.to_string(), "Unknown command: bogus (see --help)");
    for line in ["help", "help help", "help --help"] {
        assert!(
            matches!(parse(&words(line)), Ok(Command::Help(_))),
            "{line}"
        );
    }
    for command in [
        "run", "new", "list", "download", "shared", "install", "doctor",
    ] {
        for line in [format!("{command} --help"), format!("help {command}")] {
            let Ok(Command::Help(text)) = parse(&words(&line)) else {
                panic!("{line}");
            };
            assert!(
                text.starts_with(&format!("Usage: qemumac {command}")),
                "{line}: {text}"
            );
        }
    }
}

/// Descriptions line up, and one very long option goes above its own.
#[test]
fn options_are_listed_in_a_column() {
    let a = format!("--{}", "a".repeat(18));
    let b = format!("--{}", "b".repeat(20));
    let (a, b): (&str, &str) = (a.leak(), b.leak());
    let listed = option_lines(&[
        opt("", a, "<v>", "first"),
        opt("", b, "<v>", "second"),
        opt("-c", "--cc", "", "see\nthis"),
    ]);
    let under = " ".repeat(32);
    let expected = format!(
        "      {:<26}first\n      {b} <v>\n{under}second\n  -c, {:<26}see\n{under}this\n",
        format!("{a} <v>"),
        "--cc "
    );
    assert_eq!(listed, expected);
}
