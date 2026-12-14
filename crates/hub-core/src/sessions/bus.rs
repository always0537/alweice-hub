//! The event bus of the sessions (DESIGN-05 I3, ADR-04-3): one line of numbered messages for
//! every session, kept for this run of the core only. Each message gets the next `seq` (from 1);
//! the last [`BUFFER`] are kept so a window that reconnects gets what it missed, and every
//! subscriber gets the new ones through a broadcast channel.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;

#[cfg(test)]
mod tests;

/// How many messages are kept for replay.
pub const BUFFER: usize = 10_000;

/// How many messages a subscriber may fall behind before it is cut off (DESIGN-05 K127).
pub const DEFAULT_CAPACITY: usize = 1_024;

/// One message. JSON:
/// `{"machine":"local","seq":1235,"type":"session.text","session":"01JF9Q…","data":{…}}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BusEvent {
    /// Always `"local"` in this version.
    pub machine: &'static str,
    /// `0` for `hello`; the `seq` when it was sent for `resync`.
    pub seq: u64,
    #[serde(rename = "type")]
    pub kind: String,
    /// The Hub's session id; `null` for `hello` and `resync`.
    pub session: Option<String>,
    pub data: Value,
}

impl BusEvent {
    fn new(seq: u64, kind: &str, session: Option<&str>, data: Value) -> BusEvent {
        BusEvent {
            machine: "local",
            seq,
            kind: kind.to_string(),
            session: session.map(str::to_string),
            data,
        }
    }
}

struct State {
    seq: u64,
    buffer: VecDeque<Arc<BusEvent>>,
    sender: broadcast::Sender<Arc<BusEvent>>,
}

/// The bus of one run of the core.
pub(super) struct Bus {
    run: String,
    state: Mutex<State>,
}

impl Bus {
    pub(super) fn new() -> Bus {
        Bus {
            run: ulid::Ulid::new().to_string(),
            state: Mutex::new(State {
                seq: 0,
                buffer: VecDeque::new(),
                sender: broadcast::channel(DEFAULT_CAPACITY).0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Replaces the broadcast channel with one of `capacity`; only before any subscriber.
    pub(super) fn set_capacity(&self, capacity: usize) {
        self.lock().sender = broadcast::channel(capacity.max(1)).0;
    }

    pub(super) fn run(&self) -> &str {
        &self.run
    }

    pub(super) fn seq(&self) -> u64 {
        self.lock().seq
    }

    /// Numbers, keeps and sends a message; returns its `seq`.
    pub(super) fn publish(&self, kind: &str, session: Option<&str>, data: Value) -> u64 {
        let mut state = self.lock();
        state.seq += 1;
        let event = Arc::new(BusEvent::new(state.seq, kind, session, data));
        if state.buffer.len() == BUFFER {
            state.buffer.pop_front();
        }
        state.buffer.push_back(event.clone());
        // No subscriber is not an error.
        let _ = state.sender.send(event);
        state.seq
    }

    /// `hello`, then what came after `since` (or `resync` when that cannot be given), then the
    /// new messages. The replay and the receiver are taken under the lock `publish` takes, so
    /// nothing is lost or given twice between them. `hello` gives the `seq` of that moment
    /// (`data.seq`, DESIGN-34 I2): what has a `seq` up to it was there before.
    pub(super) fn subscribe(&self, since: u64, run: Option<&str>) -> Subscription {
        let state = self.lock();
        let mut backlog = VecDeque::new();
        backlog.push_back(Arc::new(BusEvent::new(
            0,
            "hello",
            None,
            serde_json::json!({ "run": self.run, "seq": state.seq }),
        )));
        let oldest = state.buffer.front().map_or(state.seq + 1, |e| e.seq);
        let other_run = run.is_some_and(|r| r != self.run);
        let missing = state.seq > since && oldest > since + 1;
        if other_run || missing {
            backlog.push_back(Arc::new(BusEvent::new(
                state.seq,
                "resync",
                None,
                serde_json::json!({}),
            )));
        } else {
            backlog.extend(state.buffer.iter().filter(|e| e.seq > since).cloned());
        }
        Subscription {
            backlog,
            seq: state.seq,
            receiver: Some(state.sender.subscribe()),
        }
    }
}

/// What one subscriber gets, in order.
pub struct Subscription {
    backlog: VecDeque<Arc<BusEvent>>,
    /// The bus's `seq` when it subscribed.
    seq: u64,
    /// `None` once cut off.
    receiver: Option<broadcast::Receiver<Arc<BusEvent>>>,
}

impl Subscription {
    /// Adds `key` to the `data` of `hello`.
    pub(crate) fn add_to_hello(&mut self, key: &str, value: Value) {
        if let Some(hello) = self.backlog.front_mut()
            && hello.kind == "hello"
            && let Some(data) = Arc::make_mut(hello).data.as_object_mut()
        {
            data.insert(key.to_string(), value);
        }
    }

    /// A message for this subscriber alone, after the replay. It takes the `seq` the bus had
    /// when it subscribed, as `resync` does, not a new one: the others would see a gap.
    pub(crate) fn add_after_replay(&mut self, kind: &str, data: Value) {
        self.backlog
            .push_back(Arc::new(BusEvent::new(self.seq, kind, None, data)));
    }

    /// The next message. `None` for good once the subscriber fell too far behind (or the
    /// sessions are gone): the connection is to be closed then. Cancel-safe.
    pub async fn next(&mut self) -> Option<Arc<BusEvent>> {
        if let Some(event) = self.backlog.pop_front() {
            return Some(event);
        }
        let receiver = self.receiver.as_mut()?;
        match receiver.recv().await {
            Ok(event) => Some(event),
            Err(_) => {
                self.receiver = None;
                None
            }
        }
    }
}
