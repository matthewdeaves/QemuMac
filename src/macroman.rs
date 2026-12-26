//! Mac OS Roman, the encoding of names on a Mac OS Standard disk. Pure.

use crate::fail::Result;

/// The characters of the bytes 0x80 to 0xFF, sixteen to a line.
const HIGH: &str = "ÄÅÇÉÑÖÜáàâäãåçéè\
    êëíìîïñóòôöõúùûü\
    †°¢£§•¶ß®©™´¨≠ÆØ\
    ∞±≤≥¥µ∂∑∏π∫ªºΩæø\
    ¿¡¬√ƒ≈∆«»…\u{a0}ÀÃÕŒœ\
    –—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ\
    ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\
    \u{f8ff}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

/// A combining mark, the letters it goes on and what each then is.
const MARKS: [(char, &str, &str); 7] = [
    ('\u{300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    ('\u{301}', "AEIOUaeiou", "ÁÉÍÓÚáéíóú"),
    ('\u{302}', "AEIOUaeiou", "ÂÊÎÔÛâêîôû"),
    ('\u{303}', "ANOano", "ÃÑÕãñõ"),
    ('\u{308}', "AEIOUYaeiouy", "ÄËÏÖÜŸäëïöüÿ"),
    ('\u{30a}', "Aa", "Åå"),
    ('\u{327}', "Cc", "Çç"),
];

/// A letter and its accent as one character. macOS hands out file names with
/// the two apart, and Mac OS Roman has only the joined form.
pub fn composed(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let joined = MARKS
            .iter()
            .find(|m| m.0 == c)
            .and_then(|(_, plain, with)| {
                let at = plain.find(out.chars().last()?)?;
                with.chars().nth(at)
            });
        if let Some(joined) = joined {
            out.pop();
            out.push(joined);
        } else {
            out.push(c);
        }
    }
    out
}

/// The name as the disk holds it. A name it cannot hold is refused, never
/// written as other characters.
pub fn encode(name: &str) -> Result<Vec<u8>> {
    composed(name)
        .chars()
        .map(|c| {
            if c.is_ascii() {
                return Ok(c as u8);
            }
            match HIGH.chars().position(|h| h == c) {
                Some(at) => Ok(0x80 + at as u8),
                None => Err(crate::fail::Fail::new(format!(
                    "'{name}' has a character Mac OS Standard (HFS) cannot hold ({c}). Rename it, then run this again."
                ))),
            }
        })
        .collect()
}

/// What a tool printed about such a disk, as text.
pub fn decode(bytes: &[u8]) -> String {
    let high: Vec<char> = HIGH.chars().collect();
    bytes
        .iter()
        .map(|&b| match b {
            0..=0x7f => char::from(b),
            _ => high[usize::from(b - 0x80)],
        })
        .collect()
}

#[cfg(test)]
#[path = "../tests/unit/macroman.rs"]
mod tests;
