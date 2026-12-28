//! Text safe to show and log ([`mask`]), and the checks it is made of that others share.

#[cfg(test)]
mod tests;

/// The most characters an error message has ([`mask`] cuts longer ones).
pub const MESSAGE_CHARS: usize = 160;

/// `text` made safe and short enough to show and log: terminal control sequences and control
/// characters removed, whitespace runs made one space, the user part of a URL and e-mail
/// addresses and long token-like strings replaced, cut to [`MESSAGE_CHARS`] characters with
/// `…`. Empty when nothing is left.
///
/// Written by hand without a regex crate: one function is not worth a crate.
pub fn mask(text: &str) -> String {
    let plain = strip_controls(text);
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = redact_userinfo(&line);
    let line = line
        .split(' ')
        .map(|word| if is_email(word) { "[email]" } else { word })
        .collect::<Vec<_>>()
        .join(" ");
    let line = redact_tokens(&line);
    truncate(&line)
}

const ESC: char = '\u{1b}';
const BEL: char = '\u{7}';

/// Step 1 of [`mask`]: ANSI escape sequences (CSI, OSC, DCS/SOS/PM/APC, two-character ones,
/// and an unfinished one at the end) and then control characters other than `\t`, `\n`, `\r`.
pub fn strip_controls(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != ESC {
            if !is_dropped_control(c) {
                out.push(c);
            }
            i += 1;
            continue;
        }
        let Some(&next) = chars.get(i + 1) else {
            break;
        };
        i = match next {
            '[' => {
                let mut j = i + 2;
                while j < chars.len() && ('\u{30}'..='\u{3f}').contains(&chars[j]) {
                    j += 1;
                }
                while j < chars.len() && ('\u{20}'..='\u{2f}').contains(&chars[j]) {
                    j += 1;
                }
                if j < chars.len() && ('\u{40}'..='\u{7e}').contains(&chars[j]) {
                    j + 1
                } else if j >= chars.len() {
                    chars.len()
                } else {
                    // Not a CSI after all: only the escape goes, the rest stays.
                    i + 1
                }
            }
            ']' => {
                let mut j = i + 2;
                while j < chars.len() && chars[j] != BEL && chars[j] != ESC {
                    j += 1;
                }
                if j < chars.len() && chars[j] == BEL {
                    j + 1
                } else {
                    j
                }
            }
            'P' | 'X' | '^' | '_' => {
                let mut j = i + 2;
                while j < chars.len() && chars[j] != ESC {
                    j += 1;
                }
                j
            }
            '\u{40}'..='\u{5a}' | '\\' => i + 2,
            // Any other escape: the escape character goes, what follows stays.
            _ => i + 1,
        };
    }
    out
}

pub fn is_dropped_control(c: char) -> bool {
    (c <= '\u{1f}' && !matches!(c, '\t' | '\n' | '\r')) || ('\u{7f}'..='\u{9f}').contains(&c)
}

fn is_scheme_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')
}

/// Step 3 of [`mask`]: `<scheme>://<userinfo>@` becomes `<scheme>://[redacted]@`.
fn redact_userinfo(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i..].starts_with(&[':', '/', '/']) {
            let mut start = i;
            while start > 0 && is_scheme_char(chars[start - 1]) {
                start -= 1;
            }
            let has_scheme = start < i && chars[start].is_ascii_alphabetic();
            let mut end = i + 3;
            while end < chars.len() && !matches!(chars[end], '/' | '@' | '?' | '#' | ' ') {
                end += 1;
            }
            if has_scheme && end > i + 3 && chars.get(end) == Some(&'@') {
                out.push_str("://[redacted]@");
                i = end + 1;
                continue;
            }
            out.push_str("://");
            i += 3;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Step 4 of [`mask`]: one `@` with something on both sides, and a `.` inside the part after
/// it (not its first or last character).
pub fn is_email(word: &str) -> bool {
    let mut parts = word.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let domain: Vec<char> = domain.chars().collect();
    !local.is_empty() && domain.len() > 2 && domain[1..domain.len() - 1].contains(&'.')
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

/// Step 5 of [`mask`]: 32 or more `[A-Za-z0-9_-]` in a row become `[redacted]`.
fn redact_tokens(line: &str) -> String {
    const LONG: usize = 32;
    let mut out = String::with_capacity(line.len());
    let mut run = String::new();
    for c in line.chars().chain(std::iter::once(' ')) {
        if is_token_char(c) {
            run.push(c);
            continue;
        }
        if run.len() >= LONG {
            out.push_str("[redacted]");
        } else {
            out.push_str(&run);
        }
        run.clear();
        out.push(c);
    }
    out.pop();
    out
}

/// Step 6 of [`mask`]: longer than [`MESSAGE_CHARS`] characters becomes the first ones, without
/// trailing whitespace, and `…`.
fn truncate(line: &str) -> String {
    if line.chars().count() <= MESSAGE_CHARS {
        return line.to_string();
    }
    let head: String = line.chars().take(MESSAGE_CHARS - 1).collect();
    format!("{}…", head.trim_end())
}
