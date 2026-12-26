//! An [`Updater`] whose answers a test sets, and that counts what the core asked of it.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use hub_core::self_update::{Release, StartFailure, UpdateResult, Updater};

#[derive(Default)]
pub struct FakeUpdater {
    latest: Mutex<Option<String>>,
    /// What the next `check()` finds.
    released: Mutex<Option<String>>,
    checks: Mutex<usize>,
    start: Mutex<Option<StartFailure>>,
    /// What `result()` answers, in order; the last one again once the list is down to it.
    /// Empty answers `None`.
    results: Mutex<VecDeque<Option<UpdateResult>>>,
    /// How long `result()` takes.
    result_delay: Mutex<Duration>,
    starts: Mutex<usize>,
    clears: Mutex<usize>,
    release: Mutex<Option<Release>>,
}

impl FakeUpdater {
    pub fn set_latest(&self, latest: Option<&str>) {
        *self.latest.lock().unwrap() = latest.map(str::to_string);
    }

    /// `latest()` answers this after the next `check()`.
    pub fn release(&self, version: &str) {
        *self.released.lock().unwrap() = Some(version.to_string());
    }

    pub fn checks(&self) -> usize {
        *self.checks.lock().unwrap()
    }

    /// `None`: `start()` succeeds.
    pub fn set_start(&self, failure: Option<StartFailure>) {
        *self.start.lock().unwrap() = failure;
    }

    pub fn set_results(&self, results: Vec<Option<UpdateResult>>) {
        *self.results.lock().unwrap() = results.into();
    }

    pub fn set_result_delay(&self, delay: Duration) {
        *self.result_delay.lock().unwrap() = delay;
    }

    pub fn set_release(&self, release: Release) {
        *self.release.lock().unwrap() = Some(release);
    }

    pub fn starts(&self) -> usize {
        *self.starts.lock().unwrap()
    }

    pub fn clears(&self) -> usize {
        *self.clears.lock().unwrap()
    }
}

impl Updater for FakeUpdater {
    fn latest(&self) -> Option<String> {
        self.latest.lock().unwrap().clone()
    }

    fn check(&self) {
        *self.checks.lock().unwrap() += 1;
        if let Some(found) = self.released.lock().unwrap().take() {
            *self.latest.lock().unwrap() = Some(found);
        }
    }

    /// Dotted numbers; a `-suffix` is left out (`connect_for_test` machines report
    /// `0.0.0-test`).
    fn is_newer(&self, a: &str, b: &str) -> bool {
        let parse = |v: &str| -> Option<Vec<u64>> {
            let numbers = v.split_once('-').map_or(v, |(numbers, _)| numbers);
            numbers.split('.').map(|n| n.parse().ok()).collect()
        };
        matches!((parse(a), parse(b)), (Some(a), Some(b)) if a > b)
    }

    fn start(&self) -> Result<(), StartFailure> {
        *self.starts.lock().unwrap() += 1;
        match self.start.lock().unwrap().clone() {
            None => Ok(()),
            Some(failure) => Err(failure),
        }
    }

    fn result(&self) -> Option<UpdateResult> {
        std::thread::sleep(*self.result_delay.lock().unwrap());
        let mut results = self.results.lock().unwrap();
        if results.len() > 1 {
            results.pop_front().flatten()
        } else {
            results.front().cloned().flatten()
        }
    }

    /// Like deleting the file: `result()` answers `None` from now on.
    fn clear(&self) {
        *self.clears.lock().unwrap() += 1;
        self.results.lock().unwrap().clear();
    }

    /// `Off` unless [`FakeUpdater::set_release`] says otherwise.
    fn release(&self, _: &str) -> Release {
        let release = self.release.lock().unwrap().clone();
        release.unwrap_or(Release::Off)
    }
}
