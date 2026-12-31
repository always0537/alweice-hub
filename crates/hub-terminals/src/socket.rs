use std::sync::Arc;

use axum::Extension;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use futures_util::stream::SplitStream;
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use hub_live::caller::Caller;
use hub_live::sign_in_watch::{LOCKED, SIGNED_OUT, SignInWatch};
use hub_live::socket::close;
use tokio::sync::watch;
use tokio::task::{JoinHandle, spawn_blocking};

use crate::TerminalsState;
use crate::beats::Beats;
use crate::heard::{Heard, hand_in, understand};
use crate::hooks::Hooks;
use crate::sending::{send_all, show_without_a_size};
use crate::terminals::{REMOVED, Terminals, Watched};

const SIGNED_OUT_LOG: &str = "Closed a terminal's socket: its sign-in is no longer valid.";
const LOCKED_LOG: &str = "Closed a terminal's socket: its device is locked.";

const MAX_MESSAGE: usize = 64 * 1024;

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
    let Watched {
        display, viewer, ..
    } = &*watching.watched;
    let beats = Beats::new(hooks.stale_after());
    let used = async {
        tokio::select! {
            () = send_all(&mut sink, display, viewer, &beats, hooks.beat_every()) => {}
            () = receive_all(&mut stream, watching, &beats) => {}
            _ = show_without_a_size(viewer, hooks.first_size_wait()) => {}
        }
    };
    tokio::select! {
        biased;
        code = viewer.sent_away() => Some(code),
        () = used => None,
    }
}

async fn receive_all(stream: &mut SplitStream<&mut WebSocket>, watching: &Watching, beats: &Beats) {
    let viewer = &watching.watched.viewer;
    while let Some(Ok(message)) = stream.next().await {
        match message {
            Message::Close(_) => return,
            Message::Text(text) => {
                if let Some(heard) = understand(&text, viewer, beats) {
                    act_on(heard, watching, beats).await;
                }
            }
            _ => {}
        }
    }
}

async fn act_on(heard: Heard, watching: &Watching, beats: &Beats) {
    let viewer = &watching.watched.viewer;
    let done = match heard {
        Heard::Input(input) => {
            if !hand_in(input, viewer, beats).await {
                return;
            }
            watching.run(|terminals, watched| terminals.note_typing(&watched.terminal))
        }
        Heard::Size { size, claim } => {
            watching.run(move |terminals, watched| terminals.resize(watched, size, claim))
        }
        Heard::Colors(colors) => {
            watching.run(move |_, watched| watched.display.colored(&watched.viewer, colors))
        }
        Heard::Ack { bytes } => return viewer.acked(bytes),
    };
    let _ = done.await;
}
