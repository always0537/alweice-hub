//! When the watchdog restarts the core or the whole app. Pure; the numbers come from the design
//! (DESIGN-05, ADR-031) and must not change.
// The watchdog uses the probe rules from the commit that completes it.
#![allow(dead_code)]

use std::time::Duration;

use hub_core::Probe;

pub const PROBE_INTERVAL: Duration = Duration::from_secs(5);
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// Timeouts this soon after the core bound its port do not count; refusals do.
pub const TIMEOUT_GRACE: Duration = Duration::from_secs(15);
pub const REFUSED_LIMIT: u32 = 2;
pub const TIMEOUT_LIMIT: u32 = 3;
/// A core that answered and has run this long resets the restart counts.
pub const HEALTHY_AFTER: Duration = Duration::from_secs(60);
/// Restarts in a row that never answered before the window shows startFailed.
pub const START_FAILED_AFTER: u32 = 3;
pub const HANG_RESTART_LIMIT: u32 = 3;
const MAX_BACKOFF_SECS: u64 = 30;

/// The wait before the next attempt after `failures` attempts in a row ended: 1, 2, 4, ... 30 s.
pub fn backoff(failures: u32) -> Duration {
    let exp = failures.saturating_sub(1).min(5);
    Duration::from_secs((1u64 << exp).min(MAX_BACKOFF_SECS))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Running,
    /// Refused, reset or any other failure but a timeout: the core is gone.
    Refused,
    Timeout,
}

pub fn classify(probe: &Probe) -> Outcome {
    match probe {
        Probe::Running(_) => Outcome::Running,
        Probe::Foreign(hub_core::ForeignKind::Timeout) => Outcome::Timeout,
        Probe::Stopped | Probe::Foreign(_) => Outcome::Refused,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Answered,
    Wait,
    RestartCore,
    Hung,
}

/// Counts probe results in a row for one bound core.
#[derive(Clone, Debug, Default)]
pub struct ProbeCounter {
    refused: u32,
    timeouts: u32,
}

impl ProbeCounter {
    pub fn observe(&mut self, outcome: Outcome, since_bound: Duration) -> Verdict {
        match outcome {
            Outcome::Running => {
                *self = ProbeCounter::default();
                Verdict::Answered
            }
            Outcome::Refused => {
                self.timeouts = 0;
                self.refused += 1;
                if self.refused >= REFUSED_LIMIT {
                    *self = ProbeCounter::default();
                    Verdict::RestartCore
                } else {
                    Verdict::Wait
                }
            }
            Outcome::Timeout if since_bound < TIMEOUT_GRACE => Verdict::Wait,
            Outcome::Timeout => {
                self.refused = 0;
                self.timeouts += 1;
                if self.timeouts >= TIMEOUT_LIMIT {
                    *self = ProbeCounter::default();
                    Verdict::Hung
                } else {
                    Verdict::Wait
                }
            }
        }
    }
}

/// The core's restart counts, kept by the core thread.
#[derive(Clone, Debug, Default)]
pub struct RestartCounter {
    /// Attempts in a row that ended; sets the backoff.
    failures: u32,
    /// Restarts in a row that ended without answering a probe.
    unanswered: u32,
}

impl RestartCounter {
    /// An attempt (binding the port and serving) ended. `was_restart` is false only for the
    /// first attempt of this process; `ran` is how long it served (`None`: it never bound).
    /// Returns the wait before the next attempt.
    pub fn attempt_ended(
        &mut self,
        was_restart: bool,
        answered: bool,
        ran: Option<Duration>,
    ) -> Duration {
        if answered && ran.is_some_and(|r| r >= HEALTHY_AFTER) {
            self.failures = 0;
        }
        self.failures += 1;
        if answered {
            self.unanswered = 0;
        } else if was_restart {
            self.unanswered += 1;
        }
        backoff(self.failures)
    }

    pub fn failures(&self) -> u32 {
        self.failures
    }

    pub fn answered(&mut self) {
        self.unanswered = 0;
    }

    pub fn healthy(&mut self) {
        self.failures = 0;
        self.unanswered = 0;
    }

    pub fn start_failed(&self) -> bool {
        self.unanswered >= START_FAILED_AFTER
    }
}

/// Whether a core that answered and has run `since_bound` resets the counts.
pub fn is_healthy(answered: bool, since_bound: Duration) -> bool {
    answered && since_bound >= HEALTHY_AFTER
}

/// Whether the app may restart itself once more after `hang_restarts` restarts for hangs.
pub fn may_restart_for_hang(hang_restarts: u32) -> bool {
    hang_restarts < HANG_RESTART_LIMIT
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::{ForeignKind, HubInfo};

    const LATE: Duration = Duration::from_secs(20);
    const EARLY: Duration = Duration::from_secs(3);

    #[test]
    fn backoff_sequence() {
        let seq: Vec<u64> = (1..=7).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(seq, [1, 2, 4, 8, 16, 30, 30]);
        assert_eq!(backoff(100).as_secs(), 30);
    }

    #[test]
    fn classify_probe_results() {
        let info = HubInfo {
            version: "0.2.0".to_string(),
            api: 1,
            pid: 1,
            exec_path: String::new(),
        };
        assert_eq!(classify(&Probe::Running(info)), Outcome::Running);
        assert_eq!(classify(&Probe::Stopped), Outcome::Refused);
        assert_eq!(
            classify(&Probe::Foreign(ForeignKind::Reset)),
            Outcome::Refused
        );
        assert_eq!(
            classify(&Probe::Foreign(ForeignKind::Other)),
            Outcome::Refused
        );
        assert_eq!(
            classify(&Probe::Foreign(ForeignKind::Timeout)),
            Outcome::Timeout
        );
    }

    #[test]
    fn one_refusal_waits_two_restart() {
        let mut c = ProbeCounter::default();
        assert_eq!(c.observe(Outcome::Refused, LATE), Verdict::Wait);
        assert_eq!(c.observe(Outcome::Refused, LATE), Verdict::RestartCore);
        assert_eq!(c.observe(Outcome::Refused, LATE), Verdict::Wait);
    }

    #[test]
    fn refusals_count_during_the_grace_period() {
        let mut c = ProbeCounter::default();
        assert_eq!(c.observe(Outcome::Refused, EARLY), Verdict::Wait);
        assert_eq!(c.observe(Outcome::Refused, EARLY), Verdict::RestartCore);
    }

    #[test]
    fn timeouts_during_the_grace_period_do_not_count() {
        let mut c = ProbeCounter::default();
        for _ in 0..5 {
            assert_eq!(c.observe(Outcome::Timeout, EARLY), Verdict::Wait);
        }
        assert_eq!(c.observe(Outcome::Timeout, TIMEOUT_GRACE), Verdict::Wait);
        assert_eq!(c.observe(Outcome::Timeout, LATE), Verdict::Wait);
        assert_eq!(c.observe(Outcome::Timeout, LATE), Verdict::Hung);
    }

    #[test]
    fn two_timeouts_wait_three_hang() {
        let mut c = ProbeCounter::default();
        assert_eq!(c.observe(Outcome::Timeout, LATE), Verdict::Wait);
        assert_eq!(c.observe(Outcome::Timeout, LATE), Verdict::Wait);
        assert_eq!(c.observe(Outcome::Timeout, LATE), Verdict::Hung);
    }

    #[test]
    fn an_answer_breaks_the_run() {
        let mut c = ProbeCounter::default();
        c.observe(Outcome::Timeout, LATE);
        c.observe(Outcome::Timeout, LATE);
        assert_eq!(c.observe(Outcome::Running, LATE), Verdict::Answered);
        assert_eq!(c.observe(Outcome::Timeout, LATE), Verdict::Wait);
        c.observe(Outcome::Refused, LATE);
        assert_eq!(c.observe(Outcome::Running, LATE), Verdict::Answered);
        assert_eq!(c.observe(Outcome::Refused, LATE), Verdict::Wait);
    }

    #[test]
    fn three_unanswered_restarts_mean_start_failed() {
        let mut r = RestartCounter::default();
        // The first attempt is not a restart.
        assert_eq!(r.attempt_ended(false, false, None), Duration::from_secs(1));
        assert!(!r.start_failed());
        assert_eq!(r.attempt_ended(true, false, None), Duration::from_secs(2));
        assert_eq!(r.attempt_ended(true, false, None), Duration::from_secs(4));
        assert!(!r.start_failed());
        r.attempt_ended(true, false, None);
        assert!(r.start_failed());
    }

    #[test]
    fn an_answer_after_a_restart_clears_unanswered() {
        let mut r = RestartCounter::default();
        r.attempt_ended(false, false, None);
        r.attempt_ended(true, false, None);
        r.attempt_ended(true, false, None);
        r.answered();
        assert!(!r.start_failed());
        r.attempt_ended(true, true, Some(Duration::from_secs(5)));
        r.attempt_ended(true, false, None);
        r.attempt_ended(true, false, None);
        assert!(!r.start_failed());
    }

    #[test]
    fn sixty_healthy_seconds_reset_the_backoff() {
        let mut r = RestartCounter::default();
        for _ in 0..4 {
            r.attempt_ended(true, false, None);
        }
        assert_eq!(
            r.attempt_ended(true, true, Some(Duration::from_secs(59))),
            Duration::from_secs(16)
        );
        assert_eq!(
            r.attempt_ended(true, true, Some(HEALTHY_AFTER)),
            Duration::from_secs(1)
        );
        assert!(is_healthy(true, HEALTHY_AFTER));
        assert!(!is_healthy(false, HEALTHY_AFTER));
        assert!(!is_healthy(true, Duration::from_secs(59)));
    }

    #[test]
    fn hang_restarts_stop_after_three() {
        assert!(may_restart_for_hang(0));
        assert!(may_restart_for_hang(2));
        assert!(!may_restart_for_hang(3));
    }
}
