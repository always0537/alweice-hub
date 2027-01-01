use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::join_all;
use hub_agent_base::registry::{self, Record};
use hub_agent_base::{AgentError, Kinds};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use tokio::task::JoinHandle;
use tokio::time::{MissedTickBehavior, timeout};

use super::db::{self, Values};
use super::file::{Change, Place, could_not};
use crate::SessionsState;

pub(crate) const EVERY: Duration = Duration::from_secs(60);
/// A network drive can hang: it must not keep the other agents waiting.
const LIMIT: Duration = Duration::from_secs(5);
const STOP_LIMIT: Duration = Duration::from_secs(2);
const TOOK_TOO_LONG: &str = "it took too long";

#[derive(Default)]
pub(crate) struct Keeper {
    turn: tokio::sync::Mutex<()>,
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    errors: HashMap<String, String>,
    /// Can stay locked long after [`LIMIT`]: nothing stops a thread that waits for a disk.
    busy: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
    told: Option<Listing>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct Listing {
    variables: Vec<Listed>,
    agents: Vec<ListedAgent>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct Listed {
    name: String,
    shared: bool,
    own: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct ListedAgent {
    id: String,
    name: String,
    terminal: bool,
    error: Option<String>,
}

struct Stored {
    records: Vec<Record>,
    values: Values,
}

impl Stored {
    async fn read(state: &SessionsState) -> Result<Stored, String> {
        let read = state.db.call(|conn| {
            let values = Values::read(conn)?;
            Ok(registry::records(conn).map(|records| Stored { records, values }))
        });
        read.await?.map_err(|e: AgentError| e.to_string())
    }
}

impl Keeper {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) async fn each<W>(&self, works: Vec<(String, W)>) -> Vec<(String, Result<(), String>)>
    where
        W: Future<Output = Result<(), String>> + Send + 'static,
    {
        let works = works.into_iter().map(async |(id, work)| {
            let result = self.in_time(&id, work).await;
            (id, result)
        });
        join_all(works).await
    }

    async fn in_time(
        &self,
        id: &str,
        work: impl Future<Output = Result<(), String>> + Send + 'static,
    ) -> Result<(), String> {
        let busy = self.held().busy.entry(id.to_string()).or_default().clone();
        let Ok(free) = busy.try_lock_owned() else {
            return Err(TOOK_TOO_LONG.into());
        };
        let task = tokio::spawn(async move {
            let _free = free;
            work.await
        });
        match timeout(LIMIT, task).await {
            Ok(done) => done.unwrap_or_else(|_| Err(could_not("its file"))),
            Err(_) => Err(TOOK_TOO_LONG.into()),
        }
    }

    pub(super) fn note(&self, results: Vec<(String, Result<(), String>)>) {
        let mut held = self.held();
        for (id, result) in results {
            match result {
                Ok(()) => held.errors.remove(&id),
                Err(why) => held.errors.insert(id, why),
            };
        }
    }

    #[cfg(test)]
    pub(super) fn error_of(&self, agent_id: &str) -> Option<String> {
        self.held().errors.get(agent_id).cloned()
    }

    pub(super) async fn list(&self, state: &SessionsState) -> Result<Listing, String> {
        let stored = Stored::read(state).await?;
        Ok(self.listing(&stored, &state.kinds))
    }

    fn listing(&self, stored: &Stored, kinds: &Kinds) -> Listing {
        let held = self.held();
        let agents = stored.records.iter().filter_map(|record| {
            Some(ListedAgent {
                id: record.id.clone(),
                name: record.name.clone(),
                terminal: kinds.find(&record.kind)?.variables_file().is_some(),
                error: held.errors.get(&record.id).cloned(),
            })
        });
        let variables = stored.values.names().into_iter().map(|name| Listed {
            shared: stored.values.has(name, None),
            own: stored
                .records
                .iter()
                .filter(|record| stored.values.has(name, Some(&record.id)))
                .map(|record| record.id.clone())
                .collect(),
            name: name.to_string(),
        });
        Listing {
            variables: variables.collect(),
            agents: agents.collect(),
        }
    }

    fn forget_all_but(&self, records: &[Record]) {
        let ids: HashSet<&str> = records.iter().map(|record| record.id.as_str()).collect();
        let mut held = self.held();
        held.errors.retain(|id, _| ids.contains(id.as_str()));
        held.busy.retain(|id, _| ids.contains(id.as_str()));
    }

    async fn settle(&self) {
        let busy: Vec<_> = self.held().busy.values().cloned().collect();
        let all = join_all(busy.iter().map(|busy| busy.lock()));
        let _ = timeout(STOP_LIMIT, all).await;
    }
}

pub(super) struct Turn<'a> {
    state: &'a SessionsState,
    _held: tokio::sync::MutexGuard<'a, ()>,
}

impl<'a> Turn<'a> {
    pub(super) async fn take(state: &'a SessionsState) -> Result<Turn<'a>, String> {
        let keeper = &state.variables;
        let turn = Turn {
            state,
            _held: keeper.turn.lock().await,
        };
        if keeper.held().told.is_none() {
            let listing = keeper.list(state).await?;
            keeper.held().told = Some(listing);
        }
        Ok(turn)
    }

    pub(super) async fn sync(&self) -> Result<(), String> {
        let state = self.state;
        let Some(env) = &state.agent_env else {
            return Ok(());
        };
        let stored = Stored::read(state).await?;
        state.variables.forget_all_but(&stored.records);
        let (mut works, mut idle) = (Vec::new(), Vec::new());
        for record in stored.records {
            let Some(place) = Place::of(&record, &env.home, &state.kinds) else {
                continue;
            };
            let set = stored.values.of(&record.id).0;
            if set.is_empty() {
                idle.push((record.id, Ok(())));
                continue;
            }
            let change = Change {
                set,
                ..Change::default()
            };
            works.push((record.id, place.change(state.clone(), change, || ())));
        }
        let results = state.variables.each(works).await;
        state.variables.note(idle);
        state.variables.note(results);
        Ok(())
    }

    async fn sync_or_log(&self) {
        if let Err(e) = self.sync().await {
            log_failed(self.state, &e);
        }
    }

    pub(super) async fn remove(
        &self,
        name: String,
        agent: Option<String>,
    ) -> Result<Removal, String> {
        let state = self.state;
        let Some(env) = &state.agent_env else {
            return Err(hub_platform::NO_HOME_MESSAGE.into());
        };
        let stored = Stored::read(state).await?;
        let values = &stored.values;
        let is_there = match &agent {
            None => values.names().contains(&*name),
            Some(id) => values.has(&name, Some(id)),
        };
        if !is_there {
            return Ok(Removal::default());
        }
        let replaced = agent.is_some() && values.has(&name, None);
        let mut works = Vec::new();
        for record in &stored.records {
            let affected = match &agent {
                None => values.of(&record.id).0.contains_key(&name),
                Some(id) => !replaced && *id == record.id,
            };
            let place = Place::of(record, &env.home, &state.kinds);
            if let Some(place) = place.filter(|_| affected) {
                let change = Change {
                    unset: [name.clone()].into(),
                    ..Change::default()
                };
                works.push((
                    record.id.clone(),
                    place.change(state.clone(), change, || ()),
                ));
            }
        }
        let results = state.variables.each(works).await;
        let failed = results.iter().filter_map(|(id, result)| {
            let message = result.as_ref().err()?.clone();
            let agent = id.clone();
            Some(Failed { agent, message })
        });
        let failed: Vec<Failed> = failed.collect();
        if !failed.is_empty() {
            self.sync_or_log().await;
            return Ok(Removal {
                failed,
                deleted: false,
            });
        }
        state.variables.note(results);
        let deleting = move |c: &mut Connection| db::delete(c, &name, agent.as_deref());
        state.db.call(deleting).await?;
        if replaced {
            self.sync_or_log().await;
        }
        Ok(Removal {
            deleted: true,
            ..Removal::default()
        })
    }

    pub(super) async fn tell(&self, changed: bool) -> Result<Listing, String> {
        let keeper = &self.state.variables;
        let listing = keeper.list(self.state).await;
        let is_new = match &listing {
            Ok(listing) => keeper.held().told.replace(listing.clone()).as_ref() != Some(listing),
            Err(_) => false,
        };
        if changed || is_new {
            let sessions = &self.state.sessions;
            // Neither names nor values: every signed-in window gets it, a locked one too.
            sessions.publish("variables.changed", None, json!({}));
        }
        listing
    }
}

#[derive(Default)]
pub(super) struct Removal {
    pub failed: Vec<Failed>,
    pub deleted: bool,
}

#[derive(Serialize)]
pub(super) struct Failed {
    agent: String,
    message: String,
}

pub(crate) struct Syncing {
    keeper: Arc<Keeper>,
    task: Option<JoinHandle<()>>,
}

impl Syncing {
    pub(crate) fn start(state: &SessionsState, every: Duration) -> Syncing {
        let task = state
            .agent_env
            .is_some()
            .then(|| tokio::spawn(sync_every(state.clone(), every)));
        Syncing {
            keeper: state.variables.clone(),
            task,
        }
    }

    pub(crate) async fn stop(self) {
        if let Some(task) = self.task {
            task.abort();
            let _ = task.await;
        }
        self.keeper.settle().await;
    }
}

async fn sync_every(state: SessionsState, every: Duration) {
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let Err(e) = sync_once(&state).await {
            log_failed(&state, &e);
        }
    }
}

fn log_failed(state: &SessionsState, why: &str) {
    state
        .log
        .error(&format!("sync the agents' variables: {why}"));
}

async fn sync_once(state: &SessionsState) -> Result<(), String> {
    let turn = Turn::take(state).await?;
    turn.sync().await?;
    turn.tell(false).await.map(|_| ())
}

#[cfg(test)]
mod tests;
