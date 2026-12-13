//! `GET /api/events?since=<seq>&run=<run id>`: the sessions' events over one WebSocket
//! (DESIGN-05 I3). The sign-in gate and the request checks (Host, and `Origin` for an upgrade)
//! run before the upgrade. The server only sends: `hello` first, then `resync` or the events
//! after `since`, then every new event, each as one text message holding the event's JSON. What
//! the client sends is read and dropped. A client that falls too far behind is closed with
//! `1001`, and so is every client when the server stops.
//!
//! Every [`PING_EVERY`] the server sends a ping and checks a browser's sign-in again (K25):
//! once it is gone (signed out, the password set again, expired) the socket is closed with
//! [`SIGNED_OUT`]. The CLI's token is not checked again: it only changes when the core starts.
//!
//! A browser's socket is also closed, with [`LOCKED`], once its device locks (PRD-27): locked by
//! hand, or unused for the lock time. Besides the ping it wakes on every change of the locks
//! (`Locks::subscribe`) and when its device is due to lock; each time, and at each ping, it
//! checks the sign-in first (gone: [`SIGNED_OUT`]) and then the lock. A locked device cannot
//! open a socket either: the gate answers `423`.
//!
//! A socket the server closes for falling behind, for a sign-in that is gone or a device that is
//! locked, and one whose send fails, leaves a line in the log ([`LAGGED_LOG`], [`SIGNED_OUT_LOG`],
//! [`LOCKED_LOG`], [`SEND_FAILED_LOG`]),
//! so a window that showed "Reconnecting…" can be told apart later. A client that closes its
//! socket (a page closed or reloaded) and the server stopping are not logged: they are routine.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::rejection::QueryRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use serde::Deserialize;
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

use crate::auth::Auth;
use crate::clock::Clock;
use crate::error::ApiError;
use crate::server::AppState;
use crate::sessions::Subscription;

pub const EVENTS_PATH: &str = "/api/events";

/// How often a ping is sent and a browser's sign-in checked again.
pub const PING_EVERY: Duration = Duration::from_secs(20);

/// The close code when the sign-in of the socket is no longer valid; the web app then goes to
/// the sign-in page.
pub const SIGNED_OUT: u16 = 4401;

/// The close code when the device of the socket's sign-in is locked; the web app then shows the
/// lock screen.
pub const LOCKED: u16 = 4423;

/// Logged when a client fell too far behind and its socket was closed with `1001`.
pub const LAGGED_LOG: &str =
    "Closed an event socket: the client fell too far behind reading events.";
/// Logged when a browser's sign-in was gone and its socket was closed with [`SIGNED_OUT`].
pub const SIGNED_OUT_LOG: &str = "Closed an event socket: its sign-in is no longer valid.";
/// Logged when a browser's device was locked and its socket was closed with [`LOCKED`].
pub const LOCKED_LOG: &str = "Closed an event socket: its device is locked.";
/// Logged when sending to a socket failed (the connection was gone).
pub const SEND_FAILED_LOG: &str = "An event socket broke: sending to it failed.";

/// How long closing a socket may take: sending the close frame and reading the answer.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(EVENTS_PATH, get(events))
}

#[derive(Deserialize)]
struct EventsQuery {
    since: Option<String>,
    run: Option<String>,
}

/// `since` and `run` of the query; `since` is required and a whole number from 0.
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

async fn events(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    query: Result<Query<EventsQuery>, QueryRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return ApiError::bad_request("Connect with a WebSocket.").into_response();
    };
    let (since, run) = match parse_query(query) {
        Ok(q) => q,
        Err(e) => return e.into_response(),
    };
    // The gate let it through, so it is the token or a sign-in cookie.
    let sign_in = match auth {
        Some(Extension(Auth::Cookie { id_hash })) => Some(id_hash),
        Some(Extension(Auth::Bearer)) | None => None,
    };
    let subscription = state.sessions.subscribe(since, run.as_deref());
    // Counted from now: dropped with the callback when the upgrade does not happen.
    let open = Counted::new(&state.sockets);
    // A browser's socket is counted again, for the quota service; the CLI's is not.
    let browser = sign_in.is_some().then(|| Counted::new(&state.browsers));
    upgrade.on_upgrade(move |socket| async move {
        stream(socket, subscription, state, sign_in).await;
        drop(browser);
        drop(open);
    })
}

/// One event socket in a count (`AppState::sockets`, `AppState::browsers`), for as long as it
/// is held.
struct Counted(watch::Sender<usize>);

impl Counted {
    fn new(count: &watch::Sender<usize>) -> Counted {
        count.send_modify(|open| *open += 1);
        Counted(count.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.send_modify(|open| *open -= 1);
    }
}

/// Sends the subscription's events until the client goes away, falls behind, is no longer
/// signed in or its device locks, or the server stops. `sign_in` is the `id_hash` of a
/// browser's sign-in; `None` for the token.
async fn stream(
    mut socket: WebSocket,
    mut subscription: Subscription,
    state: Arc<AppState>,
    sign_in: Option<String>,
) {
    let mut closing = state.closing.clone();
    let every = state.config.hooks.events_ping();
    let mut ping = tokio::time::interval_at(Instant::now() + every, every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut lock_changes = state.locks.subscribe();
    // Checked once at the start too: a lock between the gate and this subscription would
    // otherwise wait for the next ping.
    lock_changes.mark_changed();
    let lock_after = state.lock_after_secs();
    // Off after a check that could not read the database, until the next ping: the time may
    // have passed already, and waiting for it would not wait.
    let mut watch_due = true;
    loop {
        let due = sign_in
            .as_deref()
            .and_then(|id_hash| state.locks.deadline(id_hash, lock_after));
        // `None`: a lock change, or the device's time to lock, woke it.
        let message: Option<Message> = tokio::select! {
            () = server_stops(&mut closing) => {
                close(&mut socket, close_code::AWAY).await;
                return;
            }
            event = subscription.next() => {
                let Some(event) = event else {
                    // Cut off: the client fell too far behind (or the sessions are gone).
                    state.log.info(LAGGED_LOG);
                    close(&mut socket, close_code::AWAY).await;
                    return;
                };
                match serde_json::to_string(&*event) {
                    Ok(text) => Some(Message::Text(text.into())),
                    Err(e) => {
                        state.log.error(&format!("Cannot send an event: {e}"));
                        return;
                    }
                }
            }
            message = socket.recv() => match message {
                // What the client sends means nothing here.
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => continue,
            },
            // Only a browser's socket watches the locks.
            _ = lock_changes.changed(), if sign_in.is_some() => None,
            () = lock_due(&*state.config.clock, due), if sign_in.is_some() && watch_due => None,
            _ = ping.tick() => {
                watch_due = true;
                // A database that could not be read: the next ping checks again.
                if let Some(id_hash) = &sign_in
                    && let Ok(Some(code)) = check_sign_in(&state, id_hash, lock_after).await
                {
                    close(&mut socket, code).await;
                    return;
                }
                Some(Message::Ping(Default::default()))
            }
        };
        let Some(message) = message else {
            if let Some(id_hash) = &sign_in {
                match check_sign_in(&state, id_hash, lock_after).await {
                    Ok(Some(code)) => {
                        close(&mut socket, code).await;
                        return;
                    }
                    Ok(None) => {}
                    Err(()) => watch_due = false,
                }
            }
            continue;
        };
        // A client that reads nothing must not keep its socket open once the server stops.
        let stopped = tokio::select! {
            biased;
            sent = socket.send(message) => match sent {
                Ok(()) => false,
                Err(_) => {
                    state.log.info(SEND_FAILED_LOG);
                    return;
                }
            },
            () = server_stops(&mut closing) => true,
        };
        if stopped {
            close(&mut socket, close_code::AWAY).await;
            return;
        }
    }
}

/// Completes when the device is due to lock (`deadline`, unix seconds on `clock`); never for
/// `None`.
async fn lock_due(clock: &dyn Clock, deadline: Option<i64>) {
    match deadline {
        Some(at) => {
            let secs = u64::try_from(at - clock.now()).unwrap_or(0);
            tokio::time::sleep(Duration::from_secs(secs)).await;
        }
        None => std::future::pending().await,
    }
}

/// The close code for a browser's socket whose sign-in is gone ([`SIGNED_OUT`]) or whose device
/// is locked ([`LOCKED`]), in that order, with its log line written; `None` to keep it open.
/// `Err` when the database could not be read (logged; not a reason to drop the client).
async fn check_sign_in(
    state: &AppState,
    id_hash: &str,
    lock_after: i64,
) -> Result<Option<u16>, ()> {
    match state.sign_in_alive(id_hash).await {
        Ok(true) => {}
        Ok(false) => {
            state.log.info(SIGNED_OUT_LOG);
            return Ok(Some(SIGNED_OUT));
        }
        Err(e) => {
            state.log.error(&format!("Cannot check a sign-in: {e}"));
            return Err(());
        }
    }
    let now = state.config.clock.now();
    if state.locks.is_locked(id_hash, now, lock_after) {
        state.log.info(LOCKED_LOG);
        return Ok(Some(LOCKED));
    }
    Ok(None)
}

/// Completes once the server stops (or is gone).
async fn server_stops(closing: &mut watch::Receiver<bool>) {
    let _ = closing.wait_for(|closing| *closing).await;
}

/// Closes the socket with `code`, then reads until the client answers the close (or goes
/// away), so the connection ends cleanly: a socket dropped with the client's answer unread
/// may be reset, and a reset can lose the close frame before the client reads it. Gives up
/// after [`CLOSE_WAIT`] when the client reads or answers nothing.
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
    // Past the limit the socket is dropped as it is.
    let _ = tokio::time::timeout(CLOSE_WAIT, handshake).await;
}
