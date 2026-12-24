//! What the user sends an agent, and the lines at its end that tie the pictures in it to the
//! message (PRD-51 I5). Every agent keeps the text of a message, but not all keep its pictures or
//! give them back, so what a conversation read again shows is worked out from those lines.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// The most pictures one message may have.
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

/// A title an agent made of a first message, without the lines of its pictures. The agent may
/// have put them on one line with the text, and may have cut the title in the middle of one.
pub fn title_without_pictures(title: &str) -> String {
    let mut before = ' ';
    // Looking at all that follows is only for a `[` that may start a line: a title can be a long
    // log full of them.
    let uncut = without_cut_mark(title);
    let may_start = |at: usize| title[at..].starts_with(OPEN) || OPEN.starts_with(&uncut[at..]);
    for (at, c) in title.char_indices() {
        if c == '[' && before.is_whitespace() && may_start(at) && is_only_pictures(&title[at..]) {
            let typed = title[..at].trim_end();
            return if typed.is_empty() {
                PICTURE_TITLE.to_string()
            } else {
                typed.to_string()
            };
        }
        before = c;
    }
    title.to_string()
}

/// Whether `rest` is lines of pictures with any white space between them, the last one maybe
/// cut.
fn is_only_pictures(mut rest: &str) -> bool {
    // After a whole line, what is cut can only be the next one.
    let mut sure = false;
    loop {
        // A folder may have a `]` in its name too.
        let whole = rest
            .match_indices(']')
            .map(|(at, _)| at + 1)
            .find(|end| id_of_line(&rest[..*end]).is_some());
        let Some(end) = whole else {
            return is_cut_picture(rest, sure);
        };
        rest = rest[end..].trim_start();
        if rest.is_empty() {
            return true;
        }
        sure = true;
    }
}

/// `text` without the mark at its end that says it was cut, and the white space before that.
fn without_cut_mark(text: &str) -> &str {
    text.strip_suffix('…')
        .or_else(|| text.strip_suffix("..."))
        .unwrap_or(text)
        .trim_end()
}

/// Whether `text` is the start of a picture's line, cut off. `sure`: even when it is as short as
/// something the user may have typed.
fn is_cut_picture(text: &str, sure: bool) -> bool {
    let start = without_cut_mark(text);
    let marked = text.ends_with('…') || text.ends_with("...");
    if OPEN.starts_with(start) {
        // A lone `[` may as well be the user's.
        return sure || marked || start.len() > 1;
    }
    let Some(path) = start.strip_prefix(OPEN) else {
        return false;
    };
    let mut chars = path.chars();
    let absolute = match chars.next() {
        Some('/' | '\\') => true,
        Some(drive) => drive.is_ascii_alphabetic() && matches!(chars.next(), None | Some(':')),
        None => false,
    };
    // Text after a `]` makes it a line of the user's own; a `]` inside the path does not.
    absolute && !path.contains("] ") && (marked || !path.ends_with(']'))
}

#[cfg(test)]
mod tests;
