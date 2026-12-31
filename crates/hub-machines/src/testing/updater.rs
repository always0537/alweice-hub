use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use crate::self_update::{AskedBy, Progress, Release, Stage, StartFailure, UpdateResult, Updater};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Prepare(AskedBy),
    Install(String, AskedBy),
    Discard,
}

#[derive(Default)]
pub struct FakeUpdater {
    latest: Mutex<Option<String>>,
    released: Mutex<Option<String>>,
    checks: Mutex<usize>,
    start: Mutex<Option<StartFailure>>,
    install: Mutex<Option<StartFailure>>,
    installed: Mutex<Vec<Option<Progress>>>,
    asked: Mutex<Vec<Asked>>,
    installing: Mutex<bool>,
    results: Mutex<VecDeque<Option<Progress>>>,
    result_delay: Mutex<Duration>,
    clears: Mutex<usize>,
    release: Mutex<Option<Release>>,
}

fn progress_of(results: Vec<Option<UpdateResult>>) -> Vec<Option<Progress>> {
    let progress = results.into_iter();
    progress.map(|result| result.map(Progress::from)).collect()
}

impl FakeUpdater {
    pub fn set_latest(&self, latest: Option<&str>) {
        *self.latest.lock().unwrap() = latest.map(str::to_string);
    }

    pub fn release(&self, version: &str) {
        *self.released.lock().unwrap() = Some(version.to_string());
    }

    pub fn checks(&self) -> usize {
        *self.checks.lock().unwrap()
    }

    pub fn set_start(&self, failure: Option<StartFailure>) {
        *self.start.lock().unwrap() = failure;
    }

    pub fn set_install(&self, failure: Option<StartFailure>) {
        *self.install.lock().unwrap() = failure;
    }

    pub fn set_ready(&self, to: &str, installed: Vec<Option<UpdateResult>>) {
        let to = to.to_string();
        self.set_progress(vec![Some(Progress {
            by: AskedBy::Web,
            stage: Stage::Ready { to },
        })]);
        *self.installed.lock().unwrap() = progress_of(installed);
    }

    pub fn set_results(&self, results: Vec<Option<UpdateResult>>) {
        self.set_progress(progress_of(results));
    }

    pub fn set_progress(&self, progress: Vec<Option<Progress>>) {
        *self.results.lock().unwrap() = progress.into();
    }

    pub fn set_installing(&self, installing: bool) {
        *self.installing.lock().unwrap() = installing;
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    fn ask(&self, asked: Asked, failure: &Mutex<Option<StartFailure>>) -> Result<(), StartFailure> {
        self.asked.lock().unwrap().push(asked);
        failure.lock().unwrap().clone().map_or(Ok(()), Err)
    }

    pub fn set_result_delay(&self, delay: Duration) {
        *self.result_delay.lock().unwrap() = delay;
    }

    pub fn set_release(&self, release: Release) {
        *self.release.lock().unwrap() = Some(release);
    }

    fn count(&self, is_wanted: fn(&Asked) -> bool) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|asked| is_wanted(asked)).count()
    }

    pub fn prepares(&self) -> usize {
        self.count(|asked| matches!(asked, Asked::Prepare(_)))
    }

    pub fn installs(&self) -> usize {
        self.count(|asked| matches!(asked, Asked::Install(..)))
    }

    pub fn discards(&self) -> usize {
        self.count(|asked| *asked == Asked::Discard)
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

    fn is_newer(&self, a: &str, b: &str) -> bool {
        let parse = |v: &str| -> Option<Vec<u64>> {
            let numbers = v.split_once('-').map_or(v, |(numbers, _)| numbers);
            numbers.split('.').map(|n| n.parse().ok()).collect()
        };
        matches!((parse(a), parse(b)), (Some(a), Some(b)) if a > b)
    }

    fn prepare(&self, by: AskedBy) -> Result<(), StartFailure> {
        self.ask(Asked::Prepare(by), &self.start)
    }

    fn install(&self, to: &str, by: AskedBy) -> Result<(), StartFailure> {
        self.ask(Asked::Install(to.to_string(), by), &self.install)?;
        let installed = std::mem::take(&mut *self.installed.lock().unwrap());
        self.results.lock().unwrap().extend(installed);
        Ok(())
    }

    fn discard(&self) {
        self.asked.lock().unwrap().push(Asked::Discard);
    }

    fn installing(&self) -> bool {
        *self.installing.lock().unwrap()
    }

    fn result(&self) -> Option<Progress> {
        std::thread::sleep(*self.result_delay.lock().unwrap());
        let mut results = self.results.lock().unwrap();
        if results.len() > 1 {
            results.pop_front().flatten()
        } else {
            results.front().cloned().flatten()
        }
    }

    fn clear(&self) {
        *self.clears.lock().unwrap() += 1;
        self.results.lock().unwrap().clear();
    }

    fn release(&self, _: &str) -> Release {
        let release = self.release.lock().unwrap().clone();
        release.unwrap_or(Release::Off)
    }
}
