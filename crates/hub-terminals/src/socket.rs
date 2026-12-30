use std::collections::VecDeque;
use std::convert::Infallible;
use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hub_base::error::ApiError;
use hub_live::caller::Caller;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::{JoinHandle, spawn_blocking};

use crate::TerminalsState;
use crate::display::Size;
use crate::errors::TerminalError;
use crate::output::READ_BYTES;
use crate::terminals::{Terminals, Watched};
use crate::viewer::ToSend;

const MAX_MESSAGE: usize = 64 * 1024;
const MAX_INPUT: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Said {
    Input { data: String, typed: bool },
    Size { cols: u16, rows: u16 },
}

pub(crate) async fn open(
    State(state): State<TerminalsState>,
    caller: Caller,
    Path(id): Path<String>,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return ApiError::bad_request("Connect with a WebSocket.").into_response();
    };
    let upgrade = upgrade.max_message_size(MAX_MESSAGE);
    upgrade.on_upgrade(async move |socket| {
        let first_size_wait = state.hooks.first_size_wait();
        let terminals = state.terminals;
        let Ok(watching) = Watching::start(terminals, id, caller).await else {
            return;
        };
        serve(socket, &watching, first_size_wait).await;
    })
}

struct Watching {
    terminals: Arc<Terminals>,
    watched: Arc<Watched>,
}

impl Watching {
    async fn start(
        terminals: Arc<Terminals>,
        id: String,
        caller: Caller,
    ) -> Result<Watching, TerminalError> {
        let asked = terminals.clone();
        let watched = spawn_blocking(move || asked.watch(&id, &caller))
            .await
            .unwrap_or_else(|e| Err(TerminalError::Internal(e.to_string())))?;
        Ok(Watching {
            terminals,
            watched: Arc::new(watched),
        })
    }

    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Terminals, &Watched) -> T + Send + 'static,
    ) -> JoinHandle<T> {
        let (terminals, watched) = (self.terminals.clone(), self.watched.clone());
        spawn_blocking(move || work(&terminals, &watched))
    }
}

async fn serve(socket: WebSocket, watching: &Watching, first_size_wait: Duration) {
    let (mut sink, mut stream) = socket.split();
    let viewer = &watching.watched.viewer;
    let show_without_a_size = async {
        tokio::time::sleep(first_size_wait).await;
        viewer.stop_waiting_for_a_size();
        pending::<Infallible>().await
    };
    tokio::select! {
        () = send_all(&mut sink, watching) => {}
        () = receive_all(&mut stream, watching) => {}
        _ = show_without_a_size => {}
    }
}

fn text(message: &Value) -> Message {
    Message::Text(message.to_string().into())
}

async fn send_all(sink: &mut SplitSink<WebSocket, Message>, watching: &Watching) {
    let mut outgoing = Outgoing {
        watching,
        page: None,
        waiting: VecDeque::new(),
    };
    loop {
        let message = outgoing.next().await;
        if sink.send(message).await.is_err() {
            return;
        }
    }
}

struct Outgoing<'a> {
    watching: &'a Watching,
    page: Option<JoinHandle<VecDeque<Message>>>,
    waiting: VecDeque<Message>,
}

impl Outgoing<'_> {
    async fn next(&mut self) -> Message {
        loop {
            if let Some(message) = self.waiting.pop_front() {
                return message;
            }
            if let Some(page) = &mut self.page {
                self.waiting = page.await.unwrap_or_default();
                self.page = None;
                continue;
            }
            match self.watching.watched.viewer.next().await {
                ToSend::Screen => self.page = Some(self.watching.run(|_, watched| page(watched))),
                ToSend::Output(output) => return Message::Binary(output),
                ToSend::Ended(reason) => {
                    return text(&json!({ "type": "ended", "reason": reason.as_str() }));
                }
            }
        }
    }
}

fn page(watched: &Watched) -> VecDeque<Message> {
    let Some(page) = watched.display.page(&watched.viewer) else {
        return VecDeque::new();
    };
    let mut drawing = Bytes::from(page.drawing);
    let mut messages = VecDeque::from([text(&json!({
        "type": "screen",
        "cols": page.size.cols,
        "rows": page.size.rows,
        "mine": page.mine,
    }))]);
    while drawing.len() > READ_BYTES {
        messages.push_back(Message::Binary(drawing.split_to(READ_BYTES)));
    }
    messages.push_back(Message::Binary(drawing));
    messages.push_back(text(&json!({ "type": "screen-end" })));
    messages
}

async fn receive_all(stream: &mut SplitStream<WebSocket>, watching: &Watching) {
    while let Some(Ok(message)) = stream.next().await {
        match message {
            Message::Close(_) => return,
            Message::Text(text) => {
                if let Ok(said) = serde_json::from_str(&text) {
                    hear(said, watching).await;
                }
            }
            _ => {}
        }
    }
}

async fn hear(said: Said, watching: &Watching) {
    let viewer = &watching.watched.viewer;
    match said {
        Said::Input { data, typed } => {
            if data.len() <= MAX_INPUT && viewer.write(data) && typed {
                let noted = watching.run(|terminals, watched| {
                    terminals.note_typing(&watched.terminal);
                });
                let _ = noted.await;
            }
        }
        Said::Size { cols, rows } => {
            if viewer.is_owner() {
                let resized = watching.run(move |terminals, watched| {
                    terminals.resize(watched, Size { cols, rows });
                });
                let _ = resized.await;
            }
        }
    }
}
