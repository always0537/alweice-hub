//! The app's state (loading, running, stopped, startFailed) and the core it watches.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::core_policy::RestartCounter;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Loading,
    Running,
    Stopped,
    StartFailed,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Loading => "loading",
            Kind::Running => "running",
            Kind::Stopped => "stopped",
            Kind::StartFailed => "startFailed",
        }
    }
}

/// The core server currently bound, as the watchdog sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    pub port: u16,
    pub since: Instant,
    /// Changes with every bind, so the watchdog can start counting afresh.
    pub generation: u64,
    pub answered: bool,
}

#[derive(Debug)]
struct Inner {
    kind: Kind,
    bound: Option<Bound>,
    generation: u64,
    restarts: RestartCounter,
}

#[derive(Debug)]
pub struct Status {
    inner: Mutex<Inner>,
}

impl Status {
    pub fn new() -> Status {
        Status {
            inner: Mutex::new(Inner {
                kind: Kind::Loading,
                bound: None,
                generation: 0,
                restarts: RestartCounter::default(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn kind(&self) -> Kind {
        self.lock().kind
    }

    pub fn port(&self) -> Option<u16> {
        self.lock().bound.map(|b| b.port)
    }

    /// `true` when it changed.
    pub fn set_kind(&self, kind: Kind) -> bool {
        let mut inner = self.lock();
        let changed = inner.kind != kind;
        inner.kind = kind;
        changed
    }

    pub fn bound(&self) -> Option<Bound> {
        self.lock().bound
    }

    pub fn core_bound(&self, port: u16) {
        let mut inner = self.lock();
        inner.generation += 1;
        let generation = inner.generation;
        inner.bound = Some(Bound {
            port,
            since: Instant::now(),
            generation,
            answered: false,
        });
    }

    /// The core stopped serving. Returns whether it had answered a probe and how long it served.
    pub fn core_unbound(&self) -> (bool, Option<Duration>) {
        match self.lock().bound.take() {
            Some(b) => (b.answered, Some(b.since.elapsed())),
            None => (false, None),
        }
    }

    /// A probe of `generation` got an answer.
    pub fn core_answered(&self, generation: u64) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        if let Some(b) = inner.bound.as_mut().filter(|b| b.generation == generation) {
            b.answered = true;
            inner.restarts.answered();
        }
    }

    pub fn with_restarts<T>(&self, f: impl FnOnce(&mut RestartCounter) -> T) -> T {
        f(&mut self.lock().restarts)
    }
}
