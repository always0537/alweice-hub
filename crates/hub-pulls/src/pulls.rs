use std::sync::{Arc, Mutex, PoisonError, Weak};

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use serde_json::json;
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::board::{Board, Update, View};
use crate::calls::ServiceCalls;
use crate::ctx::HostCtx;
use crate::hosts::GitHost;

#[derive(Clone)]
pub(crate) struct Pulls(Arc<Inner>);

struct Inner {
    board: Mutex<Board>,
    calls: Arc<dyn ServiceCalls>,
    clock: Arc<dyn Clock>,
    bus: Weak<Bus>,
    tasks: Mutex<JoinSet<()>>,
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
        }));
        pulls.spawn(pulls.clone().follow_sign_ins(changed));
        pulls
    }

    pub(crate) async fn stop(&self) {
        let mut tasks = {
            let mut tasks = self.0.tasks.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *tasks)
        };
        tasks.shutdown().await;
    }

    pub(crate) fn view(&self) -> View {
        let board = self.0.board.lock();
        board.unwrap_or_else(PoisonError::into_inner).view()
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
        let Inner { calls, clock, .. } = &*self.0;
        let id = update.host.id();
        let at = HostCtx::new(id, calls.clone(), clock.clone(), update.memo.clone());
        let read = update.host.list(&at, &update.before).await;
        let now = clock.now();
        self.change(|board| board.finish(&update, calls.sign_in(id), read, now));
    }

    fn change<T>(&self, change: impl FnOnce(&mut Board) -> T) -> T {
        let mut board = self.0.board.lock().unwrap_or_else(PoisonError::into_inner);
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
        let mut tasks = self.0.tasks.lock().unwrap_or_else(PoisonError::into_inner);
        while tasks.try_join_next().is_some() {}
        tasks.spawn(task);
    }
}

#[cfg(test)]
mod tests;
