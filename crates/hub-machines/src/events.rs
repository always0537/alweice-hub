use std::time::Duration;

use axum::extract::rejection::QueryRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Query, State};
use axum::http::Uri;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use hub_base::auth::Auth;
use hub_base::bus::Subscription;
use hub_base::error::ApiError;
use hub_base::sign_in_watch::SignInWatch;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

use crate::MachinesState;
use crate::machines::relay::{Cursor, RemoteSubscription};
use crate::relays::RelayGuard;

#[cfg(test)]
mod tests;

pub const EVENTS_PATH: &str = "/api/events";

pub use hub_base::hooks::PING_EVERY;
pub use hub_base::sign_in_watch::{LOCKED, SIGNED_OUT};

pub const RELAY_GRACE: Duration = Duration::from_secs(5);

pub const RELAY_PONG_TIMEOUT: Duration = Duration::from_secs(30);

pub const LAGGED_LOG: &str =
    "Closed an event socket: the client fell too far behind reading events.";
pub const SIGNED_OUT_LOG: &str = "Closed an event socket: its sign-in is no longer valid.";
pub const LOCKED_LOG: &str = "Closed an event socket: its device is locked.";
pub const SEND_FAILED_LOG: &str = "An event socket broke: sending to it failed.";
pub const RELAY_PONG_TIMEOUT_LOG: &str =
    "Closed an event socket: the Hub relaying it stopped answering pings.";

const CLOSE_WAIT: Duration = Duration::from_secs(2);

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(EVENTS_PATH, get(events))
}

#[derive(Deserialize)]
struct EventsQuery {
    since: Option<String>,
    run: Option<String>,
}

fn parse_query(
    query: Result<Query<EventsQuery>, QueryRejection>,
) -> Result<(u64, Option<String>), ApiError> {
    let since_error = || ApiError::bad_request("\"since\" must be a number.");
    let Query(query) = query.map_err(|_| since_error())?;
    let since = query
        .since
        .as_deref()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(since_error)?;
    Ok((since, query.run))
}

/// `Query` into a struct refuses a key that comes more than once, as `m` may.
fn query_pairs(uri: &Uri) -> Vec<(String, String)> {
    Query::<Vec<(String, String)>>::try_from_uri(uri)
        .map(|Query(p)| p)
        .unwrap_or_default()
}

fn says_relay(uri: &Uri) -> bool {
    query_pairs(uri)
        .iter()
        .any(|(k, v)| k == "relay" && v == "1")
}

fn viewers(text: &str) -> Option<u64> {
    let message: serde_json::Value = serde_json::from_str(text).ok()?;
    if message.get("type")?.as_str()? != "viewers" {
        return None;
    }
    message.get("browsers")?.as_u64()
}

fn machine_cursors(uri: &Uri) -> Option<Vec<Cursor>> {
    let pairs = query_pairs(uri);
    let values: Vec<&str> = pairs
        .iter()
        .filter(|(k, _)| k == "m")
        .map(|(_, v)| v.as_str())
        .collect();
    if values.is_empty() {
        return None;
    }
    let cursors = values
        .into_iter()
        .filter_map(|v| {
            let mut parts = v.rsplitn(3, ':');
            let seq = parts.next()?;
            let run = parts.next()?;
            let id = parts.next()?;
            let seq = seq
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| seq.parse::<u64>().ok())
                .flatten()?;
            (!id.is_empty() && !run.is_empty()).then(|| Cursor {
                id: id.to_string(),
                run: run.to_string(),
                seq,
            })
        })
        .collect();
    Some(cursors)
}

struct Feed {
    local: Subscription,
    remote: Option<RemoteSubscription>,
}

impl Feed {
    async fn next(&mut self) -> Option<Result<String, serde_json::Error>> {
        let Some(remote) = self.remote.as_mut() else {
            return self.local.next().await.map(|e| serde_json::to_string(&*e));
        };
        tokio::select! {
            biased;
            e = self.local.next() => e.map(|e| serde_json::to_string(&*e)),
            e = remote.next() => e.map(|e| serde_json::to_string(&*e)),
        }
    }
}

async fn events(
    State(state): State<MachinesState>,
    auth: Option<Extension<Auth>>,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    query: Result<Query<EventsQuery>, QueryRejection>,
    uri: Uri,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return ApiError::bad_request("Connect with a WebSocket.").into_response();
    };
    let (since, run) = match parse_query(query) {
        Ok(q) => q,
        Err(e) => return e.into_response(),
    };
    let cursors = machine_cursors(&uri);
    let (sign_in, token) = match auth {
        Some(Extension(Auth::Cookie { id_hash })) => (Some(id_hash), false),
        Some(Extension(Auth::Bearer)) => (None, true),
        None => (None, false),
    };
    let relay = token && says_relay(&uri);
    let remote = cursors.as_ref().map(|c| state.relay.subscribe(c));
    let runs = match &remote {
        Some(r) => r.runs.clone(),
        None => state.relay.runs(),
    };
    let mut local = state.bus.subscribe(since, run.as_deref());
    let relay = relay.then(|| {
        let relay = state.relays.connect();
        state.services.note_change();
        for text in state.messages.requests().open() {
            relay.say(text);
        }
        relay
    });
    local.add_to_hello("machines", json!(runs));
    if let Some(remote) = &remote {
        for id in &remote.resync {
            local.add_after_replay("machine.resync", json!({ "id": id }));
        }
    }
    let subscription = Feed { local, remote };
    let open = Counted::new(&state.sockets);
    let browser = sign_in.is_some().then(|| Counted::new(&state.browsers));
    upgrade.on_upgrade(move |socket| async move {
        stream(socket, subscription, state, sign_in, relay).await;
        drop(browser);
        drop(open);
    })
}

pub(crate) struct Counted(watch::Sender<usize>);

impl Counted {
    pub(crate) fn new(count: &watch::Sender<usize>) -> Counted {
        count.send_modify(|open| *open += 1);
        Counted(count.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.send_modify(|open| *open -= 1);
    }
}

async fn stream(
    mut socket: WebSocket,
    mut subscription: Feed,
    state: MachinesState,
    sign_in: Option<String>,
    mut relay: Option<RelayGuard>,
) {
    let mut closing = state.closing.clone();
    let every = state.base_hooks.events_ping();
    let mut ping = tokio::time::interval_at(Instant::now() + every, every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut sign_in = SignInWatch::new(
        &state.auth,
        state.clock.clone(),
        sign_in,
        state.closing.clone(),
        every,
    );
    let pong_timeout = state.hooks.relay_pong_timeout();
    let mut last_pong = Instant::now();
    loop {
        let message = tokio::select! {
            code = sign_in.ended() => {
                match code {
                    SIGNED_OUT => state.log.info(SIGNED_OUT_LOG),
                    LOCKED => state.log.info(LOCKED_LOG),
                    _ => {}
                }
                close(&mut socket, code).await;
                return;
            }
            event = subscription.next() => {
                let Some(event) = event else {
                    state.log.info(LAGGED_LOG);
                    close(&mut socket, close_code::AWAY).await;
                    return;
                };
                match event {
                    Ok(text) => Message::Text(text.into()),
                    Err(e) => {
                        state.log.error(&format!("Cannot send an event: {e}"));
                        return;
                    }
                }
            }
            text = said(&mut relay) => Message::Text(text.into()),
            message = socket.recv() => match message {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(Message::Pong(_))) => {
                    last_pong = Instant::now();
                    continue;
                }
                Some(Ok(Message::Text(text))) if relay.is_some() => {
                    if let (Some(relay), Some(browsers)) = (relay.as_mut(), viewers(&text)) {
                        relay.viewers(browsers);
                    }
                    continue;
                }
                Some(Ok(_)) => continue,
            },
            () = tokio::time::sleep_until(last_pong + pong_timeout), if relay.is_some() => {
                state.log.info(RELAY_PONG_TIMEOUT_LOG);
                close(&mut socket, close_code::AWAY).await;
                return;
            }
            _ = ping.tick() => Message::Ping(Default::default()),
        };
        // A peer gone without a word stops reading, and a send to it may never end.
        let end = tokio::select! {
            biased;
            sent = socket.send(message) => match sent {
                Ok(()) => false,
                Err(_) => {
                    state.log.info(SEND_FAILED_LOG);
                    return;
                }
            },
            () = server_stops(&mut closing) => true,
            () = tokio::time::sleep_until(last_pong + pong_timeout), if relay.is_some() => {
                state.log.info(RELAY_PONG_TIMEOUT_LOG);
                true
            }
        };
        if end {
            close(&mut socket, close_code::AWAY).await;
            return;
        }
    }
}

async fn said(relay: &mut Option<RelayGuard>) -> String {
    match relay {
        Some(relay) => relay.said().await,
        None => std::future::pending().await,
    }
}

async fn server_stops(closing: &mut watch::Receiver<bool>) {
    let _ = closing.wait_for(|closing| *closing).await;
}

/// A socket dropped with the client's answer unread may be reset, and a reset can lose the close
/// frame before the client reads it: so read until the client answers.
async fn close(socket: &mut WebSocket, code: u16) {
    let frame = CloseFrame {
        code,
        reason: "".into(),
    };
    let handshake = async {
        if socket.send(Message::Close(Some(frame))).await.is_err() {
            return;
        }
        while let Some(Ok(message)) = socket.recv().await {
            if matches!(message, Message::Close(_)) {
                return;
            }
        }
    };
    let _ = tokio::time::timeout(CLOSE_WAIT, handshake).await;
}
