use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;
use tokio::task::AbortHandle;

struct Turn<T> {
    result: watch::Receiver<Option<T>>,
    work: AbortHandle,
}

pub(crate) struct Turns<T> {
    running: Mutex<HashMap<String, Turn<T>>>,
}

struct EndOfTurn<T> {
    turns: Arc<Turns<T>>,
    key: String,
}

impl<T> Drop for EndOfTurn<T> {
    fn drop(&mut self) {
        self.turns.lock().remove(&self.key);
    }
}

impl<T> Turns<T> {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Turn<T>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: Clone + Send + Sync + 'static> Turns<T> {
    pub(crate) fn new() -> Arc<Turns<T>> {
        Arc::new(Turns {
            running: Mutex::default(),
        })
    }

    pub(crate) async fn join_or_start(
        self: &Arc<Self>,
        key: &str,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Option<T> {
        let mut result = {
            let mut running = self.lock();
            match running.get(key) {
                Some(turn) => turn.result.clone(),
                None => {
                    let (tell, result) = watch::channel(None);
                    let end = EndOfTurn {
                        turns: self.clone(),
                        key: key.to_string(),
                    };
                    let task = tokio::spawn(async move {
                        let done = work.await;
                        drop(end);
                        tell.send_replace(Some(done));
                    });
                    let turn = Turn {
                        result: result.clone(),
                        work: task.abort_handle(),
                    };
                    running.insert(key.to_string(), turn);
                    result
                }
            }
        };
        let done = result.wait_for(Option::is_some).await.ok()?;
        done.clone()
    }

    pub(crate) async fn stop(&self) {
        let stopped: Vec<_> = {
            let running = self.lock();
            let turns = running.values();
            turns
                .map(|turn| (turn.result.clone(), turn.work.clone()))
                .collect()
        };
        for (mut result, work) in stopped {
            work.abort();
            let _ = result.wait_for(Option::is_some).await;
        }
    }
}

#[cfg(test)]
mod tests;
