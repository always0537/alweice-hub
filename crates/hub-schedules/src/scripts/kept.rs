use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::watch;
use tokio::time::{Instant, timeout};

use super::{ScriptAnswer, ScriptRequest};

const KEPT: Duration = Duration::from_secs(24 * 60 * 60);

const STOP_GRACE: Duration = Duration::from_secs(2);

#[async_trait]
pub(crate) trait Runner: Send + Sync {
    async fn run(&self, request: &ScriptRequest) -> ScriptAnswer;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NotHere;

struct Ended {
    at: Instant,
    answer: ScriptAnswer,
}

type Run = watch::Receiver<Option<Ended>>;

pub(crate) struct KeptRuns {
    runner: Arc<dyn Runner>,
    wait: Duration,
    runs: Mutex<HashMap<String, Run>>,
    stopping: watch::Sender<bool>,
}

fn is_kept(run: &Run) -> bool {
    let ended = run.borrow();
    ended.as_ref().is_none_or(|ended| ended.at.elapsed() < KEPT)
}

impl KeptRuns {
    pub(crate) fn new(runner: Arc<dyn Runner>, wait: Duration) -> KeptRuns {
        KeptRuns {
            runner,
            wait,
            runs: Mutex::default(),
            stopping: watch::Sender::new(false),
        }
    }

    fn runs(&self) -> MutexGuard<'_, HashMap<String, Run>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) async fn ask(&self, request: ScriptRequest) -> Result<ScriptAnswer, NotHere> {
        let mut run = self.run_of(request).ok_or(NotHere)?;
        match timeout(self.wait, run.wait_for(Option::is_some)).await {
            Ok(Ok(ended)) => ended
                .as_ref()
                .map(|ended| ended.answer.clone())
                .ok_or(NotHere),
            Ok(Err(_)) => Err(NotHere),
            Err(_) => Ok(ScriptAnswer::Running),
        }
    }

    fn run_of(&self, request: ScriptRequest) -> Option<Run> {
        let mut runs = self.runs();
        runs.retain(|_, run| is_kept(run));
        if let Some(run) = runs.get(&request.id) {
            return Some(run.clone());
        }
        if request.ask || *self.stopping.borrow() {
            return None;
        }
        let id = request.id.clone();
        let run = self.begin(request);
        runs.insert(id, run.clone());
        Some(run)
    }

    fn begin(&self, request: ScriptRequest) -> Run {
        let (sender, run) = watch::channel(None);
        let (runner, mut stopping) = (self.runner.clone(), self.stopping.subscribe());
        tokio::spawn(async move {
            let answer = tokio::select! {
                answer = runner.run(&request) => answer,
                _ = stopping.wait_for(|stopping| *stopping) => return,
            };
            sender.send_replace(Some(Ended {
                at: Instant::now(),
                answer,
            }));
        });
        run
    }

    pub(crate) async fn stop(&self) {
        self.stopping.send_replace(true);
        let runs: Vec<Run> = self.runs().values().cloned().collect();
        let all_end = async {
            for mut run in runs {
                let _ = run.wait_for(Option::is_some).await;
            }
        };
        let _ = timeout(STOP_GRACE, all_end).await;
    }
}
