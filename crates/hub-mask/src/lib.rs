#[cfg(test)]
mod tests;

pub const MESSAGE_CHARS: usize = 160;

/// Keeps secrets and terminal control sequences out of what is shown and logged.
pub fn mask(text: &str) -> String {
    mask_within(text, MESSAGE_CHARS)
}

pub fn mask_within(text: &str, most: usize) -> String {
    let plain = strip_controls(text);
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = redact_userinfo(&line);
    let line = line
        .split(' ')
        .map(|word| if is_email(word) { "[email]" } else { word })
        .collect::<Vec<_>>()
        .join(" ");
    let line = redact_tokens(&line);
    truncate(&line, most)
}

const ESC: char = '\u{1b}';
const BEL: char = '\u{7}';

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

fn truncate(line: &str, most: usize) -> String {
    if line.chars().count() <= most {
        return line.to_string();
    }
    let head: String = line.chars().take(most - 1).collect();
    format!("{}…", head.trim_end())
}
