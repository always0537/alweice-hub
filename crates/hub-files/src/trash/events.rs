use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(crate) const TRASH_EVENT: &str = "files.trash";

const GAP: Duration = Duration::from_secs(1);

pub(crate) type Publish = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

#[derive(Clone)]
pub(crate) struct TrashEvents {
    tx: mpsc::UnboundedSender<()>,
}

impl TrashEvents {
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

    pub(crate) fn changed(&self) {
        let _ = self.tx.send(());
    }
}
