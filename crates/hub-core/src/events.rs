//! `GET /api/events?since=<seq>&run=<run id>`: the sessions' events over one WebSocket
//! (DESIGN-05 I3). The sign-in gate and the request checks (Host, and `Origin` for an upgrade)
//! run before the upgrade. The server only sends: `hello` first, then `resync` or the events
//! after `since`, then every new event, each as one text message holding the event's JSON. What
//! the client sends is read and dropped. A client that falls too far behind is closed with
//! `1001`.
//!
//! Every [`PING_EVERY`] the server sends a ping and checks a browser's sign-in again (K25):
//! once it is gone (signed out, the password set again, expired) the socket is closed with
//! [`SIGNED_OUT`]. The CLI's token is not checked again: it only changes when the core starts.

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
use tokio::time::{Instant, MissedTickBehavior};

use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;
use crate::sessions::Subscription;

pub const EVENTS_PATH: &str = "/api/events";

/// How often a ping is sent and a browser's sign-in checked again.
pub const PING_EVERY: Duration = Duration::from_secs(20);

/// The close code when the sign-in of the socket is no longer valid; the web app then goes to
/// the sign-in page.
pub const SIGNED_OUT: u16 = 4401;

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
    upgrade.on_upgrade(move |socket| stream(socket, subscription, state, sign_in))
}

/// Sends the subscription's events until the client goes away, falls behind or is no longer
/// signed in. `sign_in` is the `id_hash` of a browser's sign-in; `None` for the token.
async fn stream(
    mut socket: WebSocket,
    mut subscription: Subscription,
    state: Arc<AppState>,
    sign_in: Option<String>,
) {
    let every = state.config.hooks.events_ping();
    let mut ping = tokio::time::interval_at(Instant::now() + every, every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            event = subscription.next() => {
                let Some(event) = event else {
                    // Cut off: the client fell too far behind (or the sessions are gone).
                    close(&mut socket, close_code::AWAY).await;
                    return;
                };
                let text = match serde_json::to_string(&*event) {
                    Ok(text) => text,
                    Err(e) => {
                        state.log.error(&format!("Cannot send an event: {e}"));
                        return;
                    }
                };
                if socket.send(Message::Text(text.into())).await.is_err() {
                    return;
                }
            }
            message = socket.recv() => match message {
                // What the client sends means nothing here.
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            _ = ping.tick() => {
                if let Some(id_hash) = &sign_in {
                    match state.sign_in_alive(id_hash).await {
                        Ok(true) => {}
                        Ok(false) => {
                            close(&mut socket, SIGNED_OUT).await;
                            return;
                        }
                        // Not a reason to drop the client; the next ping checks again.
                        Err(e) => state.log.error(&format!("Cannot check a sign-in: {e}")),
                    }
                }
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Closes the socket with `code`.
async fn close(socket: &mut WebSocket, code: u16) {
    let frame = CloseFrame {
        code,
        reason: "".into(),
    };
    let _ = socket.send(Message::Close(Some(frame))).await;
}
