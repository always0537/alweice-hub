//! Renaming a session in the Hub (PRD-30): the name is normalized and checked here.

use unicode_segmentation::UnicodeSegmentation;

/// The longest name, in graphemes (what the user sees as one character).
#[cfg_attr(not(test), expect(dead_code, reason = "used by the rename route"))]
pub(crate) const MAX_GRAPHEMES: usize = 200;

/// A name as the Hub keeps it: every line break (`\r\n` counts as one) and every other control
/// character becomes one space, then white space is trimmed from both ends.
#[cfg_attr(not(test), expect(dead_code, reason = "used by the rename route"))]
pub(crate) fn normalize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
        }
        // U+2028 and U+2029 are line breaks without being control characters.
        if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// How many graphemes `name` has.
#[cfg_attr(not(test), expect(dead_code, reason = "used by the rename route"))]
pub(crate) fn graphemes(name: &str) -> usize {
    name.graphemes(true).count()
}

#[cfg(test)]
pub(super) mod tests;
