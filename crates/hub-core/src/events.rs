//! `GET /api/events?since=<seq>&run=<run id>`: the sessions' events over one WebSocket
//! (DESIGN-05 I3). The sign-in gate and the request checks run before the upgrade. The server
//! only sends: `hello` first, then `resync` or the events after `since`, then every new event,
//! each as one text message holding the event's JSON. What the client sends is read and
//! dropped. A client that falls too far behind is closed with `1001`.

use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;

use crate::error::ApiError;
use crate::log::Log;
use crate::server::AppState;
use crate::sessions::Subscription;

pub const EVENTS_PATH: &str = "/api/events";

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
    let subscription = state.sessions.subscribe(since, run.as_deref());
    let log = state.log.clone();
    upgrade.on_upgrade(move |socket| stream(socket, subscription, log))
}

/// Sends the subscription's events until the client goes away or falls behind.
async fn stream(mut socket: WebSocket, mut subscription: Subscription, log: Log) {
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
                        log.error(&format!("Cannot send an event: {e}"));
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
