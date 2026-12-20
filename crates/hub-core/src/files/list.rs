//! Reading a folder: every item in it, folders first, in natural order. `/api/dirs` and
//! `GET /api/files/list` share it.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::str::Chars;

use axum::http::StatusCode;

use crate::error::ApiError;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ListError {
    NotAbsolute,
    NotFound,
    NotADir,
    Unreadable,
}

impl ListError {
    pub(crate) fn into_api(self) -> ApiError {
        match self {
            ListError::NotAbsolute => ApiError::new(
                StatusCode::BAD_REQUEST,
                "DIR_NOT_ABSOLUTE",
                "Enter a full path, such as C:\\Users\\you or ~/projects.",
            ),
            ListError::NotFound => ApiError::new(
                StatusCode::NOT_FOUND,
                "DIR_NOT_FOUND",
                "That folder does not exist.",
            ),
            ListError::NotADir => ApiError::new(
                StatusCode::BAD_REQUEST,
                "NOT_A_DIR",
                "That is not a folder.",
            ),
            ListError::Unreadable => ApiError::new(
                StatusCode::BAD_REQUEST,
                "DIR_UNREADABLE",
                "Cannot open that folder.",
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dir,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
// `hidden` is read by `GET /api/files/list`, added next.
#[allow(dead_code)]
pub(crate) struct Entry {
    pub name: String,
    pub kind: Kind,
    pub hidden: bool,
}

#[derive(Debug)]
// `mtime` is read by `GET /api/files/list`, added next.
#[allow(dead_code)]
pub(crate) struct Listing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    /// Every item, sorted by [`order`].
    pub entries: Vec<Entry>,
    /// The folder's own modification time, in milliseconds.
    pub mtime: i64,
}

/// Lists the folder at `path`, already normalized. Nothing is left out or cut off: hiding and
/// paging are the caller's.
pub(crate) fn list_entries(path: &Path) -> Result<Listing, ListError> {
    let meta = fs::metadata(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => ListError::NotFound,
        _ => ListError::Unreadable,
    })?;
    if !meta.is_dir() {
        return Err(ListError::NotADir);
    }
    let read = fs::read_dir(path).map_err(|_| ListError::Unreadable)?;
    let mut entries: Vec<Entry> = read
        .filter_map(Result::ok)
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // The kind follows a link (a link to a folder opens as one; a broken link is a
            // file), while the hidden mark is the link's own.
            let kind = if fs::metadata(e.path()).is_ok_and(|m| m.is_dir()) {
                Kind::Dir
            } else {
                Kind::File
            };
            let hidden = name.starts_with('.')
                || e.metadata()
                    .is_ok_and(|m| hub_platform::has_hidden_attribute(&m));
            Entry { name, kind, hidden }
        })
        .collect();
    entries.sort_by(order);
    Ok(Listing {
        path: path.to_path_buf(),
        parent: path.parent().map(Path::to_path_buf),
        entries,
        mtime: super::millis(meta.modified()),
    })
}

/// Folders first, then [`natural`] by name.
pub(crate) fn order(a: &Entry, b: &Entry) -> Ordering {
    let rank = |e: &Entry| if e.kind == Kind::Dir { 0 } else { 1 };
    rank(a)
        .cmp(&rank(b))
        .then_with(|| natural(&a.name, &b.name))
}

/// Names compared as people read them: case does not count, and a run of digits counts as the
/// number it spells (`file2` before `file10`). Names that are still equal (`file01` and
/// `file1`, `A` and `a`) fall back to the plain comparison so the order never changes between
/// two listings.
pub(crate) fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let ord = match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                compare_numbers(&digits(&mut x), &digits(&mut y))
            }
            (Some(c), Some(d)) => {
                x.next();
                y.next();
                c.to_lowercase().cmp(d.to_lowercase())
            }
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
}

fn digits(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut run = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_digit) {
        run.push(c);
    }
    run
}

/// Two runs of ASCII digits by value. Compared as text, not parsed: a run may be longer than
/// any integer type holds.
fn compare_numbers(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}
