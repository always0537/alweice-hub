//! The mails another Hub handed in lately (PRD-57 I5): one sent again, because its answer was lost,
//! gets the answer it got and does not reach the agent twice. Kept in memory only.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;
use ulid::Ulid;

use crate::sessions::{Delivered, SessionError};

const KEPT: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(crate) struct Received(Mutex<HashMap<Ulid, Seen>>);

struct Seen {
    at: Instant,
    /// `None` while it is still being handed over.
    result: watch::Receiver<Option<Delivered>>,
}

impl Received {
    /// What became of the mail `id`: `deliver` runs only when it was not seen before. It runs in
    /// its own task, so a request that is cut off leaves its result to the next one.
    pub(crate) async fn once<F>(&self, id: Ulid, deliver: impl FnOnce() -> F) -> Delivered
    where
        F: Future<Output = Delivered> + Send + 'static,
    {
        let mut result = {
            let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            seen.retain(|_, one| one.at.elapsed() < KEPT || one.result.borrow().is_none());
            let one = seen.entry(id).or_insert_with(|| {
                let (sender, result) = watch::channel(None);
                let deliver = deliver();
                tokio::spawn(async move {
                    sender.send_replace(Some(deliver.await));
                });
                Seen {
                    at: Instant::now(),
                    result,
                }
            });
            one.result.clone()
        };
        let done = result.wait_for(Option::is_some).await;
        match done.as_deref() {
            Ok(Some(delivered)) => delivered.clone(),
            // Its task ended without a result: it panicked.
            _ => (
                Err(SessionError::Internal("handing a mail over failed".into())),
                None,
            ),
        }
    }
}

#[cfg(test)]
mod tests;
