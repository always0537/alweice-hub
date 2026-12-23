//! Reading a folder: every item in it, folders first, in natural order. `/api/dirs` and
//! `GET /api/files/list` share it.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::str::Chars;
use std::sync::Arc;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::manage::place::edited_name;
use super::manage::protect::{Lock, protected};
use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const LIST_PATH: &str = "/api/files/list";

/// How many items one page has when the request does not say.
const DEFAULT_LIMIT: u64 = 2000;
/// The most items one page has, whatever the request says.
const MAX_LIMIT: u64 = 5000;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Dir,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Entry {
    pub name: String,
    pub kind: Kind,
    pub hidden: bool,
}

#[derive(Debug)]
pub(crate) struct Listing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    /// Every item, sorted by [`order`].
    pub entries: Vec<Entry>,
    /// The folder's own modification time, in milliseconds.
    pub mtime: i64,
}

/// Opens the folder at `path`, already normalized, without reading what is in it.
pub(super) fn open_dir(path: &Path) -> Result<(fs::Metadata, fs::ReadDir), ListError> {
    let meta = fs::metadata(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => ListError::NotFound,
        _ => ListError::Unreadable,
    })?;
    if !meta.is_dir() {
        return Err(ListError::NotADir);
    }
    let read = fs::read_dir(path).map_err(|_| ListError::Unreadable)?;
    Ok((meta, read))
}

/// Lists the folder at `path`, already normalized. Only the part files of saves
/// ([`edited_name`]) are left out: they come and go with every save. Hiding and paging are the
/// caller's.
pub(crate) fn list_entries(path: &Path) -> Result<Listing, ListError> {
    let (meta, read) = open_dir(path)?;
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
        .filter(|e| e.kind == Kind::Dir || edited_name(&e.name).is_none())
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

/// One item as `GET /api/files/list` shows it: an [`Entry`] and what Hub keeps from changing.
/// `/api/dirs` shares [`Entry`] and does not show these.
#[derive(Serialize)]
struct Listed {
    name: String,
    kind: Kind,
    hidden: bool,
    lock: Option<Lock>,
    /// Folders only: whether nothing may be put in it. `lock: "hub"` cannot tell, since a
    /// folder above the data folder has it and takes new items.
    #[serde(skip_serializing_if = "Option::is_none")]
    inside: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct ListQuery {
    path: Option<String>,
    offset: Option<String>,
    limit: Option<String>,
}

/// `GET /api/files/list?path=<abs>&offset=<n>&limit=<n>`: one page of a folder's items, sorted
/// as a whole before it is cut, so pages read at the same `mtime` fit together.
pub(crate) async fn list(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Response {
    if let Err(e) = crate::auth::allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let Ok(Query(query)) = query else {
        return ApiError::bad_request("Bad query.").into_response();
    };
    let page = super::count_param(query.offset.as_deref(), 0).and_then(|offset| {
        let limit = super::count_param(query.limit.as_deref(), DEFAULT_LIMIT)?;
        Ok((offset, limit.min(MAX_LIMIT)))
    });
    let (offset, limit) = match page {
        Ok(page) => page,
        Err(e) => return e.into_response(),
    };
    let Some(home) = state.config.home.clone() else {
        return state
            .internal("list a folder", hub_platform::NO_HOME_MESSAGE)
            .into_response();
    };
    let path = match super::normalize_path(query.path.as_deref().unwrap_or(""), &home) {
        Ok(path) => path,
        Err(e) => return e.into_response(),
    };
    let protected = match protected(&state).await {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    // All of it touches the disk; checking the drive letter of a lost network share can take
    // seconds.
    let answer = tokio::task::spawn_blocking(move || {
        let listing = list_entries(&path)?;
        let total = listing.entries.len();
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(total);
        let end = start
            .saturating_add(usize::try_from(limit).unwrap_or(usize::MAX))
            .min(total);
        let page = &listing.entries[start..end];
        let names: Vec<&str> = page.iter().map(|e| e.name.as_str()).collect();
        let locks = protected.item_locks_in(&path, &names);
        let entries: Vec<Listed> = page
            .iter()
            .zip(locks)
            .map(|(e, lock)| Listed {
                name: e.name.clone(),
                kind: e.kind,
                hidden: e.hidden,
                lock,
                inside: (e.kind == Kind::Dir).then(|| protected.inside_lock(&path.join(&e.name))),
            })
            .collect();
        let inside = protected.inside_lock(&path).then_some("inside");
        let self_lock = protected.item_lock(&path);
        Ok::<_, ListError>((
            listing,
            total,
            entries,
            inside,
            self_lock,
            hub_platform::fs_roots(),
        ))
    })
    .await;
    let (listing, total, entries, inside, self_lock, roots) = match answer {
        Err(e) => return state.internal("list a folder", e).into_response(),
        Ok(Err(e)) => return e.into_api().into_response(),
        Ok(Ok(found)) => found,
    };
    Json(json!({
        "path": listing.path.to_string_lossy(),
        "parent": listing.parent.map(|p| p.to_string_lossy().into_owned()),
        "roots": roots
            .iter()
            .map(|r| r.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        "total": total,
        "offset": offset,
        "entries": entries,
        "mtime": listing.mtime,
        "lock": inside,
        "selfLock": self_lock,
    }))
    .into_response()
}
