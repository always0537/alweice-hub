//! Changing the files of a project that say which plugins are on there. They belong to whoever
//! wrote the project: only the Hub's own settings in them are touched, a file that makes no sense
//! is left alone, and one that somebody else changes at the same moment is read again.

use std::fs;
use std::io::{self, ErrorKind, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};

use hub_platform::{ReplacePaths, Replaced, patiently};

use crate::plugins::ProjectProblem;

mod json;
mod single;
mod tables;
#[cfg(test)]
mod tests;

pub use json::{change_names, member_flag, names, set_members, set_strings};
pub use single::SingleFile;
pub use tables::{set_table_strings, set_tables};

/// The most read of a file.
const MAX_FILE: u64 = 1024 * 1024;

/// How often a file that changes meanwhile is read again.
const TRIES: usize = 3;

/// What the names of the files and folders start with that are only there while something is
/// changed.
const TMP: &str = ".alweice-hub-";

/// What those names start with that can be the only whole copy of what the user had, after a write
/// that failed halfway. The Hub never deletes one it finds.
const OLD: &str = ".alweice-hub-old-";

/// The folder beside the Hub's work folder, which is emptied at every start, for such copies.
const FAR_COPIES: &str = "old-project-files";

/// What is to become of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edited {
    Same,
    To(String),
    /// Nothing is left in it.
    Gone,
}

/// What became of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Same,
    /// It has new content; `true` when it was not there before.
    Written(bool),
    Gone,
}

/// The folder of a project. Nothing else knows the whole path of what is in it.
pub struct Project<'a> {
    root: &'a Path,
    /// Outside the project, for a copy of a file whose own folder takes none.
    work: &'a Path,
}

impl<'a> Project<'a> {
    pub fn new(root: &'a Path, work: &'a Path) -> Project<'a> {
        Project { root, work }
    }

    /// The path of `rel`, which is `/`-separated. Whoever wrote the project can have made a link of
    /// any part of it, to a place that is none of the project's: that is an error, so nothing is
    /// read, written or deleted there. Ask it anew right before each step, never keep it.
    fn at(&self, rel: &str) -> Result<PathBuf, ProjectProblem> {
        let mut path = self.root.to_path_buf();
        let mut parts = rel.split('/').filter(|part| !part.is_empty()).peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            match fs::symlink_metadata(&path) {
                // On Windows a junction too.
                Ok(meta) if meta.is_symlink() => return Err(ProjectProblem::Link),
                Ok(meta) if parts.peek().is_some() && !meta.is_dir() => {
                    return Err(ProjectProblem::Unreadable);
                }
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(failed("look at", rel, &e)),
            }
        }
        Ok(path)
    }

    /// The bytes of the file `rel`; `None` when nothing is there.
    fn bytes(&self, rel: &str) -> Result<Option<Vec<u8>>, ProjectProblem> {
        let path = self.at(rel)?;
        match fs::symlink_metadata(&path) {
            // Before opening it: opening a FIFO waits for a writer.
            Ok(meta) if !meta.is_file() || meta.len() > MAX_FILE => {
                return Err(ProjectProblem::Unreadable);
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed("read", rel, &e)),
        }
        let mut bytes = Vec::new();
        let read = fs::File::open(&path)
            .and_then(|file| file.take(MAX_FILE + 1).read_to_end(&mut bytes))
            .map_err(|e| failed("read", rel, &e))?;
        match read as u64 > MAX_FILE {
            true => Err(ProjectProblem::Unreadable),
            false => Ok(Some(bytes)),
        }
    }

    /// The text of the file `rel`; `None` when nothing is there.
    pub fn read(&self, rel: &str) -> Result<Option<String>, ProjectProblem> {
        let text = self.bytes(rel)?.map(String::from_utf8).transpose();
        text.map_err(|_| ProjectProblem::Unreadable)
    }

    /// Whether there is a folder at `rel`, without a link on the way or in its place.
    pub fn has_folder(&self, rel: &str) -> bool {
        self.at(rel).is_ok_and(|path| path.is_dir())
    }

    /// Makes of the file `rel` what `edit` says, which gets its text and is asked again when
    /// somebody else changes the file meanwhile.
    pub fn change(
        &self,
        rel: &str,
        edit: &dyn Fn(Option<&str>) -> Result<Edited, ProjectProblem>,
    ) -> Result<Changed, ProjectProblem> {
        for _ in 0..TRIES {
            let text = self.read(rel)?;
            let edited = edit(text.as_deref())?;
            if edited == Edited::Same {
                return Ok(Changed::Same);
            }
            self.sweep(folder_of(rel))?;
            if text.is_none()
                && let Some(old) = self.old_of(rel)?
            {
                // A new file would pass for the user's.
                let why = format!("{rel} is gone after a failed write; what it held is in {old}");
                return Err(ProjectProblem::failed(&why));
            }
            let is_as_read = || {
                let now = self.bytes(rel);
                now.is_ok_and(|now| now.as_deref() == text.as_deref().map(str::as_bytes))
            };
            let path = self.at(rel)?;
            match (edited, &text) {
                (Edited::To(new), Some(_)) => {
                    let temp = path.with_file_name(tmp_name());
                    let [aside, copy] = [(); 2].map(|()| path.with_file_name(old_name(rel)));
                    let far_copy = self.work.with_file_name(FAR_COPIES).join(old_name(rel));
                    let paths = ReplacePaths {
                        temp: &temp,
                        aside: &aside,
                        copy: &copy,
                        far_copy: &far_copy,
                    };
                    match hub_platform::replace_contents(&path, new.as_bytes(), &paths, &is_as_read)
                    {
                        Ok(Replaced::Done) => return Ok(Changed::Written(false)),
                        Ok(Replaced::Changed) => {}
                        Err(e) if e.kind() == ErrorKind::NotFound => {}
                        Err(e) => {
                            let old = [&aside, &copy, &far_copy].into_iter().find(|p| p.exists());
                            return Err(match old.filter(|old| !put_back(old, &path)) {
                                Some(old) => ProjectProblem::failed(&format!(
                                    "what {rel} held is in {}, as a write failed: {e}",
                                    old.display()
                                )),
                                None => failed("write", rel, &e),
                            });
                        }
                    }
                }
                (Edited::To(new), None) => {
                    let temp = path.with_file_name(tmp_name());
                    let placed = fs::write(&temp, new)
                        .map_err(|e| failed("write", rel, &e))
                        .and_then(|()| {
                            let to = self.at(rel)?;
                            match hub_platform::rename_no_replace(&temp, &to) {
                                Ok(()) => Ok(true),
                                Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
                                Err(e) => Err(failed("write", rel, &e)),
                            }
                        });
                    if !matches!(placed, Ok(true)) {
                        let _ = fs::remove_file(&temp);
                    }
                    if placed? {
                        return Ok(Changed::Written(true));
                    }
                }
                (Edited::Gone, _) if is_as_read() => {
                    let gone = fs::remove_file(&path);
                    gone.map_err(|e| failed("delete", rel, &e))?;
                    return Ok(Changed::Gone);
                }
                (Edited::Gone | Edited::Same, _) => {}
            }
        }
        Err(ProjectProblem::Busy)
    }

    /// Makes the folder `rel` and those above it; the ones that were not there, topmost first.
    pub fn make_folder(&self, rel: &str) -> Result<Vec<String>, ProjectProblem> {
        let mut made = Vec::new();
        for (end, _) in rel.match_indices('/').chain([(rel.len(), "")]) {
            let folder = &rel[..end];
            match fs::create_dir(self.at(folder)?) {
                Ok(()) => made.push(folder.to_string()),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(failed("make", folder, &e)),
            }
        }
        Ok(made)
    }

    /// Puts the folder that `make` makes in place of `rel`, which is as it was after an error.
    /// `beside` is a folder on the way to it that is there; the new one is made in that, where the
    /// agent does not look.
    pub fn place_folder(
        &self,
        rel: &str,
        beside: &str,
        make: &dyn Fn(&Path) -> Result<(), ProjectProblem>,
    ) -> Result<(), ProjectProblem> {
        self.sweep(beside)?;
        let [new, old] = [(); 2].map(|()| format!("{beside}/{}", tmp_name()));
        let placed = make(&self.at(&new)?).and_then(|()| {
            let is_there = self.move_away(rel, &old)?;
            let to = self.at(rel)?;
            let from = self.at(&new)?;
            let moved = patiently(|| hub_platform::rename_no_replace(&from, &to));
            if moved.is_err() && is_there {
                let _ = hub_platform::rename_no_replace(&self.at(&old)?, &to);
            }
            moved.map_err(|e| failed("write", rel, &e))
        });
        // Also what is only half made. What cannot be deleted now goes with the next change.
        let _ = self.sweep(beside);
        placed
    }

    /// Deletes the folder `rel`, with `beside` as in [`Project::place_folder`]. It is gone at once
    /// or stays whole.
    pub fn remove_folder(&self, rel: &str, beside: &str) -> Result<(), ProjectProblem> {
        self.move_away(rel, &format!("{beside}/{}", tmp_name()))?;
        let _ = self.sweep(beside);
        Ok(())
    }

    /// Whether there was anything at `rel` to move.
    fn move_away(&self, rel: &str, to: &str) -> Result<bool, ProjectProblem> {
        let (from, to) = (self.at(rel)?, self.at(to)?);
        match patiently(|| hub_platform::rename_no_replace(&from, &to)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(failed("move", rel, &e)),
        }
    }

    /// The folder `rel` and those above it that are not there, topmost first.
    pub fn missing_folders(&self, rel: &str) -> Result<Vec<String>, ProjectProblem> {
        let mut missing = Vec::new();
        for (end, _) in rel.match_indices('/').chain([(rel.len(), "")]) {
            if fs::symlink_metadata(self.at(&rel[..end])?).is_err() {
                missing.push(rel[..end].to_string());
            }
        }
        Ok(missing)
    }

    /// Deletes those of `folders`, which the Hub made, that nothing is in. One that cannot be
    /// deleted is an empty folder, which Git does not see.
    pub fn remove_empty_ones<'f>(
        &self,
        folders: impl IntoIterator<Item = &'f String, IntoIter: DoubleEndedIterator>,
    ) {
        // What is in a folder comes after it.
        for folder in folders.into_iter().rev() {
            let _ = self.sweep(folder);
            let _ = self.remove_empty(folder);
        }
    }

    /// Deletes the folder `rel` when nothing is in it; whether it is gone.
    pub fn remove_empty(&self, rel: &str) -> Result<bool, ProjectProblem> {
        if !self.names_in(rel)?.is_empty() {
            return Ok(false);
        }
        match fs::remove_dir(self.at(rel)?) {
            Ok(()) => Ok(true),
            Err(e) => Ok(e.kind() == ErrorKind::NotFound),
        }
    }

    /// What is in the folder `rel`; nothing when it is not there.
    pub fn names_in(&self, rel: &str) -> Result<Vec<String>, ProjectProblem> {
        let entries = match fs::read_dir(self.at(rel)?) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(failed("read", rel, &e)),
        };
        let names = entries.map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()));
        let names: io::Result<Vec<String>> = names.collect();
        names.map_err(|e| failed("read", rel, &e))
    }

    /// What the file `rel` held before a write that failed halfway, when that is still beside it.
    fn old_of(&self, rel: &str) -> Result<Option<String>, ProjectProblem> {
        let folder = folder_of(rel);
        let start = old_start(rel);
        let mut names = self.names_in(folder)?.into_iter();
        let old = names.find(|name| name.starts_with(&start));
        Ok(old.map(|name| format!("{folder}/{name}")))
    }

    /// Deletes what a change that was cut off left in the folder `rel`, but for what can be the
    /// user's.
    pub fn sweep(&self, rel: &str) -> Result<(), ProjectProblem> {
        for name in self.names_in(rel)? {
            if name.starts_with(TMP) && !name.starts_with(OLD) {
                let path = self.at(rel)?.join(name);
                let _ = match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
                    _ => fs::remove_file(&path),
                };
            }
        }
        Ok(())
    }
}

/// The folder the file `rel` is in.
pub(crate) fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn tmp_name() -> String {
    format!("{TMP}{}", ulid::Ulid::new())
}

fn old_start(rel: &str) -> String {
    let name = rel.rsplit_once('/').map_or(rel, |(_, name)| name);
    // Not `-`: what looks like one long word is not shown in a message.
    format!("{OLD}{name}.")
}

fn old_name(rel: &str) -> String {
    old_start(rel) + &ulid::Ulid::new().to_string()
}

/// Gives the file `old` its name `path` back, when nothing has that by now; whether it did. Only
/// for a write that failed just now: later nobody knows whether the user wants it.
fn put_back(old: &Path, path: &Path) -> bool {
    patiently(|| hub_platform::rename_no_replace(old, path)).is_ok()
}

fn failed(what: &str, rel: &str, e: &io::Error) -> ProjectProblem {
    ProjectProblem::failed(&format!("cannot {what} {rel}: {e}"))
}

/// The problem of a `file` whose changed text does not say what it should, or no longer says
/// everything else as before.
fn changed_unsafely(file: &str) -> ProjectProblem {
    ProjectProblem::failed(&format!("{file} could not be changed safely"))
}

/// What ends the lines of `text`.
fn eol_of(text: &str) -> &'static str {
    match text.find('\n') {
        Some(at) if text[..at].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

fn splice(text: &str, range: Range<usize>, new: &str) -> String {
    format!("{}{new}{}", &text[..range.start], &text[range.end..])
}
