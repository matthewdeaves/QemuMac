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
fn a_word_after_two_dashes_is_not_an_option() {
    let Ok(Command::Shared(o)) = parse(&words("shared put -- --help")) else {
        panic!("shared");
    };
    assert_eq!(o.action, Action::Put("--help".into()));
    assert!(!o.replace);
}

#[test]
fn help_for_every_command() {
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
