use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::terminals::lock;

struct Beat {
    n: u64,
    issued: Instant,
}

pub(crate) struct Beats {
    stale_after: Duration,
    recent: Mutex<VecDeque<Beat>>,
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
        let n = recent.back().map_or(1, |last| last.n + 1);
        while recent.len() > 1 && recent[0].issued.elapsed() >= self.stale_after {
            recent.pop_front();
        }
        recent.push_back(Beat {
            n,
            issued: Instant::now(),
        });
        n
    }

    pub(crate) fn is_fresh(&self, n: u64) -> bool {
        let recent = lock(&self.recent);
        let beat = recent.iter().find(|beat| beat.n == n);
        beat.is_some_and(|beat| beat.issued.elapsed() < self.stale_after)
    }
}
