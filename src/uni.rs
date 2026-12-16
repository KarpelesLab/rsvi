//! Unicode knowledge the editor needs, all of it from the `intl` crate:
//! case mapping, character classes, sentence boundaries, names, collation.

use intl::unicode as u;
use std::cmp::Ordering;

pub fn to_upper(c: char, out: &mut String) {
    out.extend(u::to_uppercase(c));
}

pub fn to_lower(c: char, out: &mut String) {
    out.extend(u::to_lowercase(c));
}

/// Swaps the case of `c` (`~`).
pub fn swap_case(c: char, out: &mut String) {
    if u::is_uppercase(c) || u::general_category(c) == u::GeneralCategory::TitlecaseLetter {
        to_lower(c, out);
    } else {
        to_upper(c, out);
    }
}

pub fn is_upper(c: char) -> bool {
    u::is_uppercase(c)
}

/// The key under which strings that differ only by case compare equal.
pub fn fold(s: &str) -> String {
    u::fold(s.chars()).collect()
}

/// Language-neutral dictionary order (the Unicode collation algorithm).
pub fn collate(a: &str, b: &str) -> Ordering {
    u::compare(a, b)
}

/// The Unicode name of `c`.
pub fn name(c: char) -> Option<String> {
    u::name(c)
}

pub fn is_space(c: char) -> bool {
    u::is_whitespace(c)
}

/// A character that can be part of a word: letters, digits, their marks,
/// and the underscore.
pub fn is_word(c: char) -> bool {
    c == '_' || u::is_alphabetic(c) || u::is_numeric(c) || u::is_mark(c)
}

/// The class of `c` for word motions: 0 for white space, 2 for
/// punctuation, and one class per kind of word character, so that `w`
/// stops where the script changes in text written without spaces.
pub fn word_class(c: char, big: bool) -> u8 {
    if is_space(c) {
        0
    } else if big {
        1
    } else if c.is_ascii() {
        if is_word(c) { 1 } else { 2 }
    } else if c == 'ー' {
        // The long vowel mark belongs with katakana.
        5
    } else if is_word(c) {
        match u::script(c) {
            u::Script::Han => 3,
            u::Script::Hiragana => 4,
            u::Script::Katakana => 5,
            u::Script::Hangul => 6,
            _ => 1,
        }
    } else if u::east_asian_width(c).is_wide() && u::is_symbol(c) {
        // Emoji and other pictographs.
        7
    } else {
        2
    }
}

/// The sentences of `text` as byte ranges, each starting at its first
/// non-blank character and running to the start of the next one.
pub fn sentences(text: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    for s in u::sentences(text) {
        let lead = s.len() - s.trim_start().len();
        if lead < s.len() {
            if let Some(last) = out.last_mut() {
                last.1 = at + lead;
            }
            out.push((at + lead, at + s.len()));
        }
        at += s.len();
    }
    if let Some(last) = out.last_mut() {
        last.1 = text.len();
    }
    out
}
