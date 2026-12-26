//! Messages, menus and questions. Messages go to stderr.

use crate::fail::{Fail, Result};
use crate::proc::check_interrupt;
use std::io::Write;

fn coloured() -> bool {
    // SAFETY: isatty only reads the descriptor number.
    let both = unsafe { libc::isatty(1) == 1 && libc::isatty(2) == 1 };
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    // NO_COLOR: https://no-color.org
    both && set("TERM") && !set("NO_COLOR")
}

pub fn stdin_is_terminal() -> bool {
    // SAFETY: as above.
    unsafe { libc::isatty(0) == 1 }
}

fn paint(code: &str, text: &str) -> String {
    if coloured() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn line(text: &str) {
    // A closed stderr is not a reason to stop.
    let _ = writeln!(std::io::stderr(), "{text}");
}

pub fn info(message: &str) {
    line(&paint("33", &format!("Info: {message}")));
}

pub fn success(message: &str) {
    line(&paint("32", &format!("Success: {message}")));
}

pub fn error(message: &str) {
    line(&paint("31", &format!("Error: {message}")));
}

pub fn header(title: &str) {
    line(&format!("\n{}", paint("34", &format!("--- {title} ---"))));
}

pub fn plain(message: &str) {
    line(message);
}

/// A word as it has to be typed, for the commands that are printed.
pub fn shell_word(word: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_./-".contains(c);
    if !word.is_empty() && word.chars().all(safe) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// This program, as the user typed it.
pub fn me() -> String {
    let typed = std::env::args_os().next();
    shell_word(&typed.map_or("qemumac".into(), |a| a.to_string_lossy().into_owned()))
}

/// A line from standard input; None at its end, or once Ctrl-C was noted. Read
/// a byte at a time, so that a signal is seen while the question stands.
fn read_line() -> Option<String> {
    let mut answer = Vec::new();
    loop {
        check_interrupt().ok()?;
        let mut input = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one descriptor, and it lives on this stack.
        if unsafe { libc::poll(&raw mut input, 1, 100) } <= 0 {
            continue;
        }
        let mut byte = 0u8;
        // SAFETY: reading at most one byte into one.
        match unsafe { libc::read(0, std::ptr::from_mut(&mut byte).cast(), 1) } {
            1 if byte == b'\n' => break,
            1 => answer.push(byte),
            0 if !answer.is_empty() => break,
            _ => return None,
        }
    }
    let answer = String::from_utf8_lossy(&answer);
    Some(answer.trim_end_matches('\r').to_string())
}

pub enum Choice {
    Item(usize),
    Back,
}

fn show_menu(items: &[String], back_at: Option<usize>, quit_at: usize) {
    for (i, item) in items.iter().enumerate() {
        line(&format!("{}) {item}", i + 1));
    }
    if let Some(n) = back_at {
        line(&format!("{n}) Back"));
    }
    line(&format!("{quit_at}) Quit"));
}

/// A numbered menu. "Quit" leaves with status 0 and end of input with 1.
/// Without a terminal there is none: `instead` says what to pass.
pub fn menu(prompt: &str, items: &[String], back: bool, instead: &str) -> Result<Choice> {
    if !stdin_is_terminal() {
        return Err(Fail::new(format!(
            "There is no terminal to choose at: {instead}."
        )));
    }
    let back_at = items.len() + 1;
    let quit_at = back_at + usize::from(back);
    let show = || show_menu(items, back.then_some(back_at), quit_at);
    show();
    loop {
        let _ = write!(std::io::stderr(), "{} ", paint("33", prompt));
        let Some(answer) = read_line() else {
            check_interrupt()?;
            info("Exiting");
            return Err(Fail::quiet(1));
        };
        match answer.trim().parse::<usize>() {
            _ if answer.trim().is_empty() => show(),
            Ok(n) if n >= 1 && n <= items.len() => return Ok(Choice::Item(n - 1)),
            Ok(n) if back && n == back_at => return Ok(Choice::Back),
            Ok(n) if n == quit_at => {
                info("Exiting");
                return Err(Fail::quiet(0));
            }
            _ => error("Invalid selection"),
        }
    }
}

/// Free text with a default. The end of input (Control-D) is not an answer.
pub fn ask_text(prompt: &str, default: &str) -> Result<String> {
    let _ = write!(std::io::stderr(), "\n{} [{default}]: ", paint("33", prompt));
    let Some(answer) = read_line() else {
        check_interrupt()?;
        info("Exiting");
        return Err(Fail::quiet(1));
    };
    // Arrow keys and pasted line ends leave control characters behind.
    let answer = answer.replace(char::is_control, "");
    Ok(if answer.is_empty() {
        default.to_string()
    } else {
        answer
    })
}

/// Ask before something big. `--yes` answers. Without a terminal the default
/// applies.
pub fn confirm(prompt: &str, default: bool, assume_yes: bool) -> bool {
    if assume_yes {
        return true;
    }
    if !stdin_is_terminal() {
        return default;
    }
    let hint = if default { "[Y/n]" } else { "[y/N]" };
    let _ = write!(std::io::stderr(), "{prompt} {hint} ");
    match read_line() {
        None => false,
        Some(a) if a.is_empty() => default,
        Some(a) => matches!(a.to_ascii_lowercase().as_str(), "y" | "yes"),
    }
}

/// Stop unless the user agrees.
pub fn require_yes(prompt: &str, default: bool, assume_yes: bool, refused: &str) -> Result<()> {
    let agreed = confirm(prompt, default, assume_yes);
    check_interrupt()?;
    if agreed {
        Ok(())
    } else {
        Err(Fail::new(refused))
    }
}
