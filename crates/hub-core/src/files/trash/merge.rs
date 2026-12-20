//! Moving an item onto a place on the same drive, merging a folder into a folder (decision 14,
//! detail 19): restoring from the trash, and moving within one drive (PRD38-S3).

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use crate::files::list::Kind;
use crate::files::manage::conflicts::{Answer, existing_kind};
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::names::keep_both;
use crate::files::manage::place::{
    EntryKind, PlaceError, Replacer, place_no_replace, walk_no_follow,
};

/// One part moved: a whole branch when it is moved at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeStep {
    pub rel: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Default)]
pub(crate) struct MergeSummary {
    /// Nothing is left at `src`.
    pub moved_all: bool,
    /// Where the top item went (a `Keep` gives it its new name); `None` when it was skipped or
    /// failed.
    pub top_dest: Option<PathBuf>,
    /// What was not moved and why, by the path under `src` (`""` for `src` itself), a name
    /// taken after the work started included (`SKIPPED_NEW_CONFLICT`).
    pub errors: Vec<(String, ItemError)>,
}

/// How many `name (n)` are tried when names keep being taken under the work.
const KEEP_BOTH_TRIES: usize = 10_000;

/// Moves `src` to `dest`. Where something is at `dest`: two folders merge, item by item; any
/// other meeting goes by `answers` (the conflicts found before the work, by the path under `src`,
/// `""` for `src` itself), and one not answered was made after the work started and is left
/// alone. Only renames, so both must be on one drive. `on_item` hears of each part moved and may
/// stop the work; the part being moved then is finished.
pub(crate) async fn merge_move(
    src: &Path,
    dest: &Path,
    answers: &HashMap<String, Answer>,
    replacer: &dyn Replacer,
    on_item: &mut (dyn FnMut(&MergeStep) -> ControlFlow<()> + Send),
) -> MergeSummary {
    let mut work = Work {
        answers,
        replacer,
        on_item,
        summary: MergeSummary::default(),
        stopped: false,
    };
    work.step(src.to_path_buf(), dest.to_path_buf(), String::new())
        .await;
    let mut summary = work.summary;
    let src = src.to_path_buf();
    summary.moved_all = blocking(move || fs::symlink_metadata(&src).is_err())
        .await
        .unwrap_or(false);
    summary
}

struct Work<'a> {
    answers: &'a HashMap<String, Answer>,
    replacer: &'a dyn Replacer,
    on_item: &'a mut (dyn FnMut(&MergeStep) -> ControlFlow<()> + Send),
    summary: MergeSummary,
    stopped: bool,
}

/// What became of one try to put an item at its place.
enum Placed {
    Moved {
        at: PathBuf,
        files: u64,
        bytes: u64,
    },
    /// A folder is there and this is a folder: these are its items, in name order.
    Merge(Vec<OsString>),
    Failed(ItemError),
}

impl Work<'_> {
    fn step(
        &mut self,
        s: PathBuf,
        t: PathBuf,
        rel: String,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.stopped {
                return;
            }
            let answer = self.answers.get(&rel).copied();
            match answer {
                Some(Answer::Skip) => return,
                Some(Answer::Replace) => match self.replacer.replace_out(&t).await {
                    Ok(()) => {}
                    // Gone already: the place is free all the same.
                    Err(e) if e.code == ItemCode::ItemGone => {}
                    Err(e) => {
                        self.summary.errors.push((rel, e));
                        return;
                    }
                },
                Some(Answer::Keep) | None => {}
            }
            let keep = answer == Some(Answer::Keep);
            let (from, to) = (s.clone(), t.clone());
            let placed = blocking(move || place(&from, &to, keep))
                .await
                .unwrap_or_else(Placed::Failed);
            match placed {
                Placed::Moved { at, files, bytes } => {
                    if rel.is_empty() {
                        self.summary.top_dest = Some(at);
                    }
                    let step = MergeStep { rel, files, bytes };
                    if (self.on_item)(&step).is_break() {
                        self.stopped = true;
                    }
                }
                Placed::Merge(children) => {
                    if rel.is_empty() {
                        self.summary.top_dest = Some(t.clone());
                    }
                    for name in children {
                        if self.stopped {
                            return;
                        }
                        let child_rel = if rel.is_empty() {
                            name.to_string_lossy().into_owned()
                        } else {
                            format!("{rel}/{}", name.to_string_lossy())
                        };
                        self.step(s.join(&name), t.join(&name), child_rel).await;
                    }
                    // Left behind when something in it stayed: not an error.
                    let _ = blocking(move || fs::remove_dir(&s)).await;
                }
                Placed::Failed(e) => self.summary.errors.push((rel, e)),
            }
        })
    }
}

/// Puts `s` at `t`: moved whole when nothing is there; with `keep`, at the next free
/// `name (n)` beside `t`.
fn place(s: &Path, t: &Path, keep: bool) -> Placed {
    let s_meta = match fs::symlink_metadata(s) {
        Ok(m) => m,
        Err(e) => return Placed::Failed(ItemError::from_io(&e)),
    };
    let s_dir = s_meta.is_dir();
    let mut target = t.to_path_buf();
    let mut taken_here: Vec<String> = Vec::new();
    if keep {
        target = next_free(t, s_dir, &taken_here);
    }
    match existing_kind(&target) {
        None => {}
        Some(Kind::Dir) if s_dir && !keep => {
            return match children(s) {
                Ok(names) => Placed::Merge(names),
                Err(e) => Placed::Failed(ItemError::from_io(&e)),
            };
        }
        Some(_) => return Placed::Failed(ItemError::skipped_new_conflict()),
    }
    let (files, bytes) = count(s);
    for _ in 0..KEEP_BOTH_TRIES {
        match place_no_replace(s, &target) {
            Ok(()) => {
                return Placed::Moved {
                    at: target,
                    files,
                    bytes,
                };
            }
            Err(PlaceError::Io(e)) => return Placed::Failed(ItemError::from_io(&e)),
            Err(PlaceError::Exists) if keep => {
                if let Some(n) = target.file_name() {
                    taken_here.push(n.to_string_lossy().into_owned());
                }
                target = next_free(t, s_dir, &taken_here);
            }
            Err(PlaceError::Exists) => return Placed::Failed(ItemError::skipped_new_conflict()),
        }
    }
    Placed::Failed(ItemError::new(
        ItemCode::Failed,
        "No free name was found for this item.",
    ))
}

/// The first `name (n)` beside `t` that nothing has and that is not in `taken`.
fn next_free(t: &Path, is_dir: bool, taken: &[String]) -> PathBuf {
    let (Some(parent), Some(name)) = (t.parent(), t.file_name()) else {
        return t.to_path_buf();
    };
    let name = name.to_string_lossy();
    let is_taken =
        |n: &str| taken.iter().any(|t| t == n) || existing_kind(&parent.join(n)).is_some();
    parent.join(keep_both(&name, is_dir, &is_taken))
}

fn children(dir: &Path) -> std::io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

/// The files (links and other non-folders included) under `s` and their bytes.
fn count(s: &Path) -> (u64, u64) {
    walk_no_follow(s)
        .filter_map(Result::ok)
        .filter(|e| e.kind != EntryKind::Dir)
        .fold((0, 0), |(n, b), e| (n + 1, b + e.len))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ItemError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ItemError::new(ItemCode::Failed, e.to_string()))
}
