//! The plugins of an agent account: listing them, and installing, switching and removing the
//! ones the Hub offers. Each kind does it through its [`PluginDriver`]
//! ([`crate::AgentKind::plugins`]).
//!
//! The Hub packs every plugin again into a marketplace folder of its own, the store, and every
//! agent installs from there. Which are to be on is the Hub's to say (ADR-64-1); the drivers
//! remember nothing between calls, and ask the agent each time what is installed and what is on.
//! Every message an error carries went through [`mask`].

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

/// The Hub a plugin is installed for, and where its folders are.
#[derive(Debug, Clone, Copy)]
pub struct Hub<'a> {
    /// The whole `hub_id`.
    pub id: &'a str,
    /// The name of the Hub's marketplace.
    pub market: &'a str,
    /// The folder of that marketplace; a plugin is in `plugins/<name>` under it.
    pub store: &'a Path,
    /// Where the CLIs run (made when missing), so none of them reads a project's settings.
    pub work: &'a Path,
}

/// A plugin installed for the user in an agent account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    /// `None` when the agent does not say.
    pub marketplace: Option<String>,
    pub version: Option<String>,
    pub enabled: bool,
    /// Whether this Hub installed it.
    pub ours: bool,
    /// Whether another Hub installed it. Never so when `ours`.
    pub from_other_hub: bool,
    /// The marker in the copy the agent keeps, which says which packing the copy is. `None` when
    /// there is none to read, and for an agent that keeps no copy.
    pub packed: Option<Marker>,
    /// What the agent says is wrong with this plugin, on one line.
    pub error: Option<String>,
}

/// A plugin only one project has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCopy {
    pub found: Found,
    /// The files, relative to the project, that say it is there: more than one when it is
    /// installed for the project in two ways. Empty for one that is a folder of the project.
    pub files: Vec<String>,
}

/// What some files were like at one moment. Two that are equal mean that nobody has changed the
/// files in between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp(Vec<Option<(SystemTime, u64)>>);

impl Stamp {
    /// Of `files` now; one that is not there counts too. `None` when nobody can tell. Blocks.
    pub fn of(files: &[PathBuf]) -> Option<Stamp> {
        let look = |file: &PathBuf| match std::fs::metadata(file) {
            Ok(there) => Some(Some((there.modified().ok()?, there.len()))),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(None),
            Err(_) => None,
        };
        files.iter().map(look).collect::<Option<_>>().map(Stamp)
    }
}

/// Why an agent's plugins could not be read or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginError {
    /// One line, masked, at most [`crate::quota::MESSAGE_CHARS`] characters.
    pub message: String,
}

impl PluginError {
    /// An error saying `text`, which is masked here.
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

/// A project whose files are to say which of the Hub's plugins are on there.
#[derive(Debug, Clone, Copy)]
pub struct ProjectAt<'a> {
    /// The main checkout, or the folder itself outside Git.
    pub root: &'a Path,
    pub hub: Hub<'a>,
    /// Where the folder `on/<name>` of each plugin is.
    pub folders: &'a Path,
    /// Every registered account of this kind.
    pub accounts: &'a [AgentCtx<'a>],
    /// Of the paths `plan_project` named, those Git tracks (a folder: anything in it).
    pub tracked: &'a BTreeSet<String>,
}

/// What the Hub left in a project. Every path is relative to its root, with `/`; that of a folder
/// that is hidden or in [`Plan::paths`] ends in one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Written {
    /// The Hub's plugins the files say something about.
    pub plugins: BTreeSet<String>,
    /// The files with something of the Hub's in them, and whether the Hub made each.
    pub files: BTreeMap<String, bool>,
    /// The folders the Hub made for them.
    pub folders: BTreeSet<String>,
    /// The plugins the Hub excluded by name.
    pub excluded: BTreeSet<String>,
    /// The folders of the plugins the Hub put a copy of there.
    pub copies: BTreeSet<String>,
    /// The lines the Hub added to Git's `info/exclude`. The caller's: a driver leaves them as they
    /// were.
    pub hidden: BTreeSet<String>,
}

impl Written {
    pub fn is_empty(&self) -> bool {
        *self == Written::default()
    }

    /// Everything that is in this one or in `other`.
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

/// What writing to a project would do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The files and folders that would change; none when they are as they are to be.
    pub paths: BTreeSet<String>,
    /// What the Hub would have there then.
    pub written: Written,
    /// Why a part of it cannot be done.
    pub problem: Option<ProjectProblem>,
}

/// Why a project's files are not all as they are to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotWritten {
    pub problem: ProjectProblem,
    /// What the Hub has there now.
    pub written: Box<Written>,
}

/// Why the files of a project do not say what is set for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectProblem {
    /// Git tracks the file: it is the team's.
    Tracked,
    /// A link is on the way to the file.
    Link,
    /// The file makes no sense.
    Unreadable,
    /// The agent or the project has someone else's plugin of the name.
    SameName,
    /// Somebody else keeps changing the file.
    Busy,
    /// The folder is not there, or is no work tree.
    Missing,
    /// The folder is an account's own.
    AccountFolder,
    /// Anything else: why, masked.
    Failed(String),
    /// The files are as they are to be, but an account does not read them.
    Untrusted,
}

impl ProjectProblem {
    /// [`ProjectProblem::Failed`] saying `text`, which is masked here.
    pub fn failed(text: &str) -> ProjectProblem {
        ProjectProblem::Failed(mask(text))
    }

    /// What the API calls it.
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

/// The text of the file `rel` in the folder `root`, empty when it is not there. No link is followed
/// on the way from `root`. Blocks.
pub fn read_file(root: &Path, rel: &str) -> Result<String, ProjectProblem> {
    // Only a change needs a folder of the Hub's.
    let text = Project::new(root, root).read(rel)?;
    Ok(text.unwrap_or_default())
}

/// Makes of the text file `rel` in the folder `root` what `edit` says, which gets an empty text
/// when it is not there, and is asked again when somebody else changes the file meanwhile. No link
/// is followed on the way from `root`. `work` is a folder of the Hub's. Blocks.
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

/// What a CLI said about how a run went, masked: `message` of the JSON object it printed, else
/// the last line of stderr (a CLI may print warnings before it). `None` when it said nothing.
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

/// How one kind of agent manages plugins ([`crate::AgentKind::plugins`]).
///
/// The futures run CLIs with [`hub_platform::run_once`], so poll them on a Tokio worker, never
/// inside `spawn_blocking`. They keep to a time limit of their own; dropping one ends the CLI it
/// runs. `name` is trusted: the caller has checked it is a plugin name.
///
/// An agent that tells plugins apart by name and marketplace can have someone else's plugin of
/// the same name next to the Hub's: [`turn_on`](PluginDriver::turn_on) then refuses to install
/// the Hub's, [`turn_off`](PluginDriver::turn_off) is refused when the Hub's is not there, and
/// everything else only touches the Hub's. One that goes by name alone
/// ([`one_per_name`](PluginDriver::one_per_name)) has a single plugin of a name, and when that is
/// someone else's every change is refused, except by
/// [`install_copy`](PluginDriver::install_copy), which replaces it.
///
/// Every change can be made again: one that is already so, or was cut off halfway, ends the same.
pub trait PluginDriver: Send + Sync {
    /// Whether the agent is known to load every one of these MCP servers (each name with its
    /// settings in `.mcp.json`). Never touches the disk.
    fn usable(&self, mcp: &BTreeMap<String, Value>) -> bool;

    /// The plugins installed for the user.
    fn list<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
    ) -> BoxFuture<'a, Result<Vec<Found>, PluginError>>;

    /// What tells whether the account's plugins may have changed, without running the CLI:
    /// the times and sizes of the files that hold them. `None` when only asking can tell.
    /// Blocks: call it in `spawn_blocking`.
    fn stamp(&self, ctx: AgentCtx<'_>) -> Option<Stamp> {
        let _ = ctx;
        None
    }

    /// Leaves the Hub's plugin `name` installed and on. With `reinstall` one already installed
    /// is installed again, so that it is what the store holds now.
    fn turn_on<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        reinstall: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Leaves the Hub's plugin `name` off; for an agent without that, not installed.
    fn turn_off<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Leaves the Hub's plugin `name` not installed.
    fn remove<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Whether the agent loads a copy of its own, which stays as it is when the store changes.
    /// One that does not has what the store holds as soon as a session starts.
    fn keeps_copy(&self) -> bool {
        false
    }

    /// Whether the agent goes by name alone, so that the Hub's plugin and someone else's of the
    /// same name cannot both be installed.
    fn one_per_name(&self) -> bool {
        false
    }

    /// Leaves the Hub's plugin `name` installed as the store holds it now, whoever else has one
    /// of that name. Installing may switch it on or leave it off, depending on the agent: the
    /// caller goes on with [`PluginDriver::set_on`].
    fn install_copy<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, hub, name);
        not_supported()
    }

    /// Leaves the Hub's plugin `name` on or off as it is installed now; for an agent without
    /// off, not installed. One that is not installed is off, and cannot be put on.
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

    /// Leaves the user's own plugin `name` from `marketplace` not installed for the user, and
    /// everything else as it is: the Hub's of that name, one from yet another marketplace, one a
    /// project has, the marketplace itself and the data the plugin saved. An error for an agent
    /// with [`PluginDriver::one_per_name`].
    ///
    /// Both names come from the agent's list, not from the Hub: the caller has checked them.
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

    /// The plugins that only the project at `root` has, but for the Hub's.
    fn list_project<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        root: &'a Path,
    ) -> BoxFuture<'a, Result<Vec<ProjectCopy>, PluginError>> {
        let _ = (ctx, hub, root);
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Leaves the plugin `name` from `marketplace` not installed for the project at `root`,
    /// keeping its data and everything else. The names are to be checked as for
    /// [`PluginDriver::remove_own`].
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

    /// Whether the plugin `name` from `marketplace` has saved data of its own in the account.
    /// Only looks whether there is any. Blocks: call it in `spawn_blocking`.
    fn has_saved_data(&self, ctx: AgentCtx<'_>, name: &str, marketplace: &str) -> bool {
        let _ = (ctx, name, marketplace);
        false
    }

    /// Copies the plugin `name` as the agent has it to `to`, for [`PluginDriver::put_back`]. What
    /// is called `to` is always whole, so one already there is left as it is. A plugin with
    /// anything but files and folders in it, a link for example, is an error. Only for an agent
    /// with [`PluginDriver::one_per_name`].
    fn back_up<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        name: &'a str,
        to: &'a Path,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let _ = (ctx, name, to);
        not_supported()
    }

    /// The version of the plugin in `folder`, a copy that [`PluginDriver::back_up`] made; `None`
    /// when it does not say. Blocks: call it in `spawn_blocking`.
    fn version_in(&self, folder: &Path) -> Option<String> {
        let _ = folder;
        None
    }

    /// Installs the plugin `name` from `from`, the absolute path of what
    /// [`PluginDriver::back_up`] made, over whatever has its name now. Always installs: the one
    /// that is listed may not be whole. Only for an agent with [`PluginDriver::one_per_name`].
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

    /// What [`PluginDriver::write_project`] would do. Changes nothing. Blocks, as the other two
    /// for a project do: call it in `spawn_blocking`.
    fn plan_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        let _ = (at, switches, before);
        Ok(Plan::default())
    }

    /// Leaves the project at `root` saying exactly `switches` about the Hub's plugins. `before` is
    /// what an earlier call left there. What can be done is, also when something else cannot.
    fn write_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        let _ = (at, switches, before);
        Ok(Written::default())
    }

    /// Whether the account ignores the project's files, as its user has not trusted the folder.
    fn is_untrusted(&self, ctx: AgentCtx<'_>, root: &Path) -> bool {
        let _ = (ctx, root);
        false
    }

    /// Whether a project's plugin switches reach the agent as folders
    /// ([`crate::session::PluginSwitches::folders`]). A plugin can then be on in a project
    /// without being installed.
    fn uses_folders(&self) -> bool {
        false
    }

    /// Makes `dir`, a whole copy of a plugin in the store, loadable by the agent from a folder:
    /// adds the files it needs and leaves the others alone. They name the plugin's folder as
    /// `final_dir`, where `dir` will be moved to. Blocks: call it in `spawn_blocking`.
    fn convert(&self, dir: &Path, final_dir: &Path) -> Result<(), PluginError> {
        let _ = (dir, final_dir);
        Ok(())
    }

    /// The names of the plugins the project's own files turn off for a session in `cwd`, a
    /// folder of the project `top`. What cannot be read turns nothing off. Blocks: call it in
    /// `spawn_blocking`.
    fn excluded(&self, cwd: &Path, top: &Path) -> Vec<String> {
        let _ = (cwd, top);
        Vec::new()
    }
}

/// The name of the [`Marker`] file, in the root of a packed plugin.
pub const MARKER_FILE: &str = ".alweice-hub.json";

/// What the Hub writes into every plugin it packs, so that a copy of it can be told apart from
/// someone else's plugin of the same name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    pub plugin: String,
    /// The id of the marketplace the plugin came from.
    pub marketplace: String,
    pub marketplace_name: String,
    pub commit: String,
    /// RFC 3339, in UTC.
    pub packed_at: String,
    /// The whole `hub_id` of the Hub that packed it.
    pub hub: String,
    /// The id of what was packed, to tell whether the marketplace has something else now. `None`
    /// in what a Hub without these ids packed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

impl Marker {
    /// The marker in the plugin folder `dir`; `None` when there is none or it makes no sense.
    pub fn read(dir: &Path) -> Option<Marker> {
        serde_json::from_slice(&std::fs::read(dir.join(MARKER_FILE)).ok()?).ok()
    }
}

/// The driver of an agent that has no plugins: no server is usable, everything else an error.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsupported;

/// The one [`Unsupported`] driver adapters return.
pub static UNSUPPORTED: Unsupported = Unsupported;

/// The error of what an agent cannot do.
pub(crate) fn unsupported() -> PluginError {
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
