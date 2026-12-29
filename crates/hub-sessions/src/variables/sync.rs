//! Keeping the variables in the agents' settings files as the Hub has them: at the start of the
//! core, every [`EVERY`] and after each change. A sync only sets; what the Hub does not have stays.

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

/// How often the files are brought in step.
pub(crate) const EVERY: Duration = Duration::from_secs(60);
/// How long one agent's file may take: a hung network drive must not keep the others waiting.
const LIMIT: Duration = Duration::from_secs(5);
/// How long a stopping core waits for the files being changed.
const STOP_LIMIT: Duration = Duration::from_secs(2);
const TOOK_TOO_LONG: &str = "it took too long";

/// What the syncs and the changes share.
#[derive(Default)]
pub(crate) struct Keeper {
    /// Held by a sync or a change from its start to its end: one at a time.
    turn: tokio::sync::Mutex<()>,
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    /// Why the last sync of an agent failed, by the agent's id; none when it went well.
    errors: HashMap<String, String>,
    /// Locked while an agent's file is being changed, by the agent's id. That can go on long after
    /// [`LIMIT`]: nothing stops a thread that waits for a disk.
    busy: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
    /// What the web app was last told of; `None` before the first sync or change.
    told: Option<Listing>,
}

/// The variables without their values, and the agents.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub(super) struct Listing {
    variables: Vec<Listed>,
    agents: Vec<ListedAgent>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct Listed {
    name: String,
    shared: bool,
    /// The ids of the agents with a value of their own.
    own: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
struct ListedAgent {
    id: String,
    name: String,
    /// Its settings take variables, so one started in a terminal has them too.
    terminal: bool,
    error: Option<String>,
}

/// The agents and the variables at one moment.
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

    /// Does each agent's work at the same time as the others', and says how each went. An agent
    /// whose last work still runs gets no new one: every sync would leave one more thread waiting
    /// for the same disk.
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

    /// Notes how a sync of the agents went.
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

    /// Drops what is kept of agents that are gone.
    fn forget_all_but(&self, records: &[Record]) {
        let ids: HashSet<&str> = records.iter().map(|record| record.id.as_str()).collect();
        let mut held = self.held();
        held.errors.retain(|id, _| ids.contains(id.as_str()));
        held.busy.retain(|id, _| ids.contains(id.as_str()));
    }

    /// Returns once no file is being changed, or after [`STOP_LIMIT`].
    async fn settle(&self) {
        let busy: Vec<_> = self.held().busy.values().cloned().collect();
        let all = join_all(busy.iter().map(|busy| busy.lock()));
        let _ = timeout(STOP_LIMIT, all).await;
    }
}

/// The turn of one sync or change. What it does must end before it is dropped.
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
            // A window that has read the list before the first sync sees this.
            let listing = keeper.list(state).await?;
            keeper.held().told = Some(listing);
        }
        Ok(turn)
    }

    /// Sets in every agent's file what it is to have.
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

    /// [`Turn::sync`] after what is done already: the next sync does what this one could not.
    async fn sync_or_log(&self) {
        if let Err(e) = self.sync().await {
            log_failed(self.state, &e);
        }
    }

    /// Deletes the whole variable (`None`), or the agent's own value of it: first from the files
    /// that have it from the Hub, then, once it is out of all of them, from the database. So one
    /// that could not be deleted is still there everywhere, and the user can try again.
    pub(super) async fn remove(
        &self,
        name: String,
        agent: Option<String>,
    ) -> Result<Removal, String> {
        let state = self.state;
        let Some(env) = &state.agent_env else {
            // It would stay in files nobody can find.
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
        // The shared value takes its place in the file.
        let replaced = agent.is_some() && values.has(&name, None);
        let mut works = Vec::new();
        for record in &stored.records {
            // Only from an agent that is to have it: one of that name in the file of another is
            // the user's own.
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
            // Puts it back where it is gone already.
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

    /// Tells the web app when values were `changed`, or the list is not as it was last told of; the
    /// list.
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

/// What came of deleting.
#[derive(Default)]
pub(super) struct Removal {
    pub failed: Vec<Failed>,
    pub deleted: bool,
}

/// An agent whose settings file could not be changed.
#[derive(Serialize)]
pub(super) struct Failed {
    /// Its id.
    agent: String,
    message: String,
}

/// The syncs in the background.
pub(crate) struct Syncing {
    keeper: Arc<Keeper>,
    task: Option<JoinHandle<()>>,
}

impl Syncing {
    /// Without a home folder no agent's folder is known, and nothing is synced.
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

    /// Ends them. A file being changed is waited for, so that whoever opens the data folder next
    /// is the only one that writes.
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
