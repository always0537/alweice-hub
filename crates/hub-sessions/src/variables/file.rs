use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_agent_base::adapters::project_files::Edited;
use hub_agent_base::plugins::ProjectProblem;
use hub_agent_base::registry::Record;
use hub_agent_base::{Kinds, VariablesFile};
use hub_base::error::ApiError;
use hub_files::manage::errors::ItemError;
use hub_files::manage::protect::protected;
use hub_files::write::{Ctx, Target, hash, read_at_most, write};
use tokio::task::spawn_blocking;

use crate::SessionsState;
use crate::prompts::agent_folder;

const MAX_FILE: u64 = 1024 * 1024;
const TRIES: usize = 3;
/// For a file made to hold variables: they can be secrets.
const NEW_MODE: u32 = 0o600;
const BOM: char = '\u{feff}';

#[derive(Clone)]
pub(super) struct Place {
    dir: PathBuf,
    /// The kind's default folder may be missing: the CLI makes it.
    picked: bool,
    file: VariablesFile,
}

#[derive(Clone, Default)]
pub(super) struct Change {
    pub set: BTreeMap<String, String>,
    pub unset: BTreeSet<String>,
}

enum Tried {
    Done,
    Changed,
}

impl Place {
    pub(super) fn of(record: &Record, home: &Path, kinds: &Kinds) -> Option<Place> {
        let kind = kinds.find(&record.kind)?;
        Some(Place {
            file: kind.variables_file()?,
            dir: agent_folder(kind, record, home),
            picked: record.dir.is_some(),
        })
    }

    pub(super) async fn change(
        self,
        state: SessionsState,
        change: Change,
        before_write: impl Fn() + Clone + Send + 'static,
    ) -> Result<(), String> {
        let name = self.file.name;
        let protected = protected(&state.files).await.map_err(|e| self.failed(&e))?;
        let ctx = Arc::new(Ctx {
            protected,
            data_dir: state.config.data_dir.clone(),
            log: state.log.clone(),
            limit: MAX_FILE,
        });
        for _ in 0..TRIES {
            let (place, ctx_there) = (self.clone(), ctx.clone());
            let found = blocking(name, move || {
                if !place.has_folder()? {
                    return Ok(None);
                }
                let path = place.dir.join(place.file.name);
                let target = Target::of(&path).map_err(|e| place.failed(&e))?;
                match ctx_there.protected.inside_lock_kind(&target.path) {
                    Some(_) => Err(place.kept()),
                    None => Ok(Some(target)),
                }
            });
            let Some(target) = found.await? else {
                return Ok(());
            };
            let key = hub_platform::dir_key(&target.path);
            let turn = state.files.files.edits.turn(key).await;
            let (place, ctx, change) = (self.clone(), ctx.clone(), change.clone());
            let before_write = before_write.clone();
            let tried = blocking(name, move || {
                if !place.has_folder()? {
                    return Ok(Tried::Done);
                }
                place.try_change(&ctx, &target, &change, before_write)
            })
            .await?;
            drop(turn);
            if let Tried::Done = tried {
                return Ok(());
            }
        }
        Err(format!("{name} keeps changing"))
    }

    fn has_folder(&self) -> Result<bool, String> {
        match self.dir.is_dir() {
            false if self.picked => Err("its folder is missing".into()),
            there => Ok(there),
        }
    }

    fn try_change(
        &self,
        ctx: &Ctx,
        target: &Target,
        change: &Change,
        before_write: impl Fn(),
    ) -> Result<Tried, String> {
        let old = self.read(&target.path)?;
        let text = old.as_deref().map(std::str::from_utf8).transpose();
        let text = text.map_err(|_| format!("{} is not UTF-8 text", self.file.name))?;
        let bare = text.map(|text| text.strip_prefix(BOM).unwrap_or(text));
        let has_bom = bare != text;
        let mut new = match (self.file.edit)(bare, &change.set, &change.unset) {
            Ok(Edited::To(new)) => new,
            Ok(Edited::Same | Edited::Gone) => return Ok(Tried::Done),
            Err(ProjectProblem::Failed(why)) => return Err(why),
            Err(_) => return Err(could_not(self.file.name)),
        };
        if has_bom {
            new.insert(0, BOM);
        }
        if new.len() as u64 > MAX_FILE {
            return Err(self.too_large());
        }
        before_write();
        let base = old.as_deref().map(hash);
        let written = write(ctx, target, base.as_deref(), Some(NEW_MODE), |_| {
            Ok(new.into_bytes())
        });
        match written {
            Ok(_) => Ok(Tried::Done),
            Err(e) if matches!(e.code, "CHANGED" | "ITEM_GONE" | "TOO_BIG" | "NOT_A_FILE") => {
                Ok(Tried::Changed)
            }
            Err(e) if e.code == "PATH_LOCKED" => Err(self.kept()),
            Err(e) => Err(self.failed(&e)),
        }
    }

    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        let read = || -> io::Result<Result<Vec<u8>, String>> {
            // Opening a FIFO waits for a writer.
            if !fs::metadata(path)?.is_file() {
                return Ok(Err(format!("{} is not a file", self.file.name)));
            }
            let bytes = read_at_most(&mut File::open(path)?, MAX_FILE)?;
            Ok(bytes.ok_or_else(|| self.too_large()))
        };
        match read() {
            Ok(bytes) => bytes.map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(self.failed(&ItemError::from_io(&e).into_api())),
        }
    }

    fn too_large(&self) -> String {
        format!("{} is larger than 1 MiB", self.file.name)
    }

    fn kept(&self) -> String {
        format!("{} is in a folder the Hub keeps to itself", self.file.name)
    }

    fn failed(&self, e: &ApiError) -> String {
        format!("{}: {}", self.file.name, e.message)
    }
}

pub(super) fn could_not(what: &str) -> String {
    format!("{what} could not be changed")
}

async fn blocking<T: Send + 'static>(
    name: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    // Why it panicked is not told: that could hold what is in the file.
    spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(could_not(name)))
}

#[cfg(test)]
mod tests;
