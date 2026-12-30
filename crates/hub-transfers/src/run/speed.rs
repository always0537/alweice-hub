use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

const WINDOW: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub(crate) struct Speed {
    running: Option<Instant>,
    samples: VecDeque<(Instant, u64)>,
}

impl Speed {
    pub(crate) fn start(&mut self, at: Instant, bytes: u64) {
        self.running = Some(at);
        self.samples.clear();
        self.samples.push_back((at, bytes));
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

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

pub(crate) fn eta(bytes: u64, done: u64, speed: Option<u64>) -> Option<u64> {
    let speed = speed.filter(|s| *s > 0)?;
    Some(bytes.saturating_sub(done).div_ceil(speed))
}
