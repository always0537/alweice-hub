//! What the plugin drivers of the adapters share: the order in which an agent is asked and
//! changed, and running its CLI. An adapter says how its CLI does each step ([`PluginCli`]);
//! [`Driver`] makes that a [`PluginDriver`].
//!
//! Whether a change worked is seen by listing the plugins again, never from what the CLI says
//! or its exit code: "already so" is a failure to some of them.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use hub_platform::Finished;
use serde_json::Value;
use tokio::process::Command;

use crate::plugins::{
    Found, Hub, Marker, NotWritten, Plan, PluginDriver, PluginError, ProjectAt, ProjectCopy,
    ProjectProblem, Stamp, Written, message_of, unsupported,
};
use crate::quota::BoxFuture;
use crate::session::AgentCtx;
use crate::{AgentKind, cli_not_found_hint};

#[cfg(test)]
pub(super) mod testing;
#[cfg(test)]
mod tests;

const LIST_LIMIT: Duration = Duration::from_secs(20);
/// For everything a change does, the listing before and after it included.
const CHANGE_LIMIT: Duration = Duration::from_secs(60);

/// Bytes kept of what a CLI prints to stdout and to stderr each. A list cut short cannot be
/// read, so this is far more than one is long.
const KEEP_BYTES: usize = 4 * 1024 * 1024;

/// The agent account and the Hub a call is about.
#[derive(Clone, Copy)]
pub(super) struct At<'a> {
    pub ctx: AgentCtx<'a>,
    pub hub: Hub<'a>,
}

/// How a step that changes something went.
pub(super) struct Ran {
    /// The command, for a message.
    pub command: String,
    pub ok: bool,
    /// What the CLI said, masked.
    pub message: Option<String>,
}

impl Ran {
    pub fn new(command: String, run: &Finished) -> Ran {
        Ran {
            command,
            ok: run.code == Some(0),
            message: message_of(run),
        }
    }

    /// Why the agent is not as it should be after this step.
    pub fn error(self) -> PluginError {
        let command = self.command;
        match self.message {
            Some(message) if self.ok => {
                PluginError::new(&format!("{command} had no effect: {message}"))
            }
            Some(message) => PluginError { message },
            None => PluginError::new(&format!("{command} had no effect")),
        }
    }
}

/// How one kind's CLI does each step. A step that ran is `Ok`, whatever came of it.
#[async_trait::async_trait]
pub(super) trait PluginCli: Send + Sync {
    fn kind(&self) -> &'static dyn AgentKind;
    /// See [`PluginDriver::keeps_copy`].
    fn keeps_copy(&self) -> bool {
        true
    }
    /// Whether the agent goes by name alone, so that installing replaces someone else's plugin
    /// of the same name. Installing over a plugin that is off leaves it off in such an agent,
    /// and turning one off uninstalls it.
    fn one_per_name(&self) -> bool {
        false
    }
    /// Sets what the CLI must find in its environment for the account in `dir`.
    fn set_env(&self, cmd: &mut Command, dir: Option<&Path>);
    /// See [`PluginDriver::usable`].
    fn usable(&self, mcp: &BTreeMap<String, Value>) -> bool;
    async fn list(&self, at: At<'_>) -> Result<Vec<Found>, PluginError>;
    /// See [`PluginDriver::stamp`].
    fn stamp(&self, ctx: AgentCtx<'_>) -> Option<Stamp> {
        let _ = ctx;
        None
    }
    /// Makes the agent know the Hub's store, where it is now.
    async fn add_store(&self, at: At<'_>) -> Result<(), PluginError>;
    /// Installs the plugin, or installs it again.
    async fn install(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError>;
    /// Also asked for a plugin that may not be installed, which must not be listed after it;
    /// so is [`PluginCli::disable`].
    async fn enable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError>;
    async fn disable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError>;
    async fn uninstall(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError>;
    /// Uninstalls the user's own plugin `name` from `marketplace`, keeping the data it saved.
    /// Never asked of an agent with [`PluginCli::one_per_name`].
    async fn uninstall_own(
        &self,
        at: At<'_>,
        name: &str,
        marketplace: &str,
    ) -> Result<Ran, PluginError> {
        let _ = (at, name, marketplace);
        Err(unsupported())
    }
    /// See [`PluginDriver::list_project`].
    async fn list_project(&self, at: At<'_>, root: &Path) -> Result<Vec<ProjectCopy>, PluginError> {
        let _ = (at, root);
        Ok(Vec::new())
    }
    /// Uninstalls `copy`, which is from `marketplace`, from the project at `root` in every way it
    /// is installed there, keeping the data it saved. Never asked of an agent with
    /// [`PluginCli::one_per_name`].
    async fn uninstall_from_project(
        &self,
        at: At<'_>,
        root: &Path,
        copy: &ProjectCopy,
        marketplace: &str,
    ) -> Result<Ran, PluginError> {
        let _ = (at, root, copy, marketplace);
        Err(unsupported())
    }
    /// See [`PluginDriver::has_saved_data`].
    fn has_saved_data(&self, ctx: AgentCtx<'_>, name: &str, marketplace: &str) -> bool {
        let _ = (ctx, name, marketplace);
        false
    }
    /// See [`PluginDriver::back_up`].
    async fn back_up(&self, ctx: AgentCtx<'_>, name: &str, to: &Path) -> Result<(), PluginError> {
        let _ = (ctx, name, to);
        Err(unsupported())
    }
    /// See [`PluginDriver::version_in`].
    fn version_in(&self, folder: &Path) -> Option<String> {
        let _ = folder;
        None
    }
    /// See [`PluginDriver::put_back`].
    async fn put_back(&self, at: At<'_>, name: &str, from: &Path) -> Result<(), PluginError> {
        let _ = (at, name, from);
        Err(unsupported())
    }
    /// See [`PluginDriver::uses_folders`].
    fn uses_folders(&self) -> bool {
        false
    }
    /// See [`PluginDriver::convert`].
    fn convert(&self, dir: &Path, final_dir: &Path) -> Result<(), PluginError> {
        let _ = (dir, final_dir);
        Ok(())
    }
    /// See [`PluginDriver::plan_project`].
    fn plan_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        let _ = (at, switches, before);
        Ok(Plan::default())
    }
    /// See [`PluginDriver::write_project`].
    fn write_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        let _ = (at, switches, before);
        Ok(Written::default())
    }
    /// See [`PluginDriver::is_untrusted`].
    fn is_untrusted(&self, ctx: AgentCtx<'_>, root: &Path) -> bool {
        let _ = (ctx, root);
        false
    }
    /// See [`PluginDriver::excluded`].
    fn excluded(&self, cwd: &Path, top: &Path) -> Vec<String> {
        let _ = (cwd, top);
        Vec::new()
    }
}

/// Runs `<cli> <verb> <rest>` in the folder `dir` and returns the command (without `rest`) and how
/// it ended. `dir` is the Hub's work folder, but for a change of one project.
pub(super) async fn run_cli(
    cli: &dyn PluginCli,
    at: At<'_>,
    dir: &Path,
    verb: &[&str],
    rest: &[&OsStr],
) -> Result<(String, Finished), PluginError> {
    let kind = cli.kind();
    let exe = at
        .ctx
        .env
        .find_cli(kind)
        .ok_or_else(|| PluginError::new(&cli_not_found_hint(kind.executable())))?;
    make_work_folder(at.hub)?;
    let command = format!("{} {}", kind.executable(), verb.join(" "));
    let mut cmd = Command::new(exe);
    cmd.args(verb).args(rest).current_dir(dir);
    cli.set_env(&mut cmd, at.ctx.dir);
    // The time limit of the whole call is up first.
    let run = hub_platform::run_once(cmd, CHANGE_LIMIT, KEEP_BYTES)
        .await
        .map_err(|e| PluginError::new(&format!("couldn't run {command}: {e}")))?;
    if run.timed_out {
        return Err(too_slow(CHANGE_LIMIT));
    }
    Ok((command, run))
}

pub(super) fn make_work_folder(hub: Hub<'_>) -> Result<(), PluginError> {
    std::fs::create_dir_all(hub.work)
        .map_err(|e| PluginError::new(&format!("couldn't make {}: {e}", hub.work.display())))
}

/// The JSON a listing command printed: all of stdout is one value, over many lines.
pub(super) fn listed<T: serde::de::DeserializeOwned>(
    command: &str,
    run: &Finished,
) -> Result<T, PluginError> {
    if run.code != Some(0) {
        return Err(PluginError {
            message: message_of(run)
                .unwrap_or_else(|| format!("{command} failed without saying why")),
        });
    }
    serde_json::from_slice(&run.stdout).map_err(|_| {
        let text = String::from_utf8_lossy(&run.stdout);
        let first = text.lines().find(|line| !line.trim().is_empty());
        PluginError::new(&format!(
            "{command} did not print a list: {}",
            first.unwrap_or("(nothing)")
        ))
    })
}

/// `<name>@<marketplace>` in two; the name may hold an `@` itself.
pub(super) fn split_id(id: &str) -> (String, Option<String>) {
    match id.rsplit_once('@') {
        Some((name, marketplace)) => (name.to_string(), Some(marketplace.to_string())),
        None => (id.to_string(), None),
    }
}

/// Runs `work`, which reads or copies files, off the async threads.
pub(super) async fn reading<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, PluginError> + Send + 'static,
) -> Result<T, PluginError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|e| Err(PluginError::new(&e.to_string())))
}

/// What the marketplace of every Hub is called, before the part that tells Hubs apart.
const HUB_MARKET: &str = "alweice-hub-";

/// Whether `marketplace` is that of a Hub other than the one whose is `market`.
pub(super) fn is_other_hubs(marketplace: Option<&str>, market: &str) -> bool {
    marketplace.is_some_and(|m| m != market && m.starts_with(HUB_MARKET))
}

/// The id the Hub's plugin `name` has in an agent that tells plugins apart by marketplace.
pub(super) fn plugin_id(at: At<'_>, name: &str) -> String {
    format!("{name}@{}", at.hub.market)
}

/// Commands that fetch and start a server by themselves.
const RUNNERS: [&str; 4] = ["npx", "uvx", "bunx", "docker"];

/// Whether an agent other than Claude Code is known to load the MCP server with these settings:
/// one at an `http` address (also when no type is given) without headers or a command that makes
/// them, or one of [`RUNNERS`]. Neither may hold a `${`, which only Claude Code fills in, apart
/// from `filled_in`, which the agent does too. What has not been seen to work counts as not
/// working.
pub(super) fn known_to_load(server: &Value, filled_in: Option<&str>) -> bool {
    let has = |key: &str| server.get(key).is_some();
    let kind = match server.get("type") {
        Some(kind) => kind.as_str(),
        None if has("url") => Some("http"),
        None => Some("stdio"),
    };
    let shape = match kind {
        Some("http") => !has("headers") && !has("headersHelper"),
        Some("stdio") => server
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| RUNNERS.contains(&command)),
        _ => false,
    };
    let left = |text: &str| match filled_in {
        Some(known) => text.replace(known, "").contains("${"),
        None => text.contains("${"),
    };
    shape && !any_string(server, &left)
}

/// Whether `test` holds for any string in `value`, however deep.
fn any_string(value: &Value, test: &dyn Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => test(text),
        Value::Array(all) => all.iter().any(|v| any_string(v, test)),
        Value::Object(all) => all.values().any(|v| any_string(v, test)),
        _ => false,
    }
}

fn ours<'f>(found: &'f [Found], name: &str) -> Option<&'f Found> {
    found.iter().find(|p| p.ours && p.name == name)
}

fn is_on(found: &[Found], name: &str) -> bool {
    ours(found, name).is_some_and(|p| p.enabled)
}

/// Refuses when someone else's plugin called `name` is installed.
fn refuse_other(found: &[Found], name: &str) -> Result<(), PluginError> {
    let other = found.iter().find(|p| !p.ours && p.name == name);
    other.map_or(Ok(()), |other| Err(from_another_source(other)))
}

/// Refuses when someone else's plugin called `name` is installed and the Hub's is not. The case
/// of the names does not count: an agent can keep both in the same folder.
fn refuse_lone_other(found: &[Found], name: &str) -> Result<(), PluginError> {
    if ours(found, name).is_some() {
        return Ok(());
    }
    let is_other = |p: &&Found| !p.ours && p.name.to_lowercase() == name.to_lowercase();
    let other = found.iter().find(is_other);
    other.map_or(Ok(()), |other| Err(from_another_source(other)))
}

fn from_another_source(other: &Found) -> PluginError {
    let name = &other.name;
    let from = match &other.marketplace {
        Some(marketplace) => format!(" ({marketplace})"),
        None => String::new(),
    };
    PluginError::new(&format!(
        "a plugin named {name} from another source{from} is already installed"
    ))
}

async fn turn_on(
    cli: &dyn PluginCli,
    at: At<'_>,
    name: &str,
    reinstall: bool,
) -> Result<(), PluginError> {
    if reinstall || cli.one_per_name() {
        return install_and_turn_on(cli, at, name, reinstall).await;
    }
    // Each step can take seconds, and nearly always this one is enough.
    cli.enable(at, name).await?;
    let found = cli.list(at).await?;
    let own = ours(&found, name);
    // One that cannot be loaded is on too, when the store is not where the agent knows it.
    if own.is_some_and(|p| p.enabled && p.error.is_none()) {
        return Ok(());
    }
    let done = install_and_turn_on(cli, at, name, false).await;
    if done.is_err() && own.is_none() {
        // Claude Code notes that a plugin is on before it is installed.
        let _ = cli.disable(at, name).await;
    }
    done
}

async fn install_and_turn_on(
    cli: &dyn PluginCli,
    at: At<'_>,
    name: &str,
    reinstall: bool,
) -> Result<(), PluginError> {
    cli.add_store(at).await?;
    let found = cli.list(at).await?;
    let installed = ours(&found, name).is_some();
    refuse_lone_other(&found, name)?;
    if !reinstall && is_on(&found, name) {
        return Ok(());
    }
    if reinstall || !installed || cli.one_per_name() {
        let again = reinstall && installed;
        let ran = cli.install(at, name).await?;
        // Not every agent's list shows that the content is still the old one.
        if again && !ran.ok {
            return Err(ran.error());
        }
        if again || !ran.ok || !cli.one_per_name() {
            let found = cli.list(at).await?;
            if is_on(&found, name) {
                return Ok(());
            }
            if ours(&found, name).is_none() {
                return Err(ran.error());
            }
        }
    }
    let ran = cli.enable(at, name).await?;
    if is_on(&cli.list(at).await?, name) {
        Ok(())
    } else {
        Err(ran.error())
    }
}

async fn turn_off(cli: &dyn PluginCli, at: At<'_>, name: &str) -> Result<(), PluginError> {
    if !cli.one_per_name() {
        cli.disable(at, name).await?;
        let found = cli.list(at).await?;
        refuse_lone_other(&found, name)?;
        if !is_on(&found, name) {
            return Ok(());
        }
    }
    let found = cli.list(at).await?;
    refuse_lone_other(&found, name)?;
    if cli.one_per_name() {
        refuse_other(&found, name)?;
    }
    if !is_on(&found, name) {
        return Ok(());
    }
    let ran = cli.disable(at, name).await?;
    if is_on(&cli.list(at).await?, name) {
        Err(ran.error())
    } else {
        Ok(())
    }
}

async fn remove(cli: &dyn PluginCli, at: At<'_>, name: &str) -> Result<(), PluginError> {
    let found = cli.list(at).await?;
    if cli.one_per_name() {
        refuse_other(&found, name)?;
    }
    if ours(&found, name).is_none() {
        return Ok(());
    }
    let ran = cli.uninstall(at, name).await?;
    if ours(&cli.list(at).await?, name).is_some() {
        Err(ran.error())
    } else {
        Ok(())
    }
}

async fn install_copy(cli: &dyn PluginCli, at: At<'_>, name: &str) -> Result<(), PluginError> {
    cli.add_store(at).await?;
    let ran = cli.install(at, name).await?;
    let found = cli.list(at).await?;
    let done = match ours(&found, name) {
        Some(plugin) if cli.keeps_copy() => {
            let folder = at.hub.store.join("plugins").join(name);
            let wanted = reading(move || Ok(Marker::read(&folder))).await?;
            wanted.is_some() && plugin.packed == wanted
        }
        plugin => plugin.is_some(),
    };
    if done { Ok(()) } else { Err(ran.error()) }
}

async fn set_on(cli: &dyn PluginCli, at: At<'_>, name: &str, on: bool) -> Result<(), PluginError> {
    let is_so = |found: &[Found]| match ours(found, name) {
        Some(plugin) if on => plugin.enabled,
        Some(plugin) => !plugin.enabled && !cli.one_per_name(),
        None => !on,
    };
    let found = cli.list(at).await?;
    if cli.one_per_name() {
        refuse_other(&found, name)?;
    }
    if is_so(&found) {
        return Ok(());
    }
    if ours(&found, name).is_none() {
        return Err(PluginError::new(&format!(
            "the Hub's plugin {name} is not installed"
        )));
    }
    let ran = if on {
        cli.enable(at, name).await?
    } else {
        cli.disable(at, name).await?
    };
    if is_so(&cli.list(at).await?) {
        Ok(())
    } else {
        Err(ran.error())
    }
}

async fn remove_own(
    cli: &dyn PluginCli,
    at: At<'_>,
    name: &str,
    marketplace: &str,
) -> Result<(), PluginError> {
    if cli.one_per_name() {
        return Err(unsupported());
    }
    let is_there = |found: &[Found]| {
        let mut all = found.iter();
        all.any(|p| p.name == name && p.marketplace.as_deref() == Some(marketplace))
    };
    if !is_there(&cli.list(at).await?) {
        return Ok(());
    }
    let ran = cli.uninstall_own(at, name, marketplace).await?;
    if is_there(&cli.list(at).await?) {
        Err(ran.error())
    } else {
        Ok(())
    }
}

async fn remove_project_copy(
    cli: &dyn PluginCli,
    at: At<'_>,
    root: &Path,
    name: &str,
    marketplace: &str,
) -> Result<(), PluginError> {
    if cli.one_per_name() {
        return Err(unsupported());
    }
    let find = |copies: Vec<ProjectCopy>| {
        let is_it = |copy: &ProjectCopy| {
            copy.found.name == name && copy.found.marketplace.as_deref() == Some(marketplace)
        };
        copies.into_iter().find(is_it)
    };
    let Some(there) = find(cli.list_project(at, root).await?) else {
        return Ok(());
    };
    let ran = cli
        .uninstall_from_project(at, root, &there, marketplace)
        .await?;
    match find(cli.list_project(at, root).await?) {
        Some(_) => Err(ran.error()),
        None => Ok(()),
    }
}

fn too_slow(limit: Duration) -> PluginError {
    PluginError::new(&format!(
        "the agent's CLI did not finish within {} seconds",
        limit.as_secs()
    ))
}

/// `work`, or an error once `limit` has passed; the CLI it was running is ended then.
async fn within<T>(
    limit: Duration,
    work: impl Future<Output = Result<T, PluginError>>,
) -> Result<T, PluginError> {
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(too_slow(limit)))
}

/// The [`PluginDriver`] of a kind whose CLI is `C`.
pub(super) struct Driver<C>(pub C);

impl<C: PluginCli> PluginDriver for Driver<C> {
    fn usable(&self, mcp: &BTreeMap<String, Value>) -> bool {
        self.0.usable(mcp)
    }

    fn list<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
    ) -> BoxFuture<'a, Result<Vec<Found>, PluginError>> {
        Box::pin(within(LIST_LIMIT, self.0.list(At { ctx, hub })))
    }

    fn stamp(&self, ctx: AgentCtx<'_>) -> Option<Stamp> {
        self.0.stamp(ctx)
    }

    fn turn_on<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        reinstall: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = turn_on(&self.0, At { ctx, hub }, name, reinstall);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn turn_off<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = turn_off(&self.0, At { ctx, hub }, name);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn remove<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = remove(&self.0, At { ctx, hub }, name);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn keeps_copy(&self) -> bool {
        self.0.keeps_copy()
    }

    fn one_per_name(&self) -> bool {
        self.0.one_per_name()
    }

    fn install_copy<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = install_copy(&self.0, At { ctx, hub }, name);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn set_on<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        on: bool,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = set_on(&self.0, At { ctx, hub }, name, on);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn remove_own<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        marketplace: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = remove_own(&self.0, At { ctx, hub }, name, marketplace);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn list_project<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        root: &'a Path,
    ) -> BoxFuture<'a, Result<Vec<ProjectCopy>, PluginError>> {
        let work = self.0.list_project(At { ctx, hub }, root);
        Box::pin(within(LIST_LIMIT, work))
    }

    fn remove_project_copy<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        root: &'a Path,
        name: &'a str,
        marketplace: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = remove_project_copy(&self.0, At { ctx, hub }, root, name, marketplace);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn has_saved_data(&self, ctx: AgentCtx<'_>, name: &str, marketplace: &str) -> bool {
        self.0.has_saved_data(ctx, name, marketplace)
    }

    fn back_up<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        name: &'a str,
        to: &'a Path,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(within(CHANGE_LIMIT, self.0.back_up(ctx, name, to)))
    }

    fn version_in(&self, folder: &Path) -> Option<String> {
        self.0.version_in(folder)
    }

    fn put_back<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        hub: Hub<'a>,
        name: &'a str,
        from: &'a Path,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let work = self.0.put_back(At { ctx, hub }, name, from);
        Box::pin(within(CHANGE_LIMIT, work))
    }

    fn uses_folders(&self) -> bool {
        self.0.uses_folders()
    }

    fn convert(&self, dir: &Path, final_dir: &Path) -> Result<(), PluginError> {
        self.0.convert(dir, final_dir)
    }

    fn plan_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        self.0.plan_project(at, switches, before)
    }

    fn write_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        self.0.write_project(at, switches, before)
    }

    fn is_untrusted(&self, ctx: AgentCtx<'_>, root: &Path) -> bool {
        self.0.is_untrusted(ctx, root)
    }

    fn excluded(&self, cwd: &Path, top: &Path) -> Vec<String> {
        self.0.excluded(cwd, top)
    }
}
