//! Whether another Hub relays this core now (DESIGN-34 I2, "本機在不在"): while one does, it
//! pushes this core's notices itself, so this core pushes none of its own.
//!
//! A relay is there while its event socket (`relay=1`) is open. When the last one ends, it
//! still counts for a grace time ([`crate::events::RELAY_GRACE`]): a relay that drops and
//! reconnects must not let a notice through twice. In the grace the notices are held and the
//! browser the socket held for the quota service is kept. A relay connecting in the grace ends
//! it: the held notices are dropped (that Hub sends them from the events it replays) and the
//! kept browser moves to the new socket, so the count never falls to 0 and back (which would
//! read every quota again). With no relay by the end of it, the held notices go out in order
//! and the browser is let go.
//!
//! When a relay ends while others are still open, its browser is let go at once: only the last
//! one's is kept, so at most one ever is.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::events::Counted;
use crate::sessions::Notice;

#[cfg(test)]
mod tests;

/// A notice whose title has been read, ready to push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ready {
    pub notice: Notice,
    pub title: String,
}

struct Grace {
    /// Tells this grace from a later one, for its timer.
    id: u64,
    /// The browser the last relay held, if it held one.
    kept: Option<Counted>,
    held: Vec<Ready>,
}

struct State {
    open: usize,
    grace: Option<Grace>,
    graces: u64,
}

struct Inner {
    state: Mutex<State>,
    /// Held while the notifier publishes a notice and asks about it, and while a relay
    /// subscribes and connects: otherwise a notice published just after the subscription
    /// but asked about just before the connect would be pushed by both Hubs, and one in the
    /// other order by neither.
    order: Mutex<()>,
    /// How many relays are open (`AppState::relays` of DESIGN-34); not held up by the grace.
    count: watch::Sender<usize>,
    /// `AppState::browsers`.
    browsers: watch::Sender<usize>,
    grace: Duration,
    /// Where the notices held in a grace go once it ends with no relay.
    released: UnboundedSender<Vec<Ready>>,
}

/// The relays of this core.
#[derive(Clone)]
pub(crate) struct Relays(Arc<Inner>);

impl Relays {
    /// `browsers` is the count the quota service follows; `grace` how long the last relay
    /// still counts after it ends. The receiver gets the notices to push once a grace ends.
    pub(crate) fn new(
        browsers: watch::Sender<usize>,
        grace: Duration,
    ) -> (Relays, UnboundedReceiver<Vec<Ready>>) {
        let (released, receiver) = unbounded_channel();
        let relays = Relays(Arc::new(Inner {
            state: Mutex::new(State {
                open: 0,
                grace: None,
                graces: 0,
            }),
            order: Mutex::new(()),
            count: watch::Sender::new(0),
            browsers,
            grace,
            released,
        }));
        (relays, receiver)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn order(&self) -> MutexGuard<'_, ()> {
        self.0.order.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A relay's socket opens: `subscribe` takes its events, and it counts until the guard is
    /// dropped.
    pub(crate) fn subscribe_and_connect<T>(
        &self,
        subscribe: impl FnOnce() -> T,
    ) -> (T, RelayGuard) {
        let _order = self.order();
        let subscription = subscribe();
        (subscription, self.connect())
    }

    /// `publish` puts `ready` on the bus; then the answer of [`Relays::push_or_hold`].
    pub(crate) fn publish_then_push_or_hold(
        &self,
        publish: impl FnOnce(),
        ready: Ready,
    ) -> Option<Ready> {
        let _order = self.order();
        publish();
        self.push_or_hold(ready)
    }

    /// How many relays are open, as it changes.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn count(&self) -> watch::Receiver<usize> {
        self.0.count.subscribe()
    }

    /// A relay counts until the guard is dropped.
    fn connect(&self) -> RelayGuard {
        let mut state = self.lock();
        state.open += 1;
        self.0.count.send_replace(state.open);
        let ended = state.grace.take();
        drop(state);
        RelayGuard {
            relays: self.clone(),
            viewing: ended.and_then(|grace| grace.kept),
        }
    }

    /// The notifier's question for `ready`: `Some` to push it now, `None` when a relay pushes it
    /// (dropped) or it is held for the grace.
    fn push_or_hold(&self, ready: Ready) -> Option<Ready> {
        let mut state = self.lock();
        if state.open > 0 {
            return None;
        }
        match &mut state.grace {
            Some(grace) => {
                grace.held.push(ready);
                None
            }
            None => Some(ready),
        }
    }

    fn disconnect(&self, viewing: Option<Counted>) {
        let mut state = self.lock();
        state.open -= 1;
        self.0.count.send_replace(state.open);
        if state.open > 0 {
            drop(state);
            drop(viewing);
            return;
        }
        state.graces += 1;
        let id = state.graces;
        state.grace = Some(Grace {
            id,
            kept: viewing,
            held: Vec::new(),
        });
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
        if !grace.held.is_empty() {
            // The notifier gone: the core stops, nothing is pushed any more.
            let _ = self.0.released.send(grace.held);
        }
    }
}

/// One relay's socket, open while this is held.
pub(crate) struct RelayGuard {
    relays: Relays,
    /// The browser this relay holds in `AppState::browsers`.
    viewing: Option<Counted>,
}

impl RelayGuard {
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
        self.relays.disconnect(viewing);
    }
}
