use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::events::Counted;

#[cfg(test)]
mod tests;

struct Grace {
    id: u64,
    kept: Option<Counted>,
}

struct State {
    open: HashMap<u64, UnboundedSender<String>>,
    connects: u64,
    grace: Option<Grace>,
    graces: u64,
}

struct Inner {
    state: Mutex<State>,
    count: watch::Sender<usize>,
    browsers: watch::Sender<usize>,
    grace: Duration,
}

#[derive(Clone)]
pub(crate) struct Relays(Arc<Inner>);

impl Relays {
    pub(crate) fn new(browsers: watch::Sender<usize>, grace: Duration) -> Relays {
        Relays(Arc::new(Inner {
            state: Mutex::new(State {
                open: HashMap::new(),
                connects: 0,
                grace: None,
                graces: 0,
            }),
            count: watch::Sender::new(0),
            browsers,
            grace,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn count(&self) -> watch::Receiver<usize> {
        self.0.count.subscribe()
    }

    pub(crate) fn connect(&self) -> RelayGuard {
        let (sender, said) = unbounded_channel();
        let mut state = self.lock();
        state.connects += 1;
        let id = state.connects;
        state.open.insert(id, sender);
        self.0.count.send_replace(state.open.len());
        let ended = state.grace.take();
        drop(state);
        RelayGuard {
            id,
            said,
            relays: self.clone(),
            viewing: ended.and_then(|grace| grace.kept),
        }
    }

    pub(crate) fn say(&self, text: &str) -> usize {
        let state = self.lock();
        for relay in state.open.values() {
            let _ = relay.send(text.to_string());
        }
        state.open.len()
    }

    fn disconnect(&self, relay: u64, viewing: Option<Counted>) {
        let mut state = self.lock();
        state.open.remove(&relay);
        self.0.count.send_replace(state.open.len());
        if !state.open.is_empty() {
            drop(state);
            drop(viewing);
            return;
        }
        state.graces += 1;
        let id = state.graces;
        state.grace = Some(Grace { id, kept: viewing });
        drop(state);
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                let relays = self.clone();
                let grace = self.0.grace;
                runtime.spawn(async move {
                    tokio::time::sleep(grace).await;
                    relays.end_grace(id);
                });
            }
            Err(_) => self.end_grace(id),
        }
    }

    fn end_grace(&self, id: u64) {
        let mut state = self.lock();
        if state.grace.as_ref().is_none_or(|g| g.id != id) {
            return;
        }
        let grace = state.grace.take().expect("checked above");
        drop(state);
        drop(grace.kept);
    }
}

pub(crate) struct RelayGuard {
    id: u64,
    said: UnboundedReceiver<String>,
    relays: Relays,
    viewing: Option<Counted>,
}

impl RelayGuard {
    pub(crate) fn say(&self, text: String) {
        if let Some(relay) = self.relays.lock().open.get(&self.id) {
            let _ = relay.send(text);
        }
    }

    pub(crate) async fn said(&mut self) -> String {
        match self.said.recv().await {
            Some(text) => text,
            None => std::future::pending().await,
        }
    }

    pub(crate) fn viewers(&mut self, browsers: u64) {
        if browsers == 0 {
            self.viewing = None;
        } else if self.viewing.is_none() {
            self.viewing = Some(Counted::new(&self.relays.0.browsers));
        }
    }
}

impl Drop for RelayGuard {
    fn drop(&mut self) {
        let viewing = self.viewing.take();
        self.relays.disconnect(self.id, viewing);
    }
}
