//! Installing a marketplace's plugin, switching it in one agent and removing it again: whether a
//! request is taken, and the job that does it.
//!
//! A plugin is installed once it is in the store ([`package`]); an agent that then fails is a
//! switch that is off, and does not undo it. Nothing here writes an agent's files: that is for
//! the drivers ([`super::agents`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hub_agent::plugins::Marker;
use hub_agent::quota::mask;
use hub_agent::registry;
use rusqlite::Connection;

use super::agents::{Asked, Change, agents, ask_agents, ask_to_remove, change};
use super::folder::same_name;
use super::inspect::{Found, inspect};
use super::list::{
    Checked, Install, State, content_of, folder_of, in_store, installable, look, rfc3339, state,
};
use super::market::{Entry, Source, read_marketplace};
use super::marketplaces::{self, Row};
use super::own_copies::leaving;
use super::package::{self, Installed};
use super::pending;
use super::projects;
use super::removals::{self, refuse_marked};
use super::service::{AgentFailure, Failure, Inner, Plugins, Refused, Run, Task};
use super::settings;
use super::settle::{OTHER_HUB, Since, ask_one, delete_backup, has_backup, since_backup};
use crate::error::ApiError;
use crate::ids::new_hex_id;

impl Plugins {
    /// Starts installing `plugin` of the marketplace with the id `marketplace`; the id of the
    /// job. One that is being removed is kept instead. Poll this on a Tokio worker: it runs the
    /// agents' CLIs.
    pub(crate) async fn install(
        &self,
        marketplace: String,
        plugin: String,
    ) -> Result<String, Refused> {
        // First: its marketplace may not offer it any more.
        if let Some(job) = self.keep(&marketplace, &plugin).await? {
            return Ok(job);
        }
        let shelf = self.0.read_shelf().await;
        let inner = self.0.clone();
        let found = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            let Some((row, entry)) = find_entry(&inner, &marketplace, &plugin)? else {
                return Ok(None);
            };
            let check = check_of(&inner, &row, &entry)?;
            let content = content_of(&inner, &row, &entry, check.as_ref());
            let installed = package::installed(&inner.store());
            let holder = in_store(&installed, &entry.name).map(|p| p.marker.marketplace.clone());
            Ok::<_, String>(Some((row.id, entry, content, holder)))
        });
        let found = found.await.map_err(|e| Refused::Internal(e.to_string()))?;
        let Some((marketplace, entry, content, holder)) = found.map_err(Refused::Internal)? else {
            return Err(Refused::NotFound);
        };

        let is_own = holder.as_ref() == Some(&marketplace);
        let task = Task::Install {
            marketplace,
            plugin: entry.name.clone(),
            is_far: matches!(entry.source, Source::Git { .. }),
        };
        if let Some(job) = self.unfinished(&task) {
            return Ok(job);
        }
        if is_own {
            return Err(Refused::AlreadyInstalled);
        }
        match installable(&content, holder.is_some()) {
            // What cannot be known before it is downloaded is for the job to say.
            Install::Yes | Install::Unchecked => {}
            Install::SameName => return Err(Refused::SameName),
            _ => return Err(Refused::CantInstall),
        }
        let mcp = content.as_ref().ok().map(|content| &content.mcp);
        let asked = ask_agents(&self.0, None).await;
        let asked = asked.map_err(Refused::Internal)?;
        if !asked.iter().any(|agent| agent.can_take(&entry.name, mcp)) {
            return Err(Refused::NoAgents);
        }
        self.enqueue(task)
    }

    /// Starts turning the installed plugin `name` on or off in the agent with the id `agent`;
    /// the id of the job. Asks no agent.
    pub(crate) async fn switch(
        &self,
        name: String,
        agent: String,
        on: bool,
    ) -> Result<String, Refused> {
        // Before anything else is waited for: of presses close together the last one has to be
        // the last job.
        let _turn = self.0.turn_of(&agent).lock_owned().await;
        let Marker {
            plugin: name,
            marketplace,
            ..
        } = self.installed_plugin(name).await?.marker;
        refuse_marked(&self.0, &name).await?;
        let records = self.0.settings.db.call(|c| Ok(registry::records(c))).await;
        let records = records.map_err(Refused::Internal)?;
        let records = records.map_err(|e| Refused::Internal(e.to_string()))?;
        if !records.iter().any(|record| record.id == agent) {
            return Err(Refused::NotFound);
        }
        self.enqueue(Task::Switch {
            marketplace,
            plugin: name,
            agent,
            on,
        })
    }

    /// Marks the installed plugin `name` as one to be removed, and starts removing it from every
    /// agent and the store; the id of the job.
    pub(crate) async fn uninstall(&self, name: String) -> Result<String, Refused> {
        // Held until it is marked: a job before this one can take the plugin out of the store, and
        // the mark would be left without one.
        let shelf = self.0.read_shelf().await;
        let inner = self.0.clone();
        let marked = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            let installed = package::installed(&inner.store());
            let Some(there) = in_store(&installed, &name) else {
                return Ok(None);
            };
            let db = &inner.settings.db;
            db.call_blocking(|c| removals::mark(c, &there.marker.plugin))?;
            Ok::<_, String>(Some(there.marker.clone()))
        });
        let marked = marked.await.map_err(|e| Refused::Internal(e.to_string()))?;
        let marker = marked.map_err(Refused::Internal)?;
        let Marker {
            plugin,
            marketplace,
            ..
        } = marker.ok_or(Refused::NotFound)?;
        self.enqueue(Task::Remove {
            marketplace,
            plugin,
        })
    }

    /// The plugin `name` as the store has it.
    pub(super) async fn installed_plugin(&self, name: String) -> Result<Installed, Refused> {
        let shelf = self.0.read_shelf().await;
        let store = self.0.store();
        let found = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            in_store(&package::installed(&store), &name).cloned()
        });
        let found = found.await.map_err(|e| Refused::Internal(e.to_string()))?;
        found.ok_or(Refused::NotFound)
    }
}

/// The marketplace with the id `marketplace` and its plugin called `plugin`; `None` when either
/// is not there. Blocks.
pub(super) fn find_entry(
    inner: &Inner,
    marketplace: &str,
    plugin: &str,
) -> Result<Option<(Row, Entry)>, String> {
    let rows = inner.settings.db.call_blocking(|c| marketplaces::rows(c))?;
    let Some(row) = rows.into_iter().find(|row| row.id == marketplace) else {
        return Ok(None);
    };
    // One that cannot be read offers nothing; the list says why.
    let offered = read_marketplace(&inner.marketplaces().join(&row.id));
    let entry = offered.ok().and_then(|offered| {
        let mut plugins = offered.plugins.into_iter();
        plugins.find(|entry| same_name(&entry.name, plugin))
    });
    Ok(entry.map(|entry| (row, entry)))
}

/// What was found in the plugin `entry` of the marketplace `row` the last time it was downloaded,
/// when it is kept elsewhere. Blocks.
pub(super) fn check_of(inner: &Inner, row: &Row, entry: &Entry) -> Result<Option<Checked>, String> {
    let mut checks = inner
        .settings
        .db
        .call_blocking(|c| marketplaces::checks(c))?;
    let of_row = checks.remove(&row.id);
    Ok(of_row.and_then(|mut checks| checks.remove(&entry.name)))
}

/// A plugin a job is about to pack, with its files on this machine.
pub(super) struct Ready {
    /// As they were when it was looked into.
    pub row: Row,
    pub entry: Entry,
    pub dir: PathBuf,
    pub found: Arc<Found>,
    /// Of the repository the files are in.
    pub commit: String,
}

/// The job that installs `plugin` of the marketplace with the id `marketplace`.
pub(super) async fn install(run: &Run, marketplace: &str, plugin: &str) -> Result<(), Failure> {
    let inner = &run.inner;
    let (name, takers) = loop {
        let Some(ready) = prepare(run, marketplace, plugin).await? else {
            return Ok(());
        };
        run.installing();
        let asked = ask_agents(inner, None).await;
        let asked = asked.map_err(|e| inner.internal(e))?;
        let shelf = inner.write_shelf().await;
        let packer = inner.clone();
        let packed = inner.blocking(move || {
            let _shelf = shelf;
            install_in_store(&packer, ready, asked)
        });
        if let Some(packed) = packed.await?? {
            break packed;
        }
    };

    // Packing has just written the store's index, which the agents read.
    let mut failures = Vec::new();
    for agent in &takers {
        match change(inner, agent, &name, Change::Install).await {
            Ok(()) => keep_setting(inner, &agent.view.id, &name, true).await?,
            Err(message) => failures.push(failure(agent, message)),
        }
    }
    Failure::in_agents(failures)
}

/// Packs the plugin; its name, and which of the agents `asked` are to have it. `None` when it has
/// to be prepared again. Nothing has changed after an error. Blocks, with the shelf held for
/// writing.
fn install_in_store(
    inner: &Inner,
    ready: Ready,
    mut asked: Vec<Asked>,
) -> Result<Option<(String, Vec<Asked>)>, Failure> {
    let Some(ready) = as_it_is_now(inner, ready)? else {
        return Ok(None);
    };
    let name = ready.entry.name.clone();
    asked.retain(|agent| agent.can_take(&name, Some(&ready.found.mcp)));
    if asked.is_empty() {
        return Err(ApiError::no_agents_for_plugin().into());
    }
    // What an earlier plugin of this name left: every project starts with the default.
    let db = &inner.settings.db;
    db.call_blocking(|c| forget(c, &name))
        .map_err(|e| inner.internal(e))?;
    pack_with_folders(inner, ready).map_err(|why| because(&why))?;
    Ok(Some((name, asked)))
}

/// Packs the plugin, and makes its folders for the projects. Blocks, with the shelf held for
/// writing.
pub(super) fn pack_with_folders(inner: &Inner, ready: Ready) -> Result<(), String> {
    let name = ready.entry.name.clone();
    pack(inner, ready)?;
    // The plugin is installed all the same: they are made again when they are needed.
    let made = inner.folder_driver().and_then(|driver| match driver {
        Some(driver) => inner.switch_folders().make(&name, driver.get()),
        None => Ok(()),
    });
    if let Err(why) = made {
        let line = format!("plugins: {}", mask(&why));
        inner.settings.log.error(&line);
    }
    Ok(())
}

/// `ready`, or what the marketplace has in its place when it was downloaded again since; `None`
/// when that has to be downloaded first. An error says why it cannot be packed any more. Call it
/// right before packing, with the shelf held for writing the whole time: a check can put another
/// commit there at any moment. Blocks.
pub(super) fn as_it_is_now(inner: &Inner, ready: Ready) -> Result<Option<Ready>, Failure> {
    let name = &ready.entry.name;
    let found = find_entry(inner, &ready.row.id, name).map_err(|e| inner.internal(e))?;
    let (row, entry) = found.ok_or_else(|| not_offered(name))?;
    if row.commit == ready.row.commit {
        return Ok(Some(ready));
    }
    match &entry.source {
        Source::Unsupported => Err(ApiError::cant_install_plugin().into()),
        Source::Path(path) => {
            let dir = folder_of(&inner.marketplaces().join(&row.id), path);
            in_marketplace(inner, row, entry, dir).map(Some)
        }
        Source::Git { .. } if entry == ready.entry => Ok(Some(Ready { row, ..ready })),
        Source::Git { .. } => Ok(None),
    }
}

/// The plugin `entry` in `dir`, a folder of the marketplace `row` itself. Blocks.
fn in_marketplace(inner: &Inner, row: Row, entry: Entry, dir: PathBuf) -> Result<Ready, Failure> {
    let found = look(inner, &row, &dir, &entry).map_err(|why| because(&why))?;
    if !found.can_install() {
        return Err(ApiError::cant_install_plugin().into());
    }
    let commit = row.commit.clone();
    Ok(Ready {
        row,
        entry,
        dir,
        found,
        commit,
    })
}

pub(super) fn not_offered(plugin: &str) -> Failure {
    because(&format!("{plugin} is not in its marketplace."))
}

/// The job that turns the installed plugin `plugin` on or off in the agent with the id `agent`.
pub(super) async fn switch(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    agent: &str,
    on: bool,
) -> Result<(), Failure> {
    let inner = &run.inner;
    // What is gone since the job was asked for is as good as off.
    let gone = |what: &str| match on {
        true => Err(because(what)),
        false => Ok(()),
    };
    let Some(there) = installed_from(inner, marketplace, plugin).await? else {
        return gone(&format!("{plugin} is not installed any more."));
    };
    let found = agents(inner, Some(agent)).await;
    let Some(agent) = found.map_err(|e| inner.internal(e))?.pop() else {
        return gone("This agent is not in the Hub any more.");
    };
    if on {
        // An update since the job was asked for can have brought another server.
        let mut driver = agent.driver.iter();
        if driver.any(|driver| !driver.get().usable(&there.mcp)) {
            let why = ApiError::agent_cant_use_plugin().message;
            return Failure::in_agents(vec![failure(&agent, why)]);
        }
        rebuild_index(inner).await?;
    }
    let to = if on { Change::On } else { Change::Off };
    let Err(why) = change(inner, &agent, plugin, to).await else {
        return keep_setting(inner, &agent.view.id, plugin, on).await;
    };
    let why = match is_outside(inner, &agent.view.id, &there).await {
        true => ApiError::plugin_outside().message,
        false => why,
    };
    Failure::in_agents(vec![failure(&agent, why)])
}

/// After the agent with the id `agent` was changed to it, and never before: a job that fails leaves
/// what was set.
async fn keep_setting(inner: &Inner, agent: &str, plugin: &str, on: bool) -> Result<(), Failure> {
    let (agent, plugin) = (agent.to_string(), plugin.to_string());
    let db = &inner.settings.db;
    let kept = db
        .call(move |c| settings::set(c, &agent, &plugin, on))
        .await;
    kept.map_err(|e| inner.internal(e))
}

/// Whether the agent with the id `agent` has someone else's plugin in the place of `there`.
async fn is_outside(inner: &Arc<Inner>, agent: &str, there: &Installed) -> bool {
    let asked = ask_agents(inner, Some(agent)).await;
    let asked = asked.ok().and_then(|mut asked| asked.pop());
    asked.is_some_and(|asked| {
        let state = state(&asked, &there.marker.plugin, true, true, Some(&there.mcp));
        matches!(state, State::OutsideOn | State::OutsideOff)
    })
}

/// Before an agent reads the store.
pub(super) async fn rebuild_index(inner: &Inner) -> Result<(), Failure> {
    let shelf = inner.write_shelf().await;
    let (store, market) = (inner.store(), inner.market.clone());
    let rebuilt = inner.blocking(move || {
        let _shelf = shelf;
        package::rebuild_index(&store, &market)
    });
    rebuilt.await?.map_err(|why| because(&why))
}

/// The job that removes the installed plugin `plugin`. It leaves the store last, once no agent
/// has it: some read it there. After a failure the user can try again; until then its mark keeps
/// it from being put back. Does nothing without the mark.
pub(super) async fn remove(run: &Run, marketplace: &str, plugin: &str) -> Result<(), Failure> {
    let inner = &run.inner;
    if installed_from(inner, marketplace, plugin).await?.is_none() {
        return Ok(());
    }
    if inner.settings.agent_env.is_none() {
        return Err(because("The agents cannot be found without a home folder."));
    }
    let name = plugin.to_string();
    let read = inner.settings.db.call(move |c| {
        let is_marked = removals::is_marked(c, &name)?;
        if is_marked {
            // A job that ran when it was marked can have written more.
            pending::forget_but_moves(c, &name)?;
        }
        Ok((is_marked, pending::of_plugin(c, &name)?))
    });
    let (is_marked, mut left) = read.await.map_err(|e| inner.internal(e))?;
    if !is_marked {
        return Ok(());
    }
    let asked = ask_to_remove(inner).await;
    let mut failures = Vec::new();
    for agent in asked.map_err(|e| inner.internal(e))? {
        let id = &agent.view.id;
        let is_moving = left.iter().any(|row| row.agent == *id);
        left.retain(|row| row.agent != *id);
        if let Err(message) = remove_from(inner, &agent, plugin, is_moving).await {
            failures.push(failure(&agent, message));
        }
    }
    // Those whose folder is gone: a backup can be the only copy there is.
    for row in left {
        let is_backed_up = has_backup(inner, &inner.backups().of(&row.agent, plugin)).await;
        if is_backed_up.unwrap_or(true) {
            let found = agents(inner, Some(&row.agent)).await;
            let found = found.map_err(|e| inner.internal(e))?;
            let why = "Your own copy can't be put back.";
            failures.extend(found.iter().map(|agent| failure(agent, why.to_string())));
        } else if let Err(why) = call_off(inner, &row.agent, plugin).await {
            return Err(because(&why));
        }
    }
    Failure::in_agents(failures)?;

    let shelf = inner.write_shelf().await;
    let remover = inner.clone();
    let (plugin, changed) = (plugin.to_string(), run.changed.clone());
    let unpacked = inner.blocking(move || {
        let _shelf = shelf;
        take_out(&remover, &plugin)?;
        changed.store(true, Ordering::SeqCst);
        Ok::<_, String>(())
    });
    unpacked.await?.map_err(|why| because(&why))
}

/// Leaves `plugin` not installed in `agent`. `is_moving`: the Hub's was to take the place of the
/// user's own there, which comes back first when it is backed up.
async fn remove_from(
    inner: &Arc<Inner>,
    agent: &Asked,
    plugin: &str,
    is_moving: bool,
) -> Result<(), String> {
    let id = &agent.view.id;
    let backup = inner.backups().of(id, plugin);
    let is_backed_up = is_moving && has_backup(inner, &backup).await?;
    // Before anything can fail: the next start would move it after all, and remove the user's own.
    if is_moving && !is_backed_up {
        call_off(inner, id, plugin).await?;
    }
    if let Some(message) = &agent.view.error {
        return Err(message.clone());
    }
    let mut now = None;
    if is_backed_up {
        let since = match leaving(agent, plugin, "") {
            Some(own) => since_backup(inner, agent, own, &backup).await,
            // The backup would go over it.
            None if agent.plugin(plugin, false).is_some() => return Err(OTHER_HUB.to_string()),
            None => Since::Broken,
        };
        if since == Since::Broken {
            change(inner, agent, plugin, Change::PutBack(&backup)).await?;
        }
        // Before the backup goes, for the same reason.
        call_off(inner, id, plugin).await?;
        // One the user has another version of is theirs to keep: nobody is there to be asked.
        if since != Since::Replaced {
            delete_backup(inner, &backup).await;
        }
        now = Some(ask_one(inner, id).await?);
    }
    let agent = now.as_ref().unwrap_or(agent);
    // Nobody can ask one of a kind this version does not have.
    if agent.driver.is_some() && agent.plugin(plugin, true).is_none() {
        return Ok(());
    }
    change(inner, agent, plugin, Change::Remove).await
}

/// Forgets that `plugin` is to be moved in the agent with the id `agent`.
async fn call_off(inner: &Inner, agent: &str, plugin: &str) -> Result<(), String> {
    let (agent, plugin) = (agent.to_string(), plugin.to_string());
    let db = &inner.settings.db;
    let done = db.call(move |c| pending::done(c, &agent, &plugin)).await;
    done.map_err(|e| inner.internal(e).message)
}

/// Takes `plugin` out of the store, with all that is set for it. Blocks, with the shelf held for
/// writing.
pub(super) fn take_out(inner: &Inner, plugin: &str) -> Result<(), String> {
    package::unpackage(&inner.store(), &inner.market, plugin)?;
    // The plugin is gone all the same; installing one of this name forgets them again.
    let db = &inner.settings.db;
    if let Err(e) = db.call_blocking(|c| forget(c, plugin)) {
        let line = format!("Couldn't forget what was set for {plugin}: {e}");
        inner.settings.log.error(&line);
    }
    inner.switch_folders().remove(plugin);
    Ok(())
}

/// Forgets what is set for the agents and the projects, what the agents were still to become, and
/// that it was to be removed.
fn forget(c: &mut Connection, plugin: &str) -> rusqlite::Result<()> {
    let tx = c.transaction()?;
    projects::forget(&tx, plugin)?;
    settings::forget(&tx, plugin)?;
    pending::forget(&tx, plugin)?;
    removals::forget(&tx, plugin)?;
    tx.commit()
}

/// The installed `plugin` of the marketplace with the id `marketplace`. Blocks.
pub(super) fn installed_here(
    inner: &Inner,
    marketplace: &str,
    plugin: &str,
) -> Result<Installed, Failure> {
    in_store(&package::installed(&inner.store()), plugin)
        .filter(|own| own.marker.marketplace == marketplace)
        .cloned()
        .ok_or_else(|| because(&format!("{plugin} is not installed any more.")))
}

/// `plugin` as the store has it, when that is from the marketplace with the id `marketplace`.
pub(super) async fn installed_from(
    inner: &Inner,
    marketplace: &str,
    plugin: &str,
) -> Result<Option<Installed>, Failure> {
    let shelf = inner.read_shelf().await;
    let store = inner.store();
    let installed = inner.blocking(move || {
        let _shelf = shelf;
        package::installed(&store)
    });
    let installed = installed.await?;
    let there = in_store(&installed, plugin);
    Ok(there
        .filter(|there| there.marker.marketplace == marketplace)
        .cloned())
}

pub(super) fn failure(agent: &Asked, message: String) -> AgentFailure {
    AgentFailure {
        agent: agent.view.id.clone(),
        name: agent.view.name.clone(),
        message,
    }
}

/// `INTERNAL` with a reason the user can do something about.
pub(super) fn because(why: &str) -> Failure {
    Failure::new("INTERNAL", why)
}

/// What a job is to pack.
pub(super) enum Wanted {
    Here(Ready),
    /// It has to be downloaded first.
    Far(Row, Entry),
}

/// `plugin` of the marketplace with the id `marketplace`, ready to be packed; `None` when it has
/// been installed since the job was asked for.
pub(super) async fn prepare(
    run: &Run,
    marketplace: &str,
    plugin: &str,
) -> Result<Option<Ready>, Failure> {
    let inner = &run.inner;
    let shelf = inner.read_shelf().await;
    let reader = inner.clone();
    let (marketplace, plugin) = (marketplace.to_string(), plugin.to_string());
    let wanted = inner.blocking(move || {
        let _shelf = shelf;
        look_up(&reader, &marketplace, &plugin)
    });
    Ok(match wanted.await?? {
        None => None,
        Some(Wanted::Here(ready)) => Some(ready),
        Some(Wanted::Far(row, entry)) => {
            let name = entry.name.clone();
            Some(download(run, row, entry, &name).await?)
        }
    })
}

/// Blocks.
fn look_up(inner: &Inner, marketplace: &str, plugin: &str) -> Result<Option<Wanted>, Failure> {
    // First: its marketplace may not offer an installed one any more.
    let installed = package::installed(&inner.store());
    if in_store(&installed, plugin).is_some_and(|there| there.marker.marketplace == marketplace) {
        return Ok(None);
    }
    let found = find_entry(inner, marketplace, plugin).map_err(|e| inner.internal(e))?;
    let (row, entry) = found.ok_or_else(|| not_offered(plugin))?;
    match in_store(&installed, &entry.name) {
        Some(_) => Err(ApiError::plugin_same_name().into()),
        None => wanted(inner, row, entry).map(Some),
    }
}

/// The plugin `entry` of the marketplace `row`, looked into when it is there. Blocks.
pub(super) fn wanted(inner: &Inner, row: Row, entry: Entry) -> Result<Wanted, Failure> {
    match &entry.source {
        Source::Unsupported => Err(ApiError::cant_install_plugin().into()),
        Source::Git { .. } => Ok(Wanted::Far(row, entry)),
        Source::Path(path) => {
            let dir = folder_of(&inner.marketplaces().join(&row.id), path);
            in_marketplace(inner, row, entry, dir).map(Wanted::Here)
        }
    }
}

/// Downloads the plugin `entry`, which is installed as `name` or will be.
pub(super) async fn download(
    run: &Run,
    row: Row,
    entry: Entry,
    name: &str,
) -> Result<Ready, Failure> {
    run.downloading();
    let kept = Arc::default();
    let Downloaded { dir, found, commit } =
        look_elsewhere(&run.inner, &row, &entry, name, &run.work, &kept).await?;
    if !found.can_install() {
        return Err(ApiError::cant_install_plugin().into());
    }
    Ok(Ready {
        row,
        entry,
        dir,
        found: Arc::new(found),
        commit,
    })
}

/// A plugin that is kept outside its marketplace.
pub(super) struct Downloaded {
    dir: PathBuf,
    found: Found,
    /// Of its own repository.
    commit: String,
}

/// Downloads the plugin `entry` of the marketplace `row` from the repository it is in to a new
/// folder in `work`, and keeps what was found in it for the list, also when it cannot be
/// installed; `kept` is set then. `name` is the one it is installed under, or will be.
pub(super) async fn look_elsewhere(
    inner: &Arc<Inner>,
    row: &Row,
    entry: &Entry,
    name: &str,
    work: &Path,
    kept: &Arc<AtomicBool>,
) -> Result<Downloaded, Failure> {
    let Source::Git { url, path, rev } = &entry.source else {
        return Err(ApiError::cant_install_plugin().into());
    };
    // A job can come here twice.
    let repo = work.join(new_hex_id());
    let commit = marketplaces::download(inner, url, rev.as_ref(), &repo, work).await?;
    let dir = folder_of(&repo, path.as_deref().unwrap_or_default());

    let (id, at, name) = (row.id.clone(), row.commit.clone(), name.to_string());
    let (looker, entry, kept) = (inner.clone(), entry.clone(), kept.clone());
    let looked = inner.blocking(move || {
        // It could be downloaded, whatever is in it.
        looker.lock().checks.forget_errors(&id, Some(&name));
        let found = match inspect(&dir, &entry) {
            Ok(found) => found,
            Err(why) => return Ok(Err(why)),
        };
        let check = Checked::new(&dir, &entry, &name, &found, commit.clone());
        let db = &looker.settings.db;
        db.call_blocking(|c| marketplaces::keep_check(c, &id, &entry.name, &at, &check))?;
        kept.store(true, Ordering::SeqCst);
        Ok::<_, String>(Ok(Downloaded { dir, found, commit }))
    });
    let looked = looked.await?.map_err(|e| inner.internal(e))?;
    looked.map_err(|why| because(&why))
}

/// The marker of `ready`, installed as `name`, but for the id of its content.
pub(super) fn origin(inner: &Inner, ready: &Ready, name: &str) -> Marker {
    Marker {
        plugin: name.to_string(),
        marketplace: ready.row.id.clone(),
        marketplace_name: ready.row.name.clone(),
        commit: ready.commit.clone(),
        packed_at: rfc3339(inner.settings.clock.now()),
        hub: inner.hub_id.clone(),
        content: None,
    }
}

/// Blocks.
fn pack(inner: &Inner, ready: Ready) -> Result<(), String> {
    let origin = origin(inner, &ready, &ready.entry.name);
    package::package(
        &ready.dir,
        &ready.entry,
        &ready.found,
        &inner.store(),
        &inner.market,
        &origin,
    )
}
