//! `files.trash` (I11): sent when the trash list changes, at most once a second. Changes within
//! a second of the last event are sent together, one second after it.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(crate) const TRASH_EVENT: &str = "files.trash";

/// The shortest time between two events.
const GAP: Duration = Duration::from_secs(1);

pub(crate) type Publish = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

/// Where changes to the trash list are told. The task sending the events ends when the last
/// copy is dropped.
#[derive(Clone)]
pub(crate) struct TrashEvents {
    tx: mpsc::UnboundedSender<()>,
}

impl TrashEvents {
    /// Starts the task that sends the events; must be called in a Tokio runtime.
    pub(crate) fn start(publish: Publish) -> TrashEvents {
        let (tx, mut rx) = mpsc::unbounded_channel::<()>();
        tokio::spawn(async move {
            let mut last: Option<Instant> = None;
            while rx.recv().await.is_some() {
                if let Some(at) = last
                    && Instant::now() < at + GAP
                {
                    tokio::time::sleep_until(at + GAP).await;
                }
                while rx.try_recv().is_ok() {}
                publish(TRASH_EVENT, json!({}));
                last = Some(Instant::now());
            }
        });
        TrashEvents { tx }
    }

    /// The list changed.
    pub(crate) fn changed(&self) {
        let _ = self.tx.send(());
    }
}
