//! What the user sends an agent, and the lines at its end that tie the pictures in it to the
//! message (PRD-51 I5). Every agent keeps the text of a message, but not all keep its pictures or
//! give them back, so what a conversation read again shows is worked out from those lines.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

pub const MAX_PICTURES: usize = 5;

/// The title of a conversation whose first message is only pictures.
pub const PICTURE_TITLE: &str = "Picture";

/// The endings a picture's id may have, with the media type of each.
const FORMATS: [(&str, &str); 4] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

/// The media type of the picture `id`; `None` when that is not a picture's id: the SHA-256 of
/// its content in lowercase hex, and one of the endings. An id that passes is safe in a path.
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

/// A message for an agent. An adapter sends the pictures first, then `text` when there is any.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prompt {
    /// As the agent gets it: with the lines of its pictures ([`with_pictures`]).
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

/// A picture as it is handed to an agent.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub media_type: &'static str,
    /// The content in base64. Shared: an adapter may keep the prompt until it can be sent.
    pub base64: Arc<str>,
}

/// Never the content.
impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture({}, {})", self.media_type, self.base64.len())
    }
}

/// How a picture's line starts; `]` ends it.
const OPEN: &str = "[Picture above, saved at: ";
/// The folder every picture is in.
const FOLDER: &str = "attachments";

/// What the user typed, then an empty line and a line for each of the pictures at `paths`.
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

/// What the user typed and the ids of the pictures, from a text of [`with_pictures`]. Only the
/// lines at the end count: one like them further up is the user's own.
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

/// The id of the picture `line` is of.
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

/// How the line of a file starts, which the web app puts at the end of what was typed (PRD-70); its
/// full path and a `]` follow. The core only reads these lines for titles and to tell messages an
/// agent read together apart.
const OPEN_FILE: &str = "[File: ";
const OPENS: [&str; 2] = [OPEN, OPEN_FILE];

/// Whether `line` is the line of a file, as the web app reads it.
fn is_file_line(line: &str) -> bool {
    line.strip_prefix(OPEN_FILE)
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(is_absolute)
}

pub fn starts_with_file(text: &str) -> bool {
    text.split('\n').next().is_some_and(is_file_line)
}

/// Whether the last line of `text` is of a file. The lines of pictures come after those of files:
/// [`split_pictures`] finds them.
pub fn ends_with_file(text: &str) -> bool {
    text.rsplit('\n').next().is_some_and(is_file_line)
}

/// Whether the line of a file may be somewhere in `text`: a cheap look before a dear one.
pub fn may_hold_file(text: &str) -> bool {
    text.contains(OPEN_FILE)
}

/// The title of a first message, without the lines of its files and pictures. An agent may have
/// put them on one line with the text, and may have cut the title in the middle of one. With no
/// text, what the first line is of names it: a file by its name, and one cut before the end of
/// its path gives an empty title, as the name is not known.
pub fn title_without_attachments(title: &str) -> String {
    let mut before = ' ';
    // Looking at all that follows is only for a `[` that may start a line, and not again for lines
    // already looked at: a title can be a long log full of them.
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

/// Whether `text` starts as a line does, or is the start of one cut off.
fn may_start_line(text: &str) -> bool {
    let uncut = without_cut_mark(text);
    OPENS
        .iter()
        .any(|open| text.starts_with(open) || open.starts_with(uncut))
}

/// What the first line of `text` is of, when `text` is lines of files and pictures with any white
/// space between them, the last one maybe cut; otherwise where the first that is none starts.
fn only_lines(text: &str) -> Result<&str, usize> {
    let mut rest = text;
    let mut first = None;
    loop {
        let Some((end, name)) = whole_line(rest) else {
            // After a whole line, what is cut can only be the next one.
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

/// Where the line `text` starts with ends, and what it is of.
fn whole_line(text: &str) -> Option<(usize, &str)> {
    let Some(rest) = text.strip_prefix(OPEN_FILE) else {
        // A folder may have a `]` in its name too.
        return text
            .match_indices(']')
            .map(|(at, _)| at + 1)
            .find(|end| id_of_line(&text[..*end]).is_some())
            .map(|end| (end, PICTURE_TITLE));
    };
    // So may a file: its line ends where nothing but another line follows.
    let path = path_part(rest);
    is_absolute(path).then_some(())?;
    let (at, _) = path.match_indices(']').find(|(at, _)| {
        let after = &rest[at + 1..];
        let next = after.trim_start();
        without_cut_mark(next).is_empty() || (next.len() < after.len() && may_start_line(next))
    })?;
    Some((OPEN_FILE.len() + at + 1, file_name(&path[..at])))
}

/// `text` up to where no path can go on: a new line, or the start of another file's line.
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

/// The last name in an absolute `path` of any machine: on Linux a name may have a `\` in it.
fn file_name(path: &str) -> &str {
    let is_separator = |c| c == '/' || (c == '\\' && !path.starts_with('/'));
    path.rsplit(is_separator)
        .find(|name| !name.is_empty())
        .unwrap_or(path)
}

/// `text` without the mark at its end that says it was cut, and the white space before that.
pub(super) fn without_cut_mark(text: &str) -> &str {
    text.strip_suffix('…')
        .or_else(|| text.strip_suffix("..."))
        .unwrap_or(text)
        .trim_end()
}

/// What `text` is of when it is the start of a line, cut off. `sure`: even when it is as short as
/// something the user may have typed.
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
        // A lone `[` may as well be the user's.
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
    // Text after a `]` makes it a line of the user's own; a `]` inside the path does not.
    (absolute && !path.contains("] ") && (marked || !path.ends_with(']'))).then_some(name)
}

#[cfg(test)]
mod tests;
