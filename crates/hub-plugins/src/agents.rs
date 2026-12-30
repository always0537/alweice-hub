use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_agent_base::plugins::{Found, Hub, ProjectCopy, Stamp};
use hub_agent_base::registry::{self, Record};
use hub_agent_base::session::AgentCtx;
use hub_agent_base::{AgentEnv, Status, dir_path};
use serde::Serialize;
use serde_json::Value;
use tokio::task::JoinSet;

use super::folder::same_name;
use super::service::{Driver, Inner};

#[derive(Serialize)]
pub(super) struct AgentView {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub reason: Option<String>,
    pub error: Option<String>,
}

pub(super) struct Asked {
    pub view: AgentView,
    pub driver: Option<Driver>,
    pub plugins: Vec<Found>,
    record: Record,
    pub kind_name: String,
}

impl Asked {
    pub fn kind(&self) -> &str {
        &self.record.kind
    }

    pub fn plugin(&self, name: &str, ours: bool) -> Option<&Found> {
        let mut plugins = self.plugins.iter();
        plugins.find(|plugin| plugin.ours == ours && same_name(&plugin.name, name))
    }

    pub fn can_take(&self, name: &str, mcp: Option<&BTreeMap<String, Value>>) -> bool {
        let Some(driver) = &self.driver else {
            return false;
        };
        mcp.is_none_or(|mcp| driver.get().usable(mcp)) && self.plugin(name, false).is_none()
    }
}

pub(super) async fn agents(inner: &Inner, only: Option<&str>) -> Result<Vec<Asked>, String> {
    let Some(env) = inner.settings.agent_env.clone() else {
        return Ok(Vec::new());
    };
    let records = inner.settings.db.call(|c| Ok(registry::records(c))).await?;
    let mut records = records.map_err(|e| e.to_string())?;
    records.retain(|record| only.is_none_or(|id| record.id == id));
    let shown = {
        let (records, kinds) = (records.clone(), inner.settings.kinds.clone());
        tokio::task::spawn_blocking(move || registry::show_but_sign_in(records, &env, &kinds))
            .await
            .map_err(|e| e.to_string())?
    };
    let agents = shown.into_iter().zip(records).map(|(agent, record)| {
        let driver = match agent.status {
            Status::Ok | Status::NotSignedIn => inner
                .settings
                .kinds
                .find(&record.kind)
                .map(|kind| inner.driver(kind)),
            Status::CliNotFound | Status::DirMissing => None,
        };
        Asked {
            view: AgentView {
                id: agent.id,
                name: agent.name,
                available: driver.is_some(),
                reason: agent.hint.filter(|_| driver.is_none()),
                error: None,
            },
            driver,
            plugins: Vec::new(),
            record,
            kind_name: agent.kind_name,
        }
    });
    Ok(agents.collect())
}

pub(super) async fn has_agents(inner: &Inner) -> Result<bool, String> {
    let records = inner.settings.db.call(|c| Ok(registry::records(c))).await?;
    Ok(!records.map_err(|e| e.to_string())?.is_empty())
}

pub(super) async fn ask_agents(
    inner: &Arc<Inner>,
    only: Option<&str>,
) -> Result<Vec<Asked>, String> {
    let mut agents = agents(inner, only).await?;
    ask(inner, &mut agents).await?;
    Ok(agents)
}

pub(super) async fn ask_to_remove(inner: &Arc<Inner>) -> Result<Vec<Asked>, String> {
    let mut agents = agents(inner, None).await?;
    let Some(env) = inner.settings.agent_env.clone() else {
        return Ok(agents);
    };
    let finder = inner.clone();
    let mut agents = tokio::task::spawn_blocking(move || {
        agents.retain(|agent| {
            let dir = agent.record.dir.as_deref().map(Path::new);
            finder
                .settings
                .kinds
                .find(&agent.record.kind)
                .is_none_or(|kind| dir_path(kind, &env.home, dir).is_dir())
        });
        for agent in &mut agents {
            let kind = finder.settings.kinds.find(&agent.record.kind);
            agent.driver = kind.map(|kind| finder.driver(kind));
        }
        agents
    })
    .await
    .map_err(|e| e.to_string())?;
    ask(inner, &mut agents).await?;
    Ok(agents)
}

pub(super) async fn stamps(
    inner: &Inner,
    agents: &[Asked],
) -> Result<HashMap<String, Stamp>, String> {
    let Some(env) = inner.settings.agent_env.clone() else {
        return Ok(HashMap::new());
    };
    let known = agents.iter().filter_map(|agent| {
        let driver = agent.driver.clone()?;
        Some((agent.record.clone(), driver))
    });
    let known: Vec<(Record, Driver)> = known.collect();
    tokio::task::spawn_blocking(move || {
        let stamps = known.into_iter().filter_map(|(record, driver)| {
            let stamp = driver.get().stamp(ctx(&env, &record))?;
            Some((record.id, stamp))
        });
        stamps.collect()
    })
    .await
    .map_err(|e| e.to_string())
}

pub(super) async fn ask(inner: &Arc<Inner>, agents: &mut [Asked]) -> Result<(), String> {
    let mut asking = JoinSet::new();
    for (at, agent) in agents.iter().enumerate() {
        if let (Some(env), Some(driver)) = (&inner.settings.agent_env, &agent.driver) {
            let (inner, env) = (inner.clone(), env.clone());
            let (record, driver) = (agent.record.clone(), driver.clone());
            asking.spawn(async move {
                let places = Places::of(&inner);
                let listed = driver.get().list(ctx(&env, &record), places.hub(&inner));
                (at, listed.await)
            });
        }
    }
    while let Some(answer) = asking.join_next().await {
        let (at, answer) = answer.map_err(|e| e.to_string())?;
        match answer {
            Ok(plugins) => agents[at].plugins = plugins,
            Err(e) => agents[at].view.error = Some(e.message),
        }
    }
    Ok(())
}

pub(super) fn list_project(
    inner: &Arc<Inner>,
    agent: &Asked,
    root: &Path,
) -> impl Future<Output = Result<Vec<ProjectCopy>, String>> + Send + use<> {
    let (inner, root) = (inner.clone(), root.to_path_buf());
    let (record, driver) = (agent.record.clone(), agent.driver.clone());
    async move {
        let (Some(env), Some(driver)) = (&inner.settings.agent_env, driver) else {
            return Ok(Vec::new());
        };
        let places = Places::of(&inner);
        let (ctx, hub) = (ctx(env, &record), places.hub(&inner));
        let listed = driver.get().list_project(ctx, hub, &root).await;
        listed.map_err(|e| e.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SavedData {
    pub agent: String,
    pub plugin: String,
    pub marketplace: String,
}

pub(super) async fn saved_data(
    inner: &Inner,
    agents: &[Asked],
    asked: Vec<SavedData>,
) -> Result<HashSet<SavedData>, String> {
    let env = inner.settings.agent_env.clone();
    let Some(env) = env.filter(|_| !asked.is_empty()) else {
        return Ok(HashSet::new());
    };
    let known = agents.iter().filter_map(|agent| {
        let driver = agent.driver.clone()?;
        Some((agent.record.clone(), driver))
    });
    let known: Vec<(Record, Driver)> = known.collect();
    tokio::task::spawn_blocking(move || {
        let is_there = |data: &SavedData| {
            let mut known = known.iter();
            let of = known.find(|(record, _)| record.id == data.agent);
            of.is_some_and(|(record, driver)| {
                let ctx = ctx(&env, record);
                let driver = driver.get();
                driver.has_saved_data(ctx, &data.plugin, &data.marketplace)
            })
        };
        asked.into_iter().filter(is_there).collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Change<'a> {
    Install,
    On,
    Off,
    Copy,
    Set(bool),
    Remove,
    RemoveOwn(&'a str),
    RemoveFromProject { root: &'a Path, from: &'a str },
    BackUp(&'a Path),
    PutBack(&'a Path),
}

pub(super) async fn change(
    inner: &Inner,
    agent: &Asked,
    name: &str,
    change: Change<'_>,
) -> Result<(), String> {
    let (Some(env), Some(driver)) = (&inner.settings.agent_env, &agent.driver) else {
        return Err(agent.view.reason.clone().unwrap_or_default());
    };
    let places = Places::of(inner);
    let (ctx, hub) = (ctx(env, &agent.record), places.hub(inner));
    let driver = driver.get();
    let changed = match change {
        Change::Install => driver.turn_on(ctx, hub, name, true).await,
        Change::On => driver.turn_on(ctx, hub, name, false).await,
        Change::Off => driver.turn_off(ctx, hub, name).await,
        Change::Copy => driver.install_copy(ctx, hub, name).await,
        Change::Set(on) => driver.set_on(ctx, hub, name, on).await,
        Change::Remove => driver.remove(ctx, hub, name).await,
        Change::RemoveOwn(from) => driver.remove_own(ctx, hub, name, from).await,
        Change::RemoveFromProject { root, from } => {
            driver.remove_project_copy(ctx, hub, root, name, from).await
        }
        Change::BackUp(to) => driver.back_up(ctx, name, to).await,
        Change::PutBack(from) => driver.put_back(ctx, hub, name, from).await,
    };
    changed.map_err(|e| e.message)
}

pub(super) fn ctx<'a>(env: &'a AgentEnv, record: &'a Record) -> AgentCtx<'a> {
    AgentCtx {
        env,
        dir: record.dir.as_deref().map(Path::new),
    }
}

pub(super) struct Places {
    store: PathBuf,
    work: PathBuf,
}

impl Places {
    pub fn of(inner: &Inner) -> Places {
        Places {
            store: inner.store(),
            work: inner.work(),
        }
    }

    pub fn hub<'a>(&'a self, inner: &'a Inner) -> Hub<'a> {
        Hub {
            id: &inner.hub_id,
            market: &inner.market,
            store: &self.store,
            work: &self.work,
        }
    }
}
