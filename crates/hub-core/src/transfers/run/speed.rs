//! How fast a running transfer goes: bytes a second over the last 10 seconds.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

/// How far back the speed looks.
const WINDOW: Duration = Duration::from_secs(10);
/// How long a transfer runs before it has a speed.
const SETTLE: Duration = Duration::from_secs(2);

/// The bytes done at moments while running.
#[derive(Debug, Default)]
pub(crate) struct Speed {
    /// Since when it runs; `None` while it does not.
    running: Option<Instant>,
    samples: VecDeque<(Instant, u64)>,
}

impl Speed {
    /// It runs from `at` on, with `bytes` done; what was seen before no longer counts.
    pub(crate) fn start(&mut self, at: Instant, bytes: u64) {
        self.running = Some(at);
        self.samples.clear();
        self.samples.push_back((at, bytes));
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// It no longer runs.
    pub(crate) fn stop(&mut self) {
        self.running = None;
        self.samples.clear();
    }

    pub(crate) fn sample(&mut self, at: Instant, bytes: u64) {
        if self.running.is_none() {
            return;
        }
        self.samples.push_back((at, bytes));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| at.duration_since(*t) > WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// Bytes a second at `now` with `bytes` done; `None` while it does not run, before it ran
    /// [`SETTLE`], or when nothing can be told.
    pub(crate) fn rate(&self, now: Instant, bytes: u64) -> Option<u64> {
        let since = self.running?;
        if now.duration_since(since) < SETTLE {
            return None;
        }
        let (at, before) = self
            .samples
            .iter()
            .find(|(t, _)| now.duration_since(*t) <= WINDOW)?;
        let secs = now.duration_since(*at).as_secs_f64();
        if secs <= 0.0 {
            return None;
        }
        Some((bytes.saturating_sub(*before) as f64 / secs).round() as u64)
    }
}

/// Seconds left for `bytes - done` at `speed`, rounded up; `None` without a speed.
// For PRD39-S4b's I11, which reads the speed of the transfer that runs.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn eta(bytes: u64, done: u64, speed: Option<u64>) -> Option<u64> {
    let speed = speed.filter(|s| *s > 0)?;
    Some(bytes.saturating_sub(done).div_ceil(speed))
}
