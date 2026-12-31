use std::path::Path;
use std::sync::Arc;

use hub_agent_base::plugins::{Found, Marker};
use hub_agent_base::quota::mask;
use hub_agent_base::registry;

use super::agents::{Asked, Change, ask_agents, change};
use super::backups;
use super::errors;
use super::list::in_store;
use super::own_copies::leaving;
use super::package::{self, Installed};
use super::pending::{self, Pending};
use super::removals;
use super::service::{AgentFailure, Driver, Inner, TOO_LONG, remove_folder};
use super::settings;

pub(super) const OTHER_HUB: &str = "Installed by another Alweice Hub.";

pub(super) fn is_old(driver: &Driver, own: &Found, packed: &Marker) -> bool {
    driver.get().keeps_copy() && own.packed.as_ref() != Some(packed)
}

pub(super) async fn settle_each(
    inner: &Arc<Inner>,
    agents: &[String],
    plugin: &str,
) -> Vec<AgentFailure> {
    let mut again = Vec::new();
    for agent in agents {
        if let Err(first) = attempt(inner, agent, plugin, false).await {
            again.push((agent, first));
        }
    }
    let mut failures = Vec::new();
    for (agent, first) in again {
        let is_there = match &first.row {
            Some(row) => write_again(inner, row).await,
            None => Ok(()),
        };
        failures.extend(match is_there {
            Ok(()) => {
                let second = attempt(inner, agent, plugin, first.is_decided).await;
                second.err().map(|second| second.failure)
            }
            Err(_) => Some(first.failure),
        });
    }
    failures
}

async fn row_of(inner: &Inner, agent: &str, plugin: &str) -> Result<Option<Pending>, String> {
    let (id, name) = (agent.to_string(), plugin.to_string());
    let db = &inner.settings.db;
    db.call(move |c| pending::find(c, &id, &name)).await
}

struct Failed {
    failure: AgentFailure,
    row: Option<Box<Pending>>,
    is_decided: bool,
}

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

pub(super) async fn settle(
    inner: &Arc<Inner>,
    agent: &str,
    plugin: &str,
) -> Result<(), AgentFailure> {
    let tried = attempt(inner, agent, plugin, false).await;
    tried.map_err(|failed| failed.failure)
}

async fn attempt(
    inner: &Arc<Inner>,
    agent: &str,
    plugin: &str,
    is_decided: bool,
) -> Result<(), Failed> {
    let db = &inner.settings.db;
    let (id, name) = (agent.to_string(), plugin.to_string());
    let read = db.call(move |c| {
        let row = match removals::is_marked(c, &name)? {
            true => None,
            false => pending::find(c, &id, &name)?,
        };
        Ok((row, registry::records(c)))
    });
    let failure = |name: String, message: String| AgentFailure {
        agent: agent.to_string(),
        name,
        message,
    };
    let internal = |e: String| inner.internal(e).message;
    let (row, records) = match read.await {
        Ok(read) => read,
        Err(e) => {
            return Err(Failed {
                failure: failure(agent.to_string(), internal(e)),
                row: None,
                is_decided,
            });
        }
    };
    let Some(row) = row else {
        return Ok(());
    };
    let mut records = records.unwrap_or_default().into_iter();
    let name = records.find(|record| record.id == agent);
    let name = name.map(|record| record.name).unwrap_or_default();

    let mut this_try = Try { row, is_decided };
    let done = tokio::time::timeout(inner.settings.settle_limit, bring(inner, &mut this_try)).await;
    let done = done.unwrap_or_else(|_| Err(TOO_LONG.to_string().into()));
    let Try { row, is_decided } = this_try;
    let kept = {
        let (done, row) = (done.clone(), row.clone());
        db.call(move |c| {
            let (agent, plugin) = (&row.agent, &row.plugin);
            let is_on = match done {
                Ok(is_on) => is_on,
                Err(Stuck { is_off: true, .. }) => None,
                Err(Stuck { why, .. }) => return pending::set_error(c, agent, plugin, &why),
            };
            let tx = c.transaction()?;
            pending::done(&tx, agent, plugin)?;
            if let Some(is_on) = is_on {
                settings::set(&tx, agent, plugin, is_on)?;
            }
            tx.commit()
        })
    };
    let kept = kept.await.map_err(internal);
    let done = done.map_err(|stuck| stuck.why);
    done.map(|_| ()).and(kept).map_err(|why| Failed {
        failure: failure(name, why),
        row: Some(Box::new(row)),
        is_decided,
    })
}

struct Try {
    row: Pending,
    is_decided: bool,
}

impl Try {
    async fn decide(
        &mut self,
        inner: &Inner,
        own: Option<&Found>,
        ours: Option<&Found>,
    ) -> Result<(), String> {
        if self.is_decided {
            return Ok(());
        }
        if let (Some(own), None) = (own, ours)
            && own.enabled != self.row.is_on
        {
            let (id, name, on) = (self.row.agent.clone(), self.row.plugin.clone(), own.enabled);
            let db = &inner.settings.db;
            let written = db.call(move |c| pending::set_on(c, &id, &name, on)).await;
            written.map_err(|e| inner.internal(e).message)?;
            self.row.is_on = on;
        }
        self.is_decided = true;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct Stuck {
    why: String,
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

async fn bring(inner: &Arc<Inner>, this_try: &mut Try) -> Result<Option<bool>, Stuck> {
    let row = this_try.row.clone();
    let agent = ask_one(inner, &row.agent).await?;
    let shelf = inner.read_shelf().await;
    let (store, name) = (inner.store(), row.plugin.clone());
    let there = inner.blocking(move || {
        let _shelf = shelf;
        in_store(&package::installed(&store), &name).cloned()
    });
    let there = there.await.map_err(|e| e.message)?;
    match (&row.own, &there) {
        (None, None) => Ok(None),
        (None, Some(there)) => Ok(update(inner, &row, &agent, there).await?),
        (Some(from), there) if from.is_empty() => {
            replace_own(inner, this_try, &agent, there.as_ref()).await
        }
        (Some(from), there) => join_own(inner, this_try, from, &agent, there.as_ref()).await,
    }
}

fn driver_of(agent: &Asked) -> Result<&Driver, String> {
    let driver = agent.driver.as_ref();
    driver.ok_or_else(|| agent.view.reason.clone().unwrap_or_default())
}

async fn update(
    inner: &Arc<Inner>,
    row: &Pending,
    agent: &Asked,
    there: &Installed,
) -> Result<Option<bool>, String> {
    let driver = driver_of(agent)?;
    let name = &there.marker.plugin;
    if driver.get().uses_folders() {
        make_folder(inner, driver.clone(), name.clone()).await?;
    }
    let is_needed = match agent.plugin(name, true) {
        Some(own) => is_old(driver, own, &there.marker),
        None if !agent.can_take(name, Some(&there.mcp)) => return Ok(None),
        None if driver.get().one_per_name() && !row.is_on => return Ok(Some(false)),
        None if row.had_ours => return Ok(None),
        None => true,
    };
    if is_needed {
        change(inner, agent, name, Change::Copy).await?;
    }
    let on = row.is_on && driver.get().usable(&there.mcp);
    change(inner, agent, name, Change::Set(on)).await?;
    Ok(Some(on))
}

fn is_gone(name: &str) -> String {
    format!("{name} is not installed any more.")
}

async fn join_own(
    inner: &Arc<Inner>,
    this_try: &mut Try,
    from: &str,
    agent: &Asked,
    there: Option<&Installed>,
) -> Result<Option<bool>, Stuck> {
    let name = this_try.row.plugin.clone();
    let name = there.map_or(&name, |there| &there.marker.plugin);
    let own = leaving(agent, name, from);
    let is_own_there = own.is_some();
    if there.is_none() && (this_try.row.had_ours || !is_own_there) {
        return Ok(None);
    }
    this_try
        .decide(inner, own, agent.plugin(name, true))
        .await?;
    let row = &this_try.row;
    let is_on = match have_ours(inner, row, agent, there, is_own_there).await {
        Ok(is_on) => is_on,
        Err(why) => return Err(leave_out(inner, row, name, from, why).await),
    };
    change(inner, agent, name, Change::RemoveOwn(from)).await?;
    Ok(Some(is_on))
}

async fn have_ours(
    inner: &Arc<Inner>,
    row: &Pending,
    agent: &Asked,
    there: Option<&Installed>,
    is_own_there: bool,
) -> Result<bool, String> {
    let there = there.ok_or_else(|| is_gone(&row.plugin))?;
    let (driver, name) = (driver_of(agent)?, &there.marker.plugin);
    let is_usable = driver.get().usable(&there.mcp);
    if is_own_there && !is_usable {
        return Err(errors::agent_cant_use_plugin().message);
    }
    let ours = agent.plugin(name, true);
    if ours.is_none_or(|ours| is_old(driver, ours, &there.marker)) {
        change(inner, agent, name, Change::Copy).await?;
    }
    let on = row.is_on && is_usable;
    change(inner, agent, name, Change::Set(on)).await?;
    let now = ask_one(inner, &row.agent).await?;
    now.plugin(name, true)
        .map(|_| on)
        .ok_or_else(|| is_gone(name))
}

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
    if leaving(&agent, name, from).is_none() {
        return why.into();
    }
    if agent.plugin(name, true).is_none() {
        return Stuck::off(why);
    }
    let _ = change(inner, &agent, name, Change::Remove).await;
    match ask_one(inner, &row.agent).await {
        Ok(now) if now.plugin(name, true).is_none() => Stuck::off(why),
        _ => why.into(),
    }
}

async fn replace_own(
    inner: &Arc<Inner>,
    this_try: &mut Try,
    agent: &Asked,
    there: Option<&Installed>,
) -> Result<Option<bool>, Stuck> {
    let name = this_try.row.plugin.clone();
    let name = there.map_or(&name, |there| &there.marker.plugin);
    let backup = inner.backups().of(&this_try.row.agent, name);
    let mut is_backed_up = has_backup(inner, &backup).await?;
    let ours = agent.plugin(name, true);
    let own = leaving(agent, name, "");
    if ours.is_none() && own.is_none() {
        if agent.plugin(name, false).is_some() {
            return Err(OTHER_HUB.to_string().into());
        }
        this_try.decide(inner, None, None).await?;
        if is_backed_up {
            return Err(put_back(inner, agent, name, &backup).await);
        }
        if !this_try.row.is_on || there.is_none() {
            return Ok(there.map(|_| false));
        }
    }
    if let Some(own) = own.filter(|_| is_backed_up) {
        match since_backup(inner, agent, own, &backup).await {
            Since::Same => {}
            Since::Broken => {
                this_try.decide(inner, None, None).await?;
                return Err(put_back(inner, agent, name, &backup).await);
            }
            Since::Replaced if there.is_none() => return Ok(None),
            Since::Replaced => {
                let old = backup.clone();
                let forgotten = inner.blocking(move || backups::forget(&old)).await;
                forgotten.map_err(|e| e.message)??;
                is_backed_up = false;
            }
        }
    }
    if there.is_none() && !is_backed_up {
        return Ok(None);
    }
    this_try.decide(inner, own, ours).await?;
    let row = &this_try.row;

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
    change(inner, agent, name, Change::Set(on)).await?;
    Ok(Some(on))
}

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
        return Err(errors::agent_cant_use_plugin().message);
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

async fn give_back(
    inner: &Arc<Inner>,
    row: &Pending,
    name: &str,
    backup: &Path,
    why: String,
) -> Stuck {
    let asked = ask_agents(inner, Some(&row.agent)).await;
    let Some(now) = asked.ok().and_then(|mut asked| asked.pop()) else {
        return why.into();
    };
    let own = leaving(&now, name, "");
    match has_backup(inner, backup).await {
        Ok(true) => {}
        Ok(false) if own.is_some() => return Stuck::off(why),
        _ => return why.into(),
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Since {
    Same,
    Replaced,
    Broken,
}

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

#[cfg(test)]
mod tests;
