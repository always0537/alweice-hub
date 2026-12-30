//! `GET /api/events?since=<seq>&run=<run id>[&m=<id>:<run>:<seq>…][&relay=1]`: the sessions'
//! events over one WebSocket (DESIGN-05 I3). The sign-in gate and the request checks (Host, and
//! `Origin` for an upgrade) run before the upgrade. The server sends `hello` first (its
//! `data.seq` is the bus's `seq` then), then `resync` or the events after `since`, then every
//! new event, each as one text message holding the event's JSON. What a client sends is read
//! and dropped, but for a relay's `viewers` (below). A client that falls too far behind is
//! closed with `1001`, and so is every client when the server stops.
//!
//! Another Hub that relays this core (DESIGN-34 I2) connects with the token and `relay=1`
//! (any other value, or a browser's cookie, is not a relay). While its socket is open it counts
//! in `MachinesState::relays`. It sends `{"type":"viewers","browsers":n}` to say how many browsers
//! look at it: above 0, the socket holds one browser in `MachinesState::browsers`, so the quota
//! service reads as for a browser here; 0 lets that go. A message of any other shape is
//! dropped and the socket stays open. The browser the last relay held is kept for
//! [`RELAY_GRACE`] after it ends (see `relays`). A relay that answers no ping for
//! [`RELAY_PONG_TIMEOUT`] since its last pong (or since it connected) is closed with `1001`; a
//! browser's socket is not checked for pongs. What this core asks the Hubs that own its sessions
//! (`hub.request`, see `messages::requests`) goes out on the relays' sockets only: it is no event,
//! and has no `seq`.
//!
//! The remote machines' events (DESIGN-33 I5) come on the same socket, for a web app that says
//! it knows them: one with an `m` key in the query, `m=<id>:<run>:<seq>` once per machine it has
//! seen (an empty `m=` when none). Each machine's events keep that machine's own `seq` and `run`
//! with `machine` set to its id, so each is replayed from its own cursor: what came after it, or
//! (another run, too old, no cursor) `machine.resync` with `data.id` that machine, sent to this
//! socket alone with this core's `seq` of the moment. `hello` names the run of every machine
//! relayed now in `data.machines`. A web app without `m` gets this core's events only, as before.
//! Falling behind on either kind closes the socket with `1001`.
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
//! A socket the server closes for falling behind, for a sign-in that is gone, a device that is
//! locked or a relay that stopped answering pings, and one whose send fails, leaves a line in the
//! log ([`LAGGED_LOG`], [`SIGNED_OUT_LOG`], [`LOCKED_LOG`], [`RELAY_PONG_TIMEOUT_LOG`],
//! [`SEND_FAILED_LOG`]),
//! so a window that showed "Reconnecting…" can be told apart later. A client that closes its
//! socket (a page closed or reloaded) and the server stopping are not logged: they are routine.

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
use hub_base::clock::Clock;
use hub_base::error::ApiError;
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

/// The close code when the sign-in of the socket is no longer valid; the web app then goes to
/// the sign-in page.
pub const SIGNED_OUT: u16 = 4401;

/// The close code when the device of the socket's sign-in is locked; the web app then shows the
/// lock screen.
pub const LOCKED: u16 = 4423;

/// How long the browser the last relay held is kept after its socket ends (DESIGN-34 I2), for a
/// relay that reconnects.
pub const RELAY_GRACE: Duration = Duration::from_secs(5);

/// How long a relay may answer no ping before its socket is closed (DESIGN-34 I2): it then
/// counts as gone, a connection that broke without a word.
pub const RELAY_PONG_TIMEOUT: Duration = Duration::from_secs(30);

/// Logged when a client fell too far behind and its socket was closed with `1001`.
pub const LAGGED_LOG: &str =
    "Closed an event socket: the client fell too far behind reading events.";
/// Logged when a browser's sign-in was gone and its socket was closed with [`SIGNED_OUT`].
pub const SIGNED_OUT_LOG: &str = "Closed an event socket: its sign-in is no longer valid.";
/// Logged when a browser's device was locked and its socket was closed with [`LOCKED`].
pub const LOCKED_LOG: &str = "Closed an event socket: its device is locked.";
/// Logged when sending to a socket failed (the connection was gone).
pub const SEND_FAILED_LOG: &str = "An event socket broke: sending to it failed.";
/// Logged when a relay answered no ping for [`RELAY_PONG_TIMEOUT`] and its socket was closed
/// with `1001`.
pub const RELAY_PONG_TIMEOUT_LOG: &str =
    "Closed an event socket: the Hub relaying it stopped answering pings.";

/// How long closing a socket may take: sending the close frame and reading the answer.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

pub(crate) fn routes() -> Router<MachinesState> {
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

/// Every `key=value` of the query, decoded, in order. Read from the raw query because a key
/// may come more than once (`m`), which `Query` into a struct refuses.
fn query_pairs(uri: &Uri) -> Vec<(String, String)> {
    Query::<Vec<(String, String)>>::try_from_uri(uri)
        .map(|Query(p)| p)
        .unwrap_or_default()
}

/// Whether the query says the socket is another Hub's relay: `relay=1`, that value only.
fn says_relay(uri: &Uri) -> bool {
    query_pairs(uri)
        .iter()
        .any(|(k, v)| k == "relay" && v == "1")
}

/// The `browsers` of a relay's `{"type":"viewers","browsers":n}` message (DESIGN-34 I2): a
/// whole number from 0. `None` for anything else, which is dropped.
fn viewers(text: &str) -> Option<u64> {
    let message: serde_json::Value = serde_json::from_str(text).ok()?;
    if message.get("type")?.as_str()? != "viewers" {
        return None;
    }
    message.get("browsers")?.as_u64()
}

/// The `m=<id>:<run>:<seq>` of the query (DESIGN-33 I5), decoded; `None` when there is no `m`
/// key at all: an older web app, which gets this core's events only. Values that do not parse
/// (and an empty `m=`, which a newer web app sends when it knows no machine) are left out. A
/// run is a ULID, so the last two `:` split it.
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

/// What one socket sends: this core's events and, for a newer web app, the machines'.
struct Feed {
    local: Subscription,
    remote: Option<RemoteSubscription>,
}

impl Feed {
    /// The next event as JSON; `None` once either side cut the socket off for falling behind.
    /// Cancel-safe.
    async fn next(&mut self) -> Option<Result<String, serde_json::Error>> {
        let Some(remote) = self.remote.as_mut() else {
            return self.local.next().await.map(|e| serde_json::to_string(&*e));
        };
        // This core's side first: `machine.resync` goes out on it before the machine's events
        // it announces, and must reach the socket before them.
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
    // The gate let it through, so it is the token or a sign-in cookie.
    let (sign_in, token) = match auth {
        Some(Extension(Auth::Cookie { id_hash })) => (Some(id_hash), false),
        Some(Extension(Auth::Bearer)) => (None, true),
        None => (None, false),
    };
    // A browser saying `relay=1` is still a browser.
    let relay = token && says_relay(&uri);
    // The machines' side first: a machine that starts over in between is told about on the
    // bus, which this subscription then still gets.
    let remote = cursors.as_ref().map(|c| state.relay.subscribe(c));
    let runs = match &remote {
        Some(r) => r.runs.clone(),
        None => state.relay.runs(),
    };
    let mut local = state.bus.subscribe(since, run.as_deref());
    let relay = relay.then(|| {
        // Listed before what is still open is read: a request made in between comes twice rather
        // than never.
        let relay = state.relays.connect();
        // What changed at that Hub while it could not say so.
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
    // Counted from now: dropped with the callback when the upgrade does not happen.
    let open = Counted::new(&state.sockets);
    // A browser's socket is counted again, for the quota service; the CLI's is not.
    let browser = sign_in.is_some().then(|| Counted::new(&state.browsers));
    upgrade.on_upgrade(move |socket| async move {
        stream(socket, subscription, state, sign_in, relay).await;
        drop(browser);
        drop(open);
    })
}

/// One event socket in a count (`MachinesState::sockets`, `MachinesState::browsers`), for as long as it
/// is held.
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

/// Sends the subscription's events until the client goes away, falls behind, is no longer
/// signed in or its device locks, or the server stops. `sign_in` is the `id_hash` of a
/// browser's sign-in; `None` for the token. `relay`: another Hub relays this core through it;
/// dropped (the relay ended) as this returns.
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
    let mut lock_changes = state.auth.locks.subscribe();
    // Checked once at the start too: a lock between the gate and this subscription would
    // otherwise wait for the next ping.
    lock_changes.mark_changed();
    let lock_after = state.auth.lock_after_secs();
    // Off after a check that could not read the database, until the next ping: the time may
    // have passed already, and waiting for it would not wait.
    let mut watch_due = true;
    let pong_timeout = state.hooks.relay_pong_timeout();
    let mut last_pong = Instant::now();
    loop {
        let due = sign_in
            .as_deref()
            .and_then(|id_hash| state.auth.locks.deadline(id_hash, lock_after));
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
                match event {
                    Ok(text) => Some(Message::Text(text.into())),
                    Err(e) => {
                        state.log.error(&format!("Cannot send an event: {e}"));
                        return;
                    }
                }
            }
            text = said(&mut relay) => Some(Message::Text(text.into())),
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
                // Anything else a client sends means nothing here.
                Some(Ok(_)) => continue,
            },
            // Only a relay is closed for answering no ping.
            () = tokio::time::sleep_until(last_pong + pong_timeout), if relay.is_some() => {
                state.log.info(RELAY_PONG_TIMEOUT_LOG);
                close(&mut socket, close_code::AWAY).await;
                return;
            }
            // Only a browser's socket watches the locks.
            _ = lock_changes.changed(), if sign_in.is_some() => None,
            () = lock_due(&*state.clock, due), if sign_in.is_some() && watch_due => None,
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
        // A client that reads nothing must not keep its socket open once the server stops, nor
        // a relay that answers no ping: a peer gone without a word stops reading too.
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

/// The next text for the relay to send; never for a socket that is none.
async fn said(relay: &mut Option<RelayGuard>) -> String {
    match relay {
        Some(relay) => relay.said().await,
        None => std::future::pending().await,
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
    state: &MachinesState,
    id_hash: &str,
    lock_after: i64,
) -> Result<Option<u16>, ()> {
    match state.auth.sign_in_alive(id_hash).await {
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
    let now = state.clock.now();
    if state.auth.locks.is_locked(id_hash, now, lock_after) {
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
