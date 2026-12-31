use std::convert::Infallible;
use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::Message;
use futures_util::{Sink, SinkExt};
use serde_json::{Value, json};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, MissedTickBehavior};

use crate::beats::Beats;
use crate::display::{Display, Page};
use crate::viewer::{ToSend, Viewer};

#[cfg(test)]
mod tests;

pub(crate) async fn show_without_a_size(viewer: &Viewer, wait: Duration) -> Infallible {
    tokio::time::sleep(wait).await;
    viewer.stop_waiting_for_a_size();
    pending().await
}

pub(crate) async fn send_all(
    sink: &mut (impl Sink<Message> + Unpin),
    display: &Arc<Display>,
    viewer: &Arc<Viewer>,
    beats: &Beats,
    beat_every: Duration,
) {
    let mut beat = tokio::time::interval_at(Instant::now() + beat_every, beat_every);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut outgoing = Outgoing {
        display,
        viewer,
        first_beat: Some(next_beat(beats)),
        page: None,
    };
    loop {
        let message = tokio::select! {
            biased;
            _ = beat.tick() => Some(next_beat(beats)),
            message = outgoing.next() => message,
        };
        let Some(message) = message else {
            return;
        };
        if sink.send(message).await.is_err() {
            return;
        }
    }
}

fn text(message: &Value) -> Message {
    Message::Text(message.to_string().into())
}

fn next_beat(beats: &Beats) -> Message {
    text(&json!({ "type": "beat", "n": beats.issue() }))
}

struct Outgoing<'a> {
    display: &'a Arc<Display>,
    viewer: &'a Arc<Viewer>,
    first_beat: Option<Message>,
    page: Option<JoinHandle<Option<Page>>>,
}

impl Outgoing<'_> {
    async fn next(&mut self) -> Option<Message> {
        if let Some(beat) = self.first_beat.take() {
            return Some(beat);
        }
        if self.page.is_none() {
            match self.viewer.next().await {
                ToSend::Screen => {}
                ToSend::ScreenEnd => return Some(text(&json!({ "type": "screen-end" }))),
                ToSend::Output(output) => return Some(Message::Binary(output)),
                ToSend::Ended(reason) => {
                    let ended = json!({ "type": "ended", "reason": reason.as_str() });
                    return Some(text(&ended));
                }
            }
        }
        let page = self.page.get_or_insert_with(|| {
            let (display, viewer) = (self.display.clone(), self.viewer.clone());
            spawn_blocking(move || display.page(&viewer))
        });
        let page = page.await.ok()??;
        self.page = None;
        Some(text(&json!({
            "type": "screen",
            "cols": page.size.cols,
            "rows": page.size.rows,
            "mine": page.mine,
        })))
    }
}
