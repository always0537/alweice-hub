use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

const KEPT: Duration = Duration::from_secs(10 * 60);

pub struct Once<K, V>(Mutex<HashMap<K, Seen<V>>>);

struct Seen<V> {
    at: Instant,
    result: watch::Receiver<Option<V>>,
}

impl<K, V> Default for Once<K, V> {
    fn default() -> Once<K, V> {
        Once(Mutex::default())
    }
}

impl<K: Eq + Hash, V: Clone + Send + Sync + 'static> Once<K, V> {
    pub fn forget(&self, key: &K) {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        seen.remove(key);
    }

    pub async fn once<F>(&self, key: K, run: impl FnOnce() -> F) -> Option<V>
    where
        F: Future<Output = V> + Send + 'static,
    {
        let mut result = {
            let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            seen.retain(|_, one| one.at.elapsed() < KEPT || one.result.borrow().is_none());
            let one = seen.entry(key).or_insert_with(|| {
                let (sender, result) = watch::channel(None);
                let run = run();
                tokio::spawn(async move {
                    sender.send_replace(Some(run.await));
                });
                Seen {
                    at: Instant::now(),
                    result,
                }
            });
            one.result.clone()
        };
        let done = result.wait_for(Option::is_some).await;
        done.ok().and_then(|done| done.clone())
    }
}

#[cfg(test)]
mod tests;
