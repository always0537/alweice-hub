use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use crate::list::Kind;
use crate::manage::conflicts::{Answer, existing_kind};
use crate::manage::errors::{ItemCode, ItemError};
use crate::manage::place::{
    EntryKind, PlaceError, Replacer, children, place_keeping_both, place_no_replace, walk_no_follow,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeStep {
    pub rel: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Default)]
pub(crate) struct MergeSummary {
    pub moved_all: bool,
    pub top_dest: Option<PathBuf>,
    pub renamed: Vec<(PathBuf, PathBuf)>,
    pub errors: Vec<(String, ItemError)>,
}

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

enum Placed {
    Moved { at: PathBuf, files: u64, bytes: u64 },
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
            let (placed, is_folder) = blocking(move || {
                // Asked before the move: a relative link may lead nowhere after it.
                let is_folder = keep && fs::metadata(&from).is_ok_and(|m| m.is_dir());
                (place(&from, &to, keep), is_folder)
            })
            .await
            .unwrap_or_else(|e| (Placed::Failed(e), false));
            match placed {
                Placed::Moved { at, files, bytes } => {
                    if rel.is_empty() {
                        self.summary.top_dest = Some(at);
                    } else if is_folder {
                        self.summary.renamed.push((s, at));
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
                    let _ = blocking(move || fs::remove_dir(&s)).await;
                }
                Placed::Failed(e) => self.summary.errors.push((rel, e)),
            }
        })
    }
}

fn place(s: &Path, t: &Path, keep: bool) -> Placed {
    let s_meta = match fs::symlink_metadata(s) {
        Ok(m) => m,
        Err(e) => return Placed::Failed(ItemError::from_io(&e)),
    };
    let s_dir = s_meta.is_dir();
    if keep {
        let (files, bytes) = count(s);
        return match place_keeping_both(s, t, s_dir) {
            Ok(at) => Placed::Moved { at, files, bytes },
            Err(e) => Placed::Failed(e),
        };
    }
    match existing_kind(t) {
        None => {}
        Some(Kind::Dir) if s_dir => {
            return match children(s) {
                Ok(mut names) => {
                    names.sort();
                    Placed::Merge(names)
                }
                Err(e) => Placed::Failed(ItemError::from_io(&e)),
            };
        }
        Some(_) => return Placed::Failed(ItemError::skipped_new_conflict()),
    }
    let (files, bytes) = count(s);
    match place_no_replace(s, t) {
        Ok(()) => Placed::Moved {
            at: t.to_path_buf(),
            files,
            bytes,
        },
        Err(PlaceError::Io(e)) => Placed::Failed(ItemError::from_io(&e)),
        Err(PlaceError::Exists) => Placed::Failed(ItemError::skipped_new_conflict()),
    }
}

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
