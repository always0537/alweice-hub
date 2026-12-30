use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;

pub const BUFFER: usize = 10_000;

pub const DEFAULT_CAPACITY: usize = 1_024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BusEvent {
    pub machine: &'static str,
    pub seq: u64,
    #[serde(rename = "type")]
    pub kind: String,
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

pub struct Bus {
    run: String,
    state: Mutex<State>,
}

impl Default for Bus {
    fn default() -> Bus {
        Bus::new()
    }
}

impl Bus {
    pub fn new() -> Bus {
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

    pub fn set_capacity(&self, capacity: usize) {
        self.lock().sender = broadcast::channel(capacity.max(1)).0;
    }

    pub fn run(&self) -> &str {
        &self.run
    }

    pub fn seq(&self) -> u64 {
        self.lock().seq
    }

    pub fn publish(&self, kind: &str, session: Option<&str>, data: Value) -> u64 {
        let mut state = self.lock();
        state.seq += 1;
        let event = Arc::new(BusEvent::new(state.seq, kind, session, data));
        if state.buffer.len() == BUFFER {
            state.buffer.pop_front();
        }
        state.buffer.push_back(event.clone());
        let _ = state.sender.send(event);
        state.seq
    }

    pub fn subscribe(&self, since: u64, run: Option<&str>) -> Subscription {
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

pub struct Subscription {
    backlog: VecDeque<Arc<BusEvent>>,
    seq: u64,
    receiver: Option<broadcast::Receiver<Arc<BusEvent>>>,
}

impl Subscription {
    pub fn add_to_hello(&mut self, key: &str, value: Value) {
        if let Some(hello) = self.backlog.front_mut()
            && hello.kind == "hello"
            && let Some(data) = Arc::make_mut(hello).data.as_object_mut()
        {
            data.insert(key.to_string(), value);
        }
    }

    pub fn add_after_replay(&mut self, kind: &str, data: Value) {
        self.backlog
            .push_back(Arc::new(BusEvent::new(self.seq, kind, None, data)));
    }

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
