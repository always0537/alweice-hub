//! Bringing the agents to what their `plugin_pending` rows say (ADR-55-4). Whatever cut an
//! earlier try off, the next one looks at the agent as it is now and does what is still missing;
//! a row goes once the agent is so. Nothing is repaired anywhere else.
//!
//! The Hub's plugin can also take the place of the user's own (ADR-55-2). The user has one that
//! works at every moment of that: their own goes once the Hub's is installed, or, in an agent
//! that cannot have both, is backed up before. A move that fails is taken back, and its row goes
//! then too.

use std::path::Path;
use std::sync::Arc;

use hub_agent::plugins::{Found, Marker};
use hub_agent::quota::mask;
use hub_agent::registry;

use super::agents::{Asked, Change, ask_agents, change};
use super::backups;
use super::list::in_store;
use super::own_copies::leaving;
use super::package::{self, Installed};
use super::pending::{self, Pending};
use super::service::{AgentFailure, Driver, Inner, TOO_LONG, remove_folder};
use crate::error::ApiError;

/// Why the plugin of another Hub is left alone.
pub(super) const OTHER_HUB: &str = "Installed by another Alweice Hub.";

/// Whether the agent keeps a copy of the Hub's plugin, `own`, that is not the one `packed` in the
/// store.
pub(super) fn is_old(driver: &Driver, own: &Found, packed: &Marker) -> bool {
    driver.get().keeps_copy() && own.packed.as_ref() != Some(packed)
}

/// [`settle`] for each of the agents with the ids `agents`, and once more at the end for those
/// it failed in: how it failed then. A move that was taken back starts again from the beginning.
pub(super) async fn settle_each(
    inner: &Arc<Inner>,
    agents: &[String],
    plugin: &str,
) -> Vec<AgentFailure> {
    let mut again = Vec::new();
    for agent in agents {
        let before = row_of(inner, agent, plugin).await;
        if let Err(failed) = settle(inner, agent, plugin).await {
            again.push((agent, before, failed));
        }
    }
    let mut failures = Vec::new();
    for (agent, before, failed) in again {
        let is_there = match before {
            Ok(Some(before)) => write_again(inner, &before).await,
            _ => Ok(()),
        };
        failures.extend(match is_there {
            Ok(()) => settle(inner, agent, plugin).await.err(),
            Err(_) => Some(failed),
        });
    }
    failures
}

async fn row_of(inner: &Inner, agent: &str, plugin: &str) -> Result<Option<Pending>, String> {
    let (id, name) = (agent.to_string(), plugin.to_string());
    let db = &inner.settings.db;
    db.call(move |c| pending::find(c, &id, &name)).await
}

/// Writes the row `before` of a move that was taken back again; one that is still there stays as
/// it is, and so does the backup.
async fn write_again(inner: &Arc<Inner>, before: &Pending) -> Result<(), String> {
    let Some(from) = &before.own else {
        return Ok(());
    };
    let (agent, name) = (&before.agent, &before.plugin);
    if row_of(inner, agent, name).await?.is_some() {
        return Ok(());
    }
    let asked = ask_one(inner, agent).await?;
    leaving(&asked, name, from).ok_or("it is not installed any more")?;
    let row = Pending {
        had_ours: asked.plugin(name, true).is_some(),
        error: None,
        ..before.clone()
    };
    if from.is_empty() {
        let backup = inner.backups().of(agent, name);
        let forgotten = inner.blocking(move || backups::forget(&backup)).await;
        forgotten.map_err(|e| e.message)??;
    }
    let db = &inner.settings.db;
    db.call(move |c| pending::add_move(c, &row)).await
}

/// Brings `plugin` in the agent with the id `agent` to what its row says, within
/// [`super::service::Settings::settle_limit`]. The row stays, with the reason, when it fails,
/// but for a move that was taken back; nothing is done without one. The store's index has to be
/// right. Poll this on a Tokio worker.
pub(super) async fn settle(
    inner: &Arc<Inner>,
    agent: &str,
    plugin: &str,
) -> Result<(), AgentFailure> {
    let db = &inner.settings.db;
    let (id, name) = (agent.to_string(), plugin.to_string());
    let read = db.call(move |c| Ok((pending::find(c, &id, &name)?, registry::records(c))));
    let failure = |name: String, message: String| AgentFailure {
        agent: agent.to_string(),
        name,
        message,
    };
    let internal = |e: String| inner.internal(e).message;
    let (row, records) = match read.await {
        Ok(read) => read,
        Err(e) => return Err(failure(agent.to_string(), internal(e))),
    };
    let Some(row) = row else {
        return Ok(());
    };
    let mut records = records.unwrap_or_default().into_iter();
    let name = records.find(|record| record.id == agent);
    let name = name.map(|record| record.name).unwrap_or_default();

    let done = tokio::time::timeout(inner.settings.settle_limit, bring(inner, &row)).await;
    let done = done.unwrap_or_else(|_| Err(TOO_LONG.to_string().into()));
    let kept = {
        let done = done.clone();
        db.call(move |c| match done {
            Ok(()) | Err(Stuck { is_off: true, .. }) => pending::done(c, &row.agent, &row.plugin),
            Err(Stuck { why, .. }) => pending::set_error(c, &row.agent, &row.plugin, &why),
        })
    };
    let kept = kept.await.map_err(internal);
    let done = done.map_err(|stuck| stuck.why);
    done.and(kept).map_err(|why| failure(name, why))
}

/// Why an agent is not as its row says.
#[derive(Debug, Clone)]
struct Stuck {
    why: String,
    /// Whether that is because the user's own copy stays, whole and alone: there is nothing left
    /// to do.
    is_off: bool,
}

impl Stuck {
    fn off(why: String) -> Stuck {
        Stuck { why, is_off: true }
    }
}

impl From<String> for Stuck {
    fn from(why: String) -> Stuck {
        Stuck { why, is_off: false }
    }
}

/// The agent with the id `id`, with its plugins; an error says why nobody can tell them.
pub(super) async fn ask_one(inner: &Arc<Inner>, id: &str) -> Result<Asked, String> {
    let asked = ask_agents(inner, Some(id)).await;
    let asked = asked.map_err(|e| inner.internal(e).message)?.pop();
    let agent = asked.ok_or("This agent can't be found.")?;
    if let Some(why) = agent.view.error {
        return Err(why);
    }
    if agent.driver.is_none() {
        return Err(agent.view.reason.unwrap_or_default());
    }
    Ok(agent)
}

/// Why the agent is not as `row` says.
async fn bring(inner: &Arc<Inner>, row: &Pending) -> Result<(), Stuck> {
    let agent = ask_one(inner, &row.agent).await?;
    let shelf = inner.read_shelf().await;
    let (store, name) = (inner.store(), row.plugin.clone());
    let there = inner.blocking(move || {
        let _shelf = shelf;
        in_store(&package::installed(&store), &name).cloned()
    });
    let there = there.await.map_err(|e| e.message)?;
    match (&row.own, &there) {
        (None, None) => Ok(()),
        (None, Some(there)) => Ok(update(inner, row, &agent, there).await?),
        (Some(from), there) if from.is_empty() => {
            replace_own(inner, row, &agent, there.as_ref()).await
        }
        (Some(from), there) => join_own(inner, row, from, &agent, there.as_ref()).await,
    }
}

fn driver_of(agent: &Asked) -> Result<&Driver, String> {
    let driver = agent.driver.as_ref();
    driver.ok_or_else(|| agent.view.reason.clone().unwrap_or_default())
}

/// Puts what the store has in the place of the Hub's copy.
async fn update(
    inner: &Arc<Inner>,
    row: &Pending,
    agent: &Asked,
    there: &Installed,
) -> Result<(), String> {
    let driver = driver_of(agent)?;
    let name = &there.marker.plugin;
    // Before the agent's own copy: a project can have the plugin on without one.
    if driver.get().uses_folders() {
        make_folder(inner, driver.clone(), name.clone()).await?;
    }
    let Some(own) = agent.plugin(name, true) else {
        return Ok(());
    };
    if is_old(driver, own, &there.marker) {
        change(inner, agent, name, Change::Copy).await?;
    }
    // The store can have got one that this agent cannot use while it was not there to be asked.
    let on = row.is_on && driver.get().usable(&there.mcp);
    change(inner, agent, name, Change::Set(on)).await
}

fn is_gone(name: &str) -> String {
    format!("{name} is not installed any more.")
}

/// Installs the Hub's copy beside the user's own from `from`, and then removes that.
async fn join_own(
    inner: &Arc<Inner>,
    row: &Pending,
    from: &str,
    agent: &Asked,
    there: Option<&Installed>,
) -> Result<(), Stuck> {
    let name = there.map_or(&row.plugin, |there| &there.marker.plugin);
    let is_own_there = leaving(agent, name, from).is_some();
    if there.is_none() && (row.had_ours || !is_own_there) {
        return Ok(());
    }
    if let Err(why) = have_ours(inner, row, agent, there, is_own_there).await {
        return Err(leave_out(inner, row, name, from, why).await);
    }
    Ok(change(inner, agent, name, Change::RemoveOwn(from)).await?)
}

/// Leaves the Hub's copy as the store has it, on or off, and sees that it is there.
async fn have_ours(
    inner: &Arc<Inner>,
    row: &Pending,
    agent: &Asked,
    there: Option<&Installed>,
    is_own_there: bool,
) -> Result<(), String> {
    let there = there.ok_or_else(|| is_gone(&row.plugin))?;
    let (driver, name) = (driver_of(agent)?, &there.marker.plugin);
    let is_usable = driver.get().usable(&there.mcp);
    if is_own_there && !is_usable {
        return Err(ApiError::agent_cant_use_plugin().message);
    }
    let ours = agent.plugin(name, true);
    if ours.is_none_or(|ours| is_old(driver, ours, &there.marker)) {
        change(inner, agent, name, Change::Copy).await?;
    }
    change(inner, agent, name, Change::Set(row.is_on && is_usable)).await?;
    // One that is not there counts as off.
    let now = ask_one(inner, &row.agent).await?;
    now.plugin(name, true)
        .map(|_| ())
        .ok_or_else(|| is_gone(name))
}

/// After the Hub's copy could not be made ready beside the user's own, for the reason `why`:
/// removes it again, when it was not there before.
async fn leave_out(
    inner: &Arc<Inner>,
    row: &Pending,
    name: &str,
    from: &str,
    why: String,
) -> Stuck {
    if row.had_ours {
        return why.into();
    }
    let Ok(agent) = ask_one(inner, &row.agent).await else {
        return why.into();
    };
    // The user can have removed it: then the Hub's is the only one.
    if leaving(&agent, name, from).is_none() {
        return why.into();
    }
    if agent.plugin(name, true).is_none() {
        return Stuck::off(why);
    }
    // Only what the agent says then counts.
    let _ = change(inner, &agent, name, Change::Remove).await;
    match ask_one(inner, &row.agent).await {
        Ok(now) if now.plugin(name, true).is_none() => Stuck::off(why),
        _ => why.into(),
    }
}

/// Installs the Hub's copy over the user's own, in an agent that has one plugin of a name. That is
/// backed up until the Hub's is there.
async fn replace_own(
    inner: &Arc<Inner>,
    row: &Pending,
    agent: &Asked,
    there: Option<&Installed>,
) -> Result<(), Stuck> {
    let name = there.map_or(&row.plugin, |there| &there.marker.plugin);
    let backup = inner.backups().of(&row.agent, name);
    let mut is_backed_up = has_backup(inner, &backup).await?;
    let ours = agent.plugin(name, true);
    let own = leaving(agent, name, "");
    if ours.is_none() && own.is_none() {
        // Over which neither the Hub's nor the backup may be installed.
        if agent.plugin(name, false).is_some() {
            return Err(OTHER_HUB.to_string().into());
        }
        if is_backed_up {
            return Err(put_back(inner, agent, name, &backup).await);
        }
        // Off is not installed there: the Hub's was, and nothing more is to be done.
        if !row.is_on || there.is_none() {
            return Ok(());
        }
    }
    if let Some(own) = own.filter(|_| is_backed_up) {
        match since_backup(inner, agent, own, &backup).await {
            Since::Same => {}
            Since::Broken => return Err(put_back(inner, agent, name, &backup).await),
            Since::Replaced if there.is_none() => return Ok(()),
            // The move starts again with this one, which needs the backup's place.
            Since::Replaced => {
                let old = backup.clone();
                let forgotten = inner.blocking(move || backups::forget(&old)).await;
                forgotten.map_err(|e| e.message)??;
                is_backed_up = false;
            }
        }
    }
    if there.is_none() && !is_backed_up {
        return Ok(());
    }

    let has_own = own.is_some() || is_backed_up;
    if let Err(why) = put_ours(inner, agent, there, name, &backup, has_own).await {
        return Err(give_back(inner, row, name, &backup, why).await);
    }
    delete_backup(inner, &backup).await;
    let is_usable = there.is_some_and(|there| {
        let driver = agent.driver.as_ref();
        driver.is_some_and(|driver| driver.get().usable(&there.mcp))
    });
    let on = row.is_on && is_usable;
    Ok(change(inner, agent, name, Change::Set(on)).await?)
}

/// Leaves the Hub's copy installed as the store has it, with the user's own in `backup`.
/// `has_own`: the user's own is in the agent or there already.
async fn put_ours(
    inner: &Arc<Inner>,
    agent: &Asked,
    there: Option<&Installed>,
    name: &str,
    backup: &Path,
    has_own: bool,
) -> Result<(), String> {
    let there = there.ok_or_else(|| is_gone(name))?;
    let driver = driver_of(agent)?;
    let ours = agent.plugin(name, true);
    if has_own && !driver.get().usable(&there.mcp) {
        return Err(ApiError::agent_cant_use_plugin().message);
    }
    if driver.get().uses_folders() {
        make_folder(inner, driver.clone(), name.to_string()).await?;
    }
    if ours.is_some_and(|ours| !is_old(driver, ours, &there.marker)) {
        return Ok(());
    }
    if leaving(agent, name, "").is_some() {
        change(inner, agent, name, Change::BackUp(backup)).await?;
    }
    change(inner, agent, name, Change::Copy).await
}

/// After the Hub's copy could not be installed over the user's own, for the reason `why`: leaves
/// the user's own there, from `backup` unless it is still whole.
async fn give_back(
    inner: &Arc<Inner>,
    row: &Pending,
    name: &str,
    backup: &Path,
    why: String,
) -> Stuck {
    // One whose plugins cannot be read has none here, and can be changed all the same.
    let asked = ask_agents(inner, Some(&row.agent)).await;
    let Some(now) = asked.ok().and_then(|mut asked| asked.pop()) else {
        return why.into();
    };
    let own = leaving(&now, name, "");
    match has_backup(inner, backup).await {
        Ok(true) => {}
        // Nothing was installed without one.
        Ok(false) if own.is_some() => return Stuck::off(why),
        _ => return why.into(),
    }
    // What is not the same was broken just now, whatever its version.
    if let Some(own) = own
        && since_backup(inner, &now, own, backup).await == Since::Same
    {
        delete_backup(inner, backup).await;
        return Stuck::off(why);
    }
    match change(inner, &now, name, Change::PutBack(backup)).await {
        Ok(()) => {
            delete_backup(inner, backup).await;
            Stuck::off(why)
        }
        Err(e) => format!("{why}; your own copy couldn't be put back: {e}").into(),
    }
}

/// Goes on with a move that broke the user's own copy: puts that back from `backup`, and no more.
async fn put_back(inner: &Arc<Inner>, agent: &Asked, name: &str, backup: &Path) -> Stuck {
    match change(inner, agent, name, Change::PutBack(backup)).await {
        Ok(()) => {
            delete_backup(inner, backup).await;
            Stuck::off("Your own copy was put back.".to_string())
        }
        Err(e) => format!("Your own copy couldn't be put back: {e}").into(),
    }
}

pub(super) async fn has_backup(inner: &Inner, backup: &Path) -> Result<bool, String> {
    let backup = backup.to_path_buf();
    let is_there = inner.blocking(move || backups::is_there(&backup)).await;
    is_there.map_err(|e| e.message)
}

/// Nobody needs it any more. One that cannot be deleted stays until the plugin is moved again.
pub(super) async fn delete_backup(inner: &Inner, backup: &Path) {
    let backup = backup.to_path_buf();
    let deleted = inner.blocking(move || backups::delete(&backup)).await;
    if let Ok(Err(e)) = deleted {
        let line = format!(
            "plugins: a backup can't be deleted: {}",
            mask(&e.to_string())
        );
        inner.settings.log.error(&line);
    }
}

/// What became of the user's own copy since it was backed up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Since {
    Same,
    /// The user installed another version.
    Replaced,
    /// Or nobody can tell.
    Broken,
}

/// What `own` in the agent is by now, next to its `backup`. Only the agent's driver knows where
/// it is, so it is copied to be looked at.
pub(super) async fn since_backup(
    inner: &Inner,
    agent: &Asked,
    own: &Found,
    backup: &Path,
) -> Since {
    let Some(driver) = agent.driver.clone() else {
        return Since::Broken;
    };
    let now = backups::beside(backup);
    let copied = change(inner, agent, &own.name, Change::BackUp(&now)).await;
    let (backup, listed) = (backup.to_path_buf(), own.version.clone());
    let since = inner.blocking(move || {
        let is_same = copied.is_ok() && backups::are_alike(&backup, &now);
        let version = match copied {
            Ok(()) => driver.get().version_in(&now),
            Err(_) => listed,
        };
        let backed_up = driver.get().version_in(&backup);
        let _ = remove_folder(&now);
        if is_same {
            Since::Same
        } else if version.is_some() && backed_up.is_some() && version != backed_up {
            Since::Replaced
        } else {
            Since::Broken
        }
    });
    since.await.unwrap_or(Since::Broken)
}

/// Makes the folder that turns the plugin on for a project from what the store holds now, unless
/// it is.
async fn make_folder(inner: &Arc<Inner>, driver: Driver, name: String) -> Result<(), String> {
    let shelf = inner.write_shelf().await;
    let folders = inner.switch_folders();
    let made = inner.blocking(move || {
        let _shelf = shelf;
        match folders.is_current(&name) {
            true => Ok(()),
            false => folders.make_on(&name, driver.get()),
        }
    });
    made.await.map_err(|e| e.message)?.map_err(|why| mask(&why))
}
