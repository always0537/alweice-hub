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

const MAX_FILE: u64 = 1024 * 1024;

const TRIES: usize = 3;

const TMP: &str = ".alweice-hub-";

const OLD: &str = ".alweice-hub-old-";

const FAR_COPIES: &str = "old-project-files";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edited {
    Same,
    To(String),
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Same,
    Written(bool),
    Gone,
}

pub struct Project<'a> {
    root: &'a Path,
    work: &'a Path,
}

impl<'a> Project<'a> {
    pub fn new(root: &'a Path, work: &'a Path) -> Project<'a> {
        Project { root, work }
    }

    /// Any part of the path can become a link at any time: ask anew right before each step.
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

    pub fn read(&self, rel: &str) -> Result<Option<String>, ProjectProblem> {
        let text = self.bytes(rel)?.map(String::from_utf8).transpose();
        text.map_err(|_| ProjectProblem::Unreadable)
    }

    pub fn has_folder(&self, rel: &str) -> bool {
        self.at(rel).is_ok_and(|path| path.is_dir())
    }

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
        let _ = self.sweep(beside);
        placed
    }

    pub fn remove_folder(&self, rel: &str, beside: &str) -> Result<(), ProjectProblem> {
        self.move_away(rel, &format!("{beside}/{}", tmp_name()))?;
        let _ = self.sweep(beside);
        Ok(())
    }

    fn move_away(&self, rel: &str, to: &str) -> Result<bool, ProjectProblem> {
        let (from, to) = (self.at(rel)?, self.at(to)?);
        match patiently(|| hub_platform::rename_no_replace(&from, &to)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(failed("move", rel, &e)),
        }
    }

    pub fn missing_folders(&self, rel: &str) -> Result<Vec<String>, ProjectProblem> {
        let mut missing = Vec::new();
        for (end, _) in rel.match_indices('/').chain([(rel.len(), "")]) {
            if fs::symlink_metadata(self.at(&rel[..end])?).is_err() {
                missing.push(rel[..end].to_string());
            }
        }
        Ok(missing)
    }

    pub fn remove_empty_ones<'f>(
        &self,
        folders: impl IntoIterator<Item = &'f String, IntoIter: DoubleEndedIterator>,
    ) {
        for folder in folders.into_iter().rev() {
            let _ = self.sweep(folder);
            let _ = self.remove_empty(folder);
        }
    }

    pub fn remove_empty(&self, rel: &str) -> Result<bool, ProjectProblem> {
        if !self.names_in(rel)?.is_empty() {
            return Ok(false);
        }
        match fs::remove_dir(self.at(rel)?) {
            Ok(()) => Ok(true),
            Err(e) => Ok(e.kind() == ErrorKind::NotFound),
        }
    }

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

    fn old_of(&self, rel: &str) -> Result<Option<String>, ProjectProblem> {
        let folder = folder_of(rel);
        let start = old_start(rel);
        let mut names = self.names_in(folder)?.into_iter();
        let old = names.find(|name| name.starts_with(&start));
        Ok(old.map(|name| format!("{folder}/{name}")))
    }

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

pub(crate) fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn tmp_name() -> String {
    format!("{TMP}{}", ulid::Ulid::new())
}

fn old_start(rel: &str) -> String {
    let name = rel.rsplit_once('/').map_or(rel, |(_, name)| name);
    format!("{OLD}{name}.")
}

fn old_name(rel: &str) -> String {
    old_start(rel) + &ulid::Ulid::new().to_string()
}

fn put_back(old: &Path, path: &Path) -> bool {
    patiently(|| hub_platform::rename_no_replace(old, path)).is_ok()
}

fn failed(what: &str, rel: &str, e: &io::Error) -> ProjectProblem {
    ProjectProblem::failed(&format!("cannot {what} {rel}: {e}"))
}

fn changed_unsafely(file: &str) -> ProjectProblem {
    ProjectProblem::failed(&format!("{file} could not be changed safely"))
}

fn eol_of(text: &str) -> &'static str {
    match text.find('\n') {
        Some(at) if text[..at].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

fn splice(text: &str, range: Range<usize>, new: &str) -> String {
    format!("{}{new}{}", &text[..range.start], &text[range.end..])
}
