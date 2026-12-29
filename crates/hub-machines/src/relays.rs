//! The other Hubs that relay this core now (DESIGN-34 I2), and the browsers they hold for the
//! quota service.
//!
//! A relay is there while its event socket (`relay=1`) is open. When the last one ends, the
//! browser it held is kept for a grace time ([`crate::events::RELAY_GRACE`]). A relay connecting
//! in the grace ends it and takes that browser over, so the count never falls to 0 and back
//! (which would read every quota again). With no relay by the end of it, the browser is let go.
//!
//! What this core asks the other Hubs goes out on every relay ([`Relays::say`]).
//!
//! When a relay ends while others are still open, its browser is let go at once: only the last
//! one's is kept, so at most one ever is.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::events::Counted;

#[cfg(test)]
mod tests;

struct Grace {
    /// Tells this grace from a later one, for its timer.
    id: u64,
    /// The browser the last relay held, if it held one.
    kept: Option<Counted>,
}

struct State {
    /// The open ones, with where each takes what is said to it.
    open: HashMap<u64, UnboundedSender<String>>,
    connects: u64,
    grace: Option<Grace>,
    graces: u64,
}

struct Inner {
    state: Mutex<State>,
    /// How many relays are open (`MachinesState::relays` of DESIGN-34); not held up by the grace.
    count: watch::Sender<usize>,
    /// `MachinesState::browsers`.
    browsers: watch::Sender<usize>,
    grace: Duration,
}

/// The relays of this core.
#[derive(Clone)]
pub(crate) struct Relays(Arc<Inner>);

impl Relays {
    /// `browsers` is the count the quota service follows; `grace` how long the browser of the
    /// last relay is kept after it ends.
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

    /// How many relays are open, as it changes.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn count(&self) -> watch::Receiver<usize> {
        self.0.count.subscribe()
    }

    /// A relay counts until the guard is dropped.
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

    /// Gives `text` to every open relay to send; to how many.
    pub(crate) fn say(&self, text: &str) -> usize {
        let state = self.lock();
        for relay in state.open.values() {
            // Its guard is there as long as it is listed, and holds the receiver.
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
            // Outside the runtime (it is going away): nothing to wait for.
            Err(_) => self.end_grace(id),
        }
    }

    /// Ends grace `id` with no relay back, unless a relay ended it already.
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

/// One relay's socket, open while this is held.
pub(crate) struct RelayGuard {
    id: u64,
    said: UnboundedReceiver<String>,
    relays: Relays,
    /// The browser this relay holds in `MachinesState::browsers`.
    viewing: Option<Counted>,
}

impl RelayGuard {
    /// Gives `text` to this relay alone.
    pub(crate) fn say(&self, text: String) {
        if let Some(relay) = self.relays.lock().open.get(&self.id) {
            let _ = relay.send(text);
        }
    }

    /// The next text to send. Cancel-safe.
    pub(crate) async fn said(&mut self) -> String {
        match self.said.recv().await {
            Some(text) => text,
            // Not while this is held: the sender is listed until it is dropped.
            None => std::future::pending().await,
        }
    }

    /// The other Hub says `browsers` look at it: above 0 this relay holds one browser, 0 lets
    /// it go.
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
