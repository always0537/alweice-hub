use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

pub const MAX_PICTURES: usize = 5;

pub const PICTURE_TITLE: &str = "Picture";

const FORMATS: [(&str, &str); 4] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

pub fn picture_media_type(id: &str) -> Option<&'static str> {
    let (hash, ending) = id.split_once('.')?;
    let is_hash = hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    FORMATS
        .iter()
        .find(|(format, _)| is_hash && *format == ending)
        .map(|(_, media_type)| *media_type)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prompt {
    pub text: String,
    pub pictures: Vec<Picture>,
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Prompt {
        Prompt {
            text: text.to_string(),
            pictures: Vec::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub media_type: &'static str,
    pub base64: Arc<str>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({}, {})", self.media_type, self.base64.len())
    }
}

/// Agents' own records hold these lines, so older ones must still be recognized.
const OPEN: &str = "[Picture above, saved at: ";
const FOLDER: &str = "attachments";

pub fn with_pictures(typed: &str, paths: &[PathBuf]) -> String {
    let mut text = typed.to_string();
    for (n, path) in paths.iter().enumerate() {
        if n == 0 && !typed.is_empty() {
            text.push('\n');
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("{OPEN}{}]", path.display()));
    }
    text
}

pub fn split_pictures(text: &str) -> (&str, Vec<String>) {
    let mut typed = text;
    let mut ids = Vec::new();
    while ids.len() < MAX_PICTURES {
        let (before, line) = typed.rsplit_once('\n').unwrap_or(("", typed));
        let Some(id) = id_of_line(line) else {
            break;
        };
        ids.push(id.to_string());
        typed = before;
    }
    if !ids.is_empty() {
        typed = typed.strip_suffix('\n').unwrap_or(typed);
        ids.reverse();
    }
    (typed, ids)
}

fn id_of_line(line: &str) -> Option<&str> {
    let path = line.strip_prefix(OPEN)?.strip_suffix(']')?;
    let mut parts = path.rsplit(['/', '\\']);
    let id = parts.next().filter(|id| picture_media_type(id).is_some())?;
    (parts.next() == Some(FOLDER)).then_some(id)
}

pub fn starts_with_picture(text: &str) -> bool {
    text.split('\n')
        .next()
        .is_some_and(|line| id_of_line(line).is_some())
}

/// The web app writes these lines, and agents' own records hold them.
const OPEN_FILE: &str = "[File: ";
const OPENS: [&str; 2] = [OPEN, OPEN_FILE];

fn is_file_line(line: &str) -> bool {
    line.strip_prefix(OPEN_FILE)
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(is_absolute)
}

pub fn starts_with_file(text: &str) -> bool {
    text.split('\n').next().is_some_and(is_file_line)
}

pub fn ends_with_file(text: &str) -> bool {
    text.rsplit('\n').next().is_some_and(is_file_line)
}

pub fn may_hold_file(text: &str) -> bool {
    text.contains(OPEN_FILE)
}

/// An agent may have put the lines on one line, and cut the title anywhere.
pub fn title_without_attachments(title: &str) -> String {
    let mut before = ' ';
    let mut looked_at = 0;
    for (at, c) in title.char_indices() {
        if c == '[' && before.is_whitespace() && at >= looked_at && may_start_line(&title[at..]) {
            match only_lines(&title[at..]) {
                Ok(name) => {
                    let typed = title[..at].trim_end();
                    return if typed.is_empty() { name } else { typed }.to_string();
                }
                Err(end) => looked_at = at + end,
            }
        }
        before = c;
    }
    title.to_string()
}

fn may_start_line(text: &str) -> bool {
    let uncut = without_cut_mark(text);
    OPENS
        .iter()
        .any(|open| text.starts_with(open) || open.starts_with(uncut))
}

fn only_lines(text: &str) -> Result<&str, usize> {
    let mut rest = text;
    let mut first = None;
    loop {
        let Some((end, name)) = whole_line(rest) else {
            let cut = cut_line(rest, first.is_some());
            return cut
                .map(|name| first.unwrap_or(name))
                .ok_or(text.len() - rest.len());
        };
        let first = *first.get_or_insert(name);
        rest = rest[end..].trim_start();
        if rest.is_empty() {
            return Ok(first);
        }
    }
}

fn whole_line(text: &str) -> Option<(usize, &str)> {
    let Some(rest) = text.strip_prefix(OPEN_FILE) else {
        // A folder may have a `]` in its name too.
        return text
            .match_indices(']')
            .map(|(at, _)| at + 1)
            .find(|end| id_of_line(&text[..*end]).is_some())
            .map(|end| (end, PICTURE_TITLE));
    };
    let path = path_part(rest);
    is_absolute(path).then_some(())?;
    let (at, _) = path.match_indices(']').find(|(at, _)| {
        let after = &rest[at + 1..];
        let next = after.trim_start();
        without_cut_mark(next).is_empty() || (next.len() < after.len() && may_start_line(next))
    })?;
    Some((OPEN_FILE.len() + at + 1, file_name(&path[..at])))
}

fn path_part(text: &str) -> &str {
    let part = text.split(OPEN_FILE).next().unwrap_or(text);
    part.split('\n').next().unwrap_or(part)
}

fn is_absolute(path: &str) -> bool {
    match path.as_bytes() {
        [b'/', ..] | [b'\\', b'\\', ..] => true,
        [drive, b':', b'/' | b'\\', ..] => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

/// On Linux a name may have a `\` in it.
fn file_name(path: &str) -> &str {
    let is_separator = |c| c == '/' || (c == '\\' && !path.starts_with('/'));
    path.rsplit(is_separator)
        .find(|name| !name.is_empty())
        .unwrap_or(path)
}

pub(super) fn without_cut_mark(text: &str) -> &str {
    text.strip_suffix('…')
        .or_else(|| text.strip_suffix("..."))
        .unwrap_or(text)
        .trim_end()
}

fn cut_line(text: &str, sure: bool) -> Option<&'static str> {
    let start = without_cut_mark(text);
    let marked = text.ends_with('…') || text.ends_with("...");
    let is_picture = start.starts_with(OPEN) || OPEN.starts_with(start);
    let (open, name) = if is_picture {
        (OPEN, PICTURE_TITLE)
    } else {
        (OPEN_FILE, "")
    };
    if open.starts_with(start) {
        return (sure || marked || start.len() > 1).then_some(name);
    }
    let path = start.strip_prefix(open)?;
    if open == OPEN_FILE && path_part(path).len() < path.len() {
        return None;
    }
    let mut chars = path.chars();
    let absolute = match chars.next() {
        Some('/' | '\\') => true,
        Some(drive) => drive.is_ascii_alphabetic() && matches!(chars.next(), None | Some(':')),
        None => false,
    };
    (absolute && !path.contains("] ") && (marked || !path.ends_with(']'))).then_some(name)
}

#[cfg(test)]
mod tests;
