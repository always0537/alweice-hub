use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use hub_platform::Finished;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::adapters::project_files::{Edited, Project, folder_of};
use crate::quota::{BoxFuture, mask};
use crate::session::AgentCtx;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy)]
pub struct Hub<'a> {
    pub id: &'a str,
    pub market: &'a str,
    pub store: &'a Path,
    pub work: &'a Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub marketplace: Option<String>,
    pub version: Option<String>,
    pub enabled: bool,
    pub ours: bool,
    pub from_other_hub: bool,
    pub packed: Option<Marker>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCopy {
    pub found: Found,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp(Vec<Option<(SystemTime, u64)>>);

impl Stamp {
    pub fn of(files: &[PathBuf]) -> Option<Stamp> {
        let look = |file: &PathBuf| match std::fs::metadata(file) {
            Ok(there) => Some(Some((there.modified().ok()?, there.len()))),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(None),
            Err(_) => None,
        };
        files.iter().map(look).collect::<Option<_>>().map(Stamp)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginError {
    pub message: String,
}

impl PluginError {
    pub fn new(text: &str) -> PluginError {
        PluginError {
            message: mask(text),
        }
    }
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PluginError {}

#[derive(Debug, Clone, Copy)]
pub struct ProjectAt<'a> {
    pub root: &'a Path,
    pub hub: Hub<'a>,
    pub folders: &'a Path,
    pub accounts: &'a [AgentCtx<'a>],
    pub tracked: &'a BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Written {
    pub plugins: BTreeSet<String>,
    pub files: BTreeMap<String, bool>,
    pub folders: BTreeSet<String>,
    pub excluded: BTreeSet<String>,
    pub copies: BTreeSet<String>,
    pub hidden: BTreeSet<String>,
}

impl Written {
    pub fn is_empty(&self) -> bool {
        *self == Written::default()
    }

    pub fn with(mut self, other: Written) -> Written {
        self.plugins.extend(other.plugins);
        for (file, is_ours) in other.files {
            *self.files.entry(file).or_default() |= is_ours;
        }
        self.folders.extend(other.folders);
        self.excluded.extend(other.excluded);
        self.copies.extend(other.copies);
        self.hidden.extend(other.hidden);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub paths: BTreeSet<String>,
    pub written: Written,
    pub problem: Option<ProjectProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotWritten {
    pub problem: ProjectProblem,
    pub written: Box<Written>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectProblem {
    Tracked,
    Link,
    Unreadable,
    SameName,
    Busy,
    Missing,
    AccountFolder,
    Failed(String),
    Untrusted,
}

impl ProjectProblem {
    pub fn failed(text: &str) -> ProjectProblem {
        ProjectProblem::Failed(mask(text))
    }

    pub fn code(&self) -> &'static str {
        match self {
            ProjectProblem::Tracked => "tracked",
            ProjectProblem::Link => "link",
            ProjectProblem::Unreadable => "unreadable",
            ProjectProblem::SameName => "same_name",
            ProjectProblem::Busy => "busy",
            ProjectProblem::Missing => "missing",
            ProjectProblem::AccountFolder => "account_folder",
            ProjectProblem::Failed(_) => "failed",
            ProjectProblem::Untrusted => "untrusted",
        }
    }
}

pub fn read_file(root: &Path, rel: &str) -> Result<String, ProjectProblem> {
    let text = Project::new(root, root).read(rel)?;
    Ok(text.unwrap_or_default())
}

pub fn change_file(
    root: &Path,
    rel: &str,
    work: &Path,
    edit: &dyn Fn(&str) -> String,
) -> Result<(), ProjectProblem> {
    let folder = Project::new(root, work);
    folder.make_folder(folder_of(rel))?;
    let changed = folder.change(rel, &|text| {
        let text = text.unwrap_or_default();
        let now = edit(text);
        Ok(match now == text {
            true => Edited::Same,
            false => Edited::To(now),
        })
    });
    changed.map(|_| ())
}

pub fn message_of(run: &Finished) -> Option<String> {
    let json = serde_json::from_slice::<Value>(&run.stdout).ok();
    let message = json
        .as_ref()
        .and_then(|json| json.get("message"))
        .and_then(Value::as_str)
        .map(mask)
        .filter(|message| !message.is_empty());
    message.or_else(|| {
        String::from_utf8_lossy(&run.stderr)
            .lines()
            .rev()
            .map(mask)
            .find(|line| !line.is_empty())
    })
}

/// Must be polled on a Tokio worker: on Linux the CLI ends with the thread that started it.
pub trait PluginDriver: Send + Sync {
    fn usable(&self, mcp: &BTreeMap<String, Value>) -> bool;

    fn list<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
    ) -> BoxFuture<'a, Result<Vec<Found>, PluginError>>;

    fn stamp(&self, ctx: AgentCtx<'_>) -> Option<Stamp> {
        let _ = ctx;
        None
    }

    fn turn_on<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        reinstall: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    fn turn_off<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    fn remove<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    fn keeps_copy(&self) -> bool {
        false
    }

    fn one_per_name(&self) -> bool {
        false
    }

    fn install_copy<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, hub, name);
        not_supported()
    }

    fn set_on<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        on: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, hub, name, on);
        not_supported()
    }

    fn remove_own<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        marketplace: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, hub, name, marketplace);
        not_supported()
    }

    fn list_project<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        root: &'a Path,
    ) -> BoxFuture<'a, Result<Vec<ProjectCopy>, PluginError>> {
        let _ = (ctx, hub, root);
        Box::pin(async { Ok(Vec::new()) })
    }

    fn remove_project_copy<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        root: &'a Path,
        name: &'a str,
        marketplace: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, hub, root, name, marketplace);
        not_supported()
    }

    fn has_saved_data(&self, ctx: AgentCtx<'_>, name: &str, marketplace: &str) -> bool {
        let _ = (ctx, name, marketplace);
        false
    }

    fn back_up<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        name: &'a str,
        to: &'a Path,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, name, to);
        not_supported()
    }

    fn version_in(&self, folder: &Path) -> Option<String> {
        let _ = folder;
        None
    }

    fn put_back<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        from: &'a Path,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, hub, name, from);
        not_supported()
    }

    fn plan_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        let _ = (at, switches, before);
        Ok(Plan::default())
    }

    fn write_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        let _ = (at, switches, before);
        Ok(Written::default())
    }

    fn is_untrusted(&self, ctx: AgentCtx<'_>, root: &Path) -> bool {
        let _ = (ctx, root);
        false
    }

    fn uses_folders(&self) -> bool {
        false
    }

    fn convert(&self, dir: &Path, final_dir: &Path) -> Result<(), PluginError> {
        let _ = (dir, final_dir);
        Ok(())
    }

    fn excluded(&self, cwd: &Path, top: &Path) -> Vec<String> {
        let _ = (cwd, top);
        Vec::new()
    }
}

pub const MARKER_FILE: &str = ".alweice-hub.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    pub plugin: String,
    pub marketplace: String,
    pub marketplace_name: String,
    pub commit: String,
    pub packed_at: String,
    pub hub: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

impl Marker {
    pub fn read(dir: &Path) -> Option<Marker> {
        serde_json::from_slice(&std::fs::read(dir.join(MARKER_FILE)).ok()?).ok()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Unsupported;

pub static UNSUPPORTED: Unsupported = Unsupported;

pub fn unsupported() -> PluginError {
    PluginError::new("plugins are not supported for this agent yet")
}

fn not_supported<'a, T>() -> BoxFuture<'a, Result<T, PluginError>> {
    Box::pin(async { Err(unsupported()) })
}

impl PluginDriver for Unsupported {
    fn usable(&self, _mcp: &BTreeMap<String, Value>) -> bool {
        false
    }

    fn list<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
    ) -> BoxFuture<'a, Result<Vec<Found>, PluginError>> {
        not_supported()
    }

    fn turn_on<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        _name: &'a str,
        _reinstall: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        not_supported()
    }

    fn turn_off<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        _name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        not_supported()
    }

    fn remove<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _hub: Hub<'a>,
        _name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        not_supported()
    }
}
