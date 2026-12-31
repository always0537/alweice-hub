use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

use crate::terminals::lock;

#[cfg(test)]
mod tests;

struct Beat {
    n: u64,
    issued: Instant,
}

pub(crate) struct Beats {
    stale_after: Duration,
    recent: Mutex<Recent>,
}

#[derive(Default)]
struct Recent {
    beats: VecDeque<Beat>,
    held_since: Option<Instant>,
}

impl Beats {
    pub(crate) fn new(stale_after: Duration) -> Beats {
        Beats {
            stale_after,
            recent: Mutex::default(),
        }
    }

    pub(crate) fn issue(&self) -> u64 {
        let mut recent = lock(&self.recent);
        let n = recent.beats.back().map_or(1, |last| last.n + 1);
        if recent.held_since.is_none() {
            let stale_after = self.stale_after;
            recent.beats.retain(|b| b.issued.elapsed() < stale_after);
        }
        recent.beats.push_back(Beat {
            n,
            issued: Instant::now(),
        });
        n
    }

    pub(crate) fn is_fresh(&self, n: u64) -> bool {
        let recent = lock(&self.recent);
        let beat = recent.beats.iter().find(|beat| beat.n == n);
        beat.is_some_and(|beat| beat.issued.elapsed() < self.stale_after)
    }

    pub(crate) async fn without_aging<T>(&self, wait: impl Future<Output = T>) -> T {
        let held_since = Instant::now();
        lock(&self.recent).held_since = Some(held_since);
        let done = wait.await;
        let mut recent = lock(&self.recent);
        recent.held_since = None;
        for beat in &mut recent.beats {
            beat.issued += beat.issued.max(held_since).elapsed();
        }
        done
    }
}
