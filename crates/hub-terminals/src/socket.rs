use std::collections::VecDeque;
use std::convert::Infallible;
use std::future::pending;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::Duration;

use axum::Extension;
use axum::body::Bytes;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hub_base::auth::Auth;
use hub_live::caller::Caller;
use hub_base::error::ApiError;
use hub_live::sign_in_watch::{LOCKED, SIGNED_OUT, SignInWatch};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, MissedTickBehavior};

use crate::TerminalsState;
use crate::beats::Beats;
use crate::display::Size;
use crate::hooks::Hooks;
use crate::output::READ_BYTES;
use crate::screen::Rgb;
use crate::terminals::{REMOVED, Terminals, Watched};
use crate::viewer::{Colors, ToSend};

const SIGNED_OUT_LOG: &str = "Closed a terminal's socket: its sign-in is no longer valid.";
const LOCKED_LOG: &str = "Closed a terminal's socket: its device is locked.";

const CLOSE_WAIT: Duration = Duration::from_secs(2);

const MAX_MESSAGE: usize = 64 * 1024;
const MAX_INPUT: usize = 16 * 1024;

const COLS: RangeInclusive<u64> = 2..=500;
const ROWS: RangeInclusive<u64> = 1..=300;

const FOCUS_SIGNALS: [&str; 2] = ["\x1b[I", "\x1b[O"];

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Said {
    Input {
        data: String,
        beat: u64,
        typed: bool,
    },
    Size {
        cols: u64,
        rows: u64,
        #[serde(default)]
        claim: bool,
    },
    Colors {
        fg: String,
        bg: String,
    },
    Ack {
        bytes: usize,
    },
}

pub(crate) async fn open(
    State(state): State<TerminalsState>,
    auth: Option<Extension<Auth>>,
    caller: Caller,
    Path(id): Path<String>,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return ApiError::bad_request("Connect with a WebSocket.").into_response();
    };
    let sign_in = match auth {
        Some(Extension(Auth::Cookie { id_hash })) => Some(id_hash),
        Some(Extension(Auth::Bearer)) | None => None,
    };
    let is_open = state.sockets.subscribe();
    let upgrade = upgrade.max_message_size(MAX_MESSAGE);
    upgrade.on_upgrade(async move |mut socket| {
        let core = Core {
            terminals: state.terminals.clone(),
            is_open: is_open.clone(),
        };
        let code = serve(&mut socket, state, core, sign_in, id, caller).await;
        if let Some(code) = code {
            close(&mut socket, code).await;
        }
        drop(is_open);
    })
}

async fn serve(
    socket: &mut WebSocket,
    state: TerminalsState,
    core: Core,
    sign_in: Option<String>,
    id: String,
    caller: Caller,
) -> Option<u16> {
    let mut sign_in = SignInWatch::new(
        &state.auth,
        state.clock.clone(),
        sign_in,
        state.closing.clone(),
        state.base_hooks.events_ping(),
    );
    let used = async {
        let watched = core.run(move |terminals| terminals.watch(&id, &caller));
        match watched.await {
            Ok(Ok(watched)) => {
                let watched = Arc::new(watched);
                show(socket, &Watching { core, watched }, &state.hooks).await
            }
            Ok(Err(_)) => Some(REMOVED),
            Err(_) => None,
        }
    };
    tokio::select! {
        biased;
        code = sign_in.ended() => {
            match code {
                SIGNED_OUT => state.terminals.log().info(SIGNED_OUT_LOG),
                LOCKED => state.terminals.log().info(LOCKED_LOG),
                _ => {}
            }
            Some(code)
        }
        code = used => code,
    }
}

async fn close(socket: &mut WebSocket, code: u16) {
    let frame = CloseFrame {
        code,
        reason: "".into(),
    };
    let handshake = async {
        if socket.send(Message::Close(Some(frame))).await.is_err() {
            return;
        }
        // Dropped with the answer unread, the connection may be reset and lose the close frame.
        while let Some(Ok(message)) = socket.recv().await {
            if matches!(message, Message::Close(_)) {
                return;
            }
        }
    };
    let _ = tokio::time::timeout(CLOSE_WAIT, handshake).await;
}

struct Core {
    terminals: Arc<Terminals>,
    is_open: watch::Receiver<()>,
}

impl Core {
    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Terminals) -> T + Send + 'static,
    ) -> JoinHandle<T> {
        let (terminals, is_open) = (self.terminals.clone(), self.is_open.clone());
        spawn_blocking(move || {
            let done = work(&terminals);
            drop(terminals);
            drop(is_open);
            done
        })
    }
}

struct Watching {
    core: Core,
    watched: Arc<Watched>,
}

impl Watching {
    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Terminals, &Watched) -> T + Send + 'static,
    ) -> JoinHandle<T> {
        let watched = self.watched.clone();
        self.core.run(move |terminals| work(terminals, &watched))
    }
}

async fn show(socket: &mut WebSocket, watching: &Watching, hooks: &Hooks) -> Option<u16> {
    let (mut sink, mut stream) = socket.split();
    let viewer = &watching.watched.viewer;
    let beats = Beats::new(hooks.stale_after());
    let show_without_a_size = async {
        tokio::time::sleep(hooks.first_size_wait()).await;
        viewer.stop_waiting_for_a_size();
        pending::<Infallible>().await
    };
    let used = async {
        tokio::select! {
            () = send_all(&mut sink, watching, &beats, hooks.beat_every()) => {}
            () = receive_all(&mut stream, watching, &beats) => {}
            _ = show_without_a_size => {}
        }
    };
    tokio::select! {
        biased;
        code = viewer.sent_away() => Some(code),
        () = used => None,
    }
}

fn text(message: &Value) -> Message {
    Message::Text(message.to_string().into())
}

async fn send_all(
    sink: &mut SplitSink<&mut WebSocket, Message>,
    watching: &Watching,
    beats: &Beats,
    beat_every: Duration,
) {
    let mut beat = tokio::time::interval_at(Instant::now() + beat_every, beat_every);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut outgoing = Outgoing {
        watching,
        page: None,
        waiting: VecDeque::from([next_beat(beats)]),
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

fn next_beat(beats: &Beats) -> Message {
    text(&json!({ "type": "beat", "n": beats.issue() }))
}

struct Outgoing<'a> {
    watching: &'a Watching,
    page: Option<JoinHandle<Option<VecDeque<Message>>>>,
    waiting: VecDeque<Message>,
}

impl Outgoing<'_> {
    async fn next(&mut self) -> Option<Message> {
        loop {
            if let Some(message) = self.waiting.pop_front() {
                return Some(message);
            }
            if let Some(page) = &mut self.page {
                self.waiting = page.await.ok()??;
                self.page = None;
                continue;
            }
            match self.watching.watched.viewer.next().await {
                ToSend::Screen => self.page = Some(self.watching.run(|_, watched| page(watched))),
                ToSend::Output(output) => return Some(Message::Binary(output)),
                ToSend::Ended(reason) => {
                    let ended = json!({ "type": "ended", "reason": reason.as_str() });
                    return Some(text(&ended));
                }
            }
        }
    }
}

fn page(watched: &Watched) -> Option<VecDeque<Message>> {
    let page = watched.display.page(&watched.viewer)?;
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
    Some(messages)
}

async fn receive_all(stream: &mut SplitStream<&mut WebSocket>, watching: &Watching, beats: &Beats) {
    while let Some(Ok(message)) = stream.next().await {
        match message {
            Message::Close(_) => return,
            Message::Text(text) => {
                if let Ok(said) = serde_json::from_str(&text) {
                    hear(said, watching, beats).await;
                }
            }
            _ => {}
        }
    }
}

async fn hear(said: Said, watching: &Watching, beats: &Beats) {
    let viewer = &watching.watched.viewer;
    match said {
        Said::Input { data, beat, typed } => {
            let is_anothers_focus =
                !typed && FOCUS_SIGNALS.contains(&&*data) && !viewer.has_the_size();
            if data.len() > MAX_INPUT || !beats.is_fresh(beat) || is_anothers_focus {
                return;
            }
            if viewer.write(data).await && typed {
                let noted = watching.run(|terminals, watched| {
                    terminals.note_typing(&watched.terminal);
                });
                let _ = noted.await;
            }
        }
        Said::Size { cols, rows, claim } => {
            let size = Size {
                cols: within(COLS, cols),
                rows: within(ROWS, rows),
            };
            if viewer.is_owner() && cols > 0 && rows > 0 {
                let resized = watching.run(move |terminals, watched| {
                    terminals.resize(watched, size, claim);
                });
                let _ = resized.await;
            }
        }
        Said::Ack { bytes } => viewer.acked(bytes),
        Said::Colors { fg, bg } => {
            if let (Some(fg), Some(bg)) = (color(&fg), color(&bg)) {
                let colored = watching.run(move |_, watched| {
                    let colors = Colors { fg, bg };
                    watched.display.colored(&watched.viewer, colors);
                });
                let _ = colored.await;
            }
        }
    }
}

fn within(range: RangeInclusive<u64>, side: u64) -> u16 {
    side.clamp(*range.start(), *range.end()) as u16
}

fn color(hex: &str) -> Option<Rgb> {
    let digits = hex.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some(Rgb { r, g, b })
}
