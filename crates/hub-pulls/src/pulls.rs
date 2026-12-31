use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use serde_json::json;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::act::{Action, Outcome, Seen, carry_out};
use crate::board::{Board, Update, View, Visit};
use crate::calls::ServiceCalls;
use crate::ctx::HostCtx;
use crate::hosts::{Details, GitHost};
use crate::pull::Pull;

const LOOK_AGAIN: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub(crate) struct Pulls(Arc<Inner>);

struct Inner {
    board: Mutex<Board>,
    calls: Arc<dyn ServiceCalls>,
    clock: Arc<dyn Clock>,
    bus: Weak<Bus>,
    tasks: Mutex<JoinSet<()>>,
    busy: Mutex<HashSet<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Busy {
    pulls: Pulls,
    key: String,
}

impl Drop for Busy {
    fn drop(&mut self) {
        lock(&self.pulls.0.busy).remove(&self.key);
    }
}

impl Pulls {
    pub(crate) fn start(
        calls: Arc<dyn ServiceCalls>,
        clock: Arc<dyn Clock>,
        bus: &Arc<Bus>,
        hosts: Vec<&'static dyn GitHost>,
    ) -> Pulls {
        let changed = calls.changed();
        let board = Board::new(hosts, |service| calls.sign_in(service));
        let pulls = Pulls(Arc::new(Inner {
            board: Mutex::new(board),
            calls,
            clock,
            bus: Arc::downgrade(bus),
            tasks: Mutex::default(),
            busy: Mutex::default(),
        }));
        pulls.spawn(pulls.clone().follow_sign_ins(changed));
        pulls
    }

    pub(crate) async fn stop(&self) {
        let mut tasks = std::mem::take(&mut *lock(&self.0.tasks));
        tasks.shutdown().await;
    }

    pub(crate) fn view(&self) -> View {
        lock(&self.0.board).view()
    }

    pub(crate) fn refresh(&self, max_age: i64) {
        let now = self.0.clock.now();
        let updates = self.change(|board| board.start_older_than(max_age, now));
        self.run(updates);
    }

    async fn follow_sign_ins(self, mut changed: watch::Receiver<u64>) {
        while changed.changed().await.is_ok() {
            let now = self.0.clock.now();
            let number_of = |service: &str| self.0.calls.sign_in(service);
            let updates = self.change(|board| board.follow_sign_ins(number_of, now));
            self.run(updates);
        }
    }

    fn run(&self, updates: Vec<Update>) {
        for update in updates {
            self.spawn(self.clone().update(update));
        }
    }

    async fn update(self, update: Update) {
        let visit = &update.visit;
        let at = self.ctx(visit);
        let read = visit.host.list_to_show(&at, &update.before).await;
        let now = self.0.clock.now();
        self.change(|board| {
            let sign_in = self.0.calls.sign_in(visit.host.id());
            board.finish(&update, sign_in, read, now);
            if at.was_asked_too_often() {
                board.pause(visit, now);
            }
        });
    }

    pub(crate) async fn details(&self, key: &str) -> Option<Details> {
        let now = self.0.clock.now();
        let wanted = self.change(|board| board.details_of(key, now))?;
        let (visit, pull) = (&wanted.visit, &wanted.pull);
        let read = wanted.read.get_or_try_init(|| async {
            let at = self.ctx(visit);
            let details = visit.host.details(&at, pull).await;
            self.leave(visit, &at);
            details
        });
        Some(read.await.copied().unwrap_or_default())
    }

    fn busy(&self, key: &str) -> Option<Busy> {
        let is_first = lock(&self.0.busy).insert(key.to_string());
        is_first.then(|| Busy {
            pulls: self.clone(),
            key: key.to_string(),
        })
    }

    pub(crate) async fn act(&self, key: &str, seen: Seen, action: Action) -> Outcome {
        let now = self.0.clock.now();
        let Some((visit, pull)) = lock(&self.0.board).find(key, now) else {
            return Outcome::Gone;
        };
        let action = match action {
            Action::Merge(how) if !pull.methods.contains(&how.method) => {
                return Outcome::NoSuchMethod;
            }
            Action::Merge(mut how) => {
                how.delete_branch &= pull.can_delete_branch;
                Action::Merge(how)
            }
            Action::Approve => Action::Approve,
        };
        let Some(busy) = self.busy(key) else {
            return Outcome::Busy;
        };
        let (told, outcome) = oneshot::channel();
        let pulls = self.clone();
        self.spawn(async move {
            let at = pulls.ctx(&visit);
            let outcome = carry_out(visit.host, &at, &pull.id, &seen, action).await;
            pulls.leave(&visit, &at);
            let key = busy.key.clone();
            let look_since = pulls.note(&visit, &key, &outcome, action);
            drop(busy);
            let _ = told.send(outcome);
            if let Some(since) = look_since.filter(|_| !at.was_asked_too_often()) {
                pulls.look_again(&visit, &pull, &key, since).await;
            }
        });
        outcome.await.unwrap_or(Outcome::NotKnown)
    }

    fn note(&self, visit: &Visit, key: &str, outcome: &Outcome, action: Action) -> Option<u64> {
        let now = self.0.clock.now();
        self.change(|board| {
            let known = || board.find(key, now).map(|(_, pull)| pull);
            let (pull, is_final) = match (outcome, action) {
                (Outcome::Done(_), Action::Merge(_)) => (None, false),
                (Outcome::Done(_), Action::Approve) => (known().map(Pull::approved_by_me), false),
                (Outcome::NewCommits(None), _) => (known(), false),
                (Outcome::NewCommits(Some(pull)), _) => (Some(Pull::clone(pull)), true),
                (Outcome::Gone, _) => (None, true),
                _ => return None,
            };
            let since = board.put(visit, key, pull);
            since.filter(|_| !is_final)
        })
    }

    async fn look_again(&self, visit: &Visit, pull: &Pull, key: &str, since: u64) {
        let at = self.ctx(visit);
        let now = timeout(LOOK_AGAIN, visit.host.one_to_show(&at, &pull.id)).await;
        self.leave(visit, &at);
        if let Ok(Ok(now)) = now {
            self.change(|board| board.put_unless_changed(visit, key, since, now));
        }
    }

    fn ctx(&self, visit: &Visit) -> HostCtx {
        let (calls, clock) = (self.0.calls.clone(), self.0.clock.clone());
        let id = visit.host.id();
        HostCtx::new(id, calls, clock, visit.memo.clone(), visit.is_paused)
    }

    fn leave(&self, visit: &Visit, at: &HostCtx) {
        if at.was_asked_too_often() && !visit.is_paused {
            let now = self.0.clock.now();
            self.change(|board| board.pause(visit, now));
        }
    }

    fn change<T>(&self, change: impl FnOnce(&mut Board) -> T) -> T {
        let mut board = lock(&self.0.board);
        let before = board.view();
        let changed = change(&mut board);
        let is_told = !board.view().shows_the_same(&before);
        drop(board);
        if let Some(bus) = self.0.bus.upgrade().filter(|_| is_told) {
            bus.publish("pulls.changed", None, json!({}));
        }
        changed
    }

    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = lock(&self.0.tasks);
        while tasks.try_join_next().is_some() {}
        tasks.spawn(task);
    }
}

#[cfg(test)]
mod tests;
