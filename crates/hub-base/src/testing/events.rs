//! `GET /api/events?since=<seq>&run=<run>` of [`super::PartCore`]: the events of the part's bus and
//! nothing else. The whole core's socket (`events.rs` of hub-core) also pings, checks the sign-in
//! and the lock again, relays and names the machines; tests of those need the whole core.

use std::sync::Arc;

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Query, State};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use tokio::sync::watch;

use crate::PartEnv;
use crate::bus::{Bus, Subscription};

#[derive(Clone)]
struct Events {
    bus: Arc<Bus>,
    closing: watch::Receiver<bool>,
}

#[derive(Deserialize)]
struct EventsQuery {
    since: u64,
    run: Option<String>,
}

pub(super) fn routes(env: &PartEnv) -> Router {
    Router::new()
        .route("/api/events", get(events))
        .with_state(Events {
            bus: env.bus.clone(),
            closing: env.closing.clone(),
        })
}

async fn events(
    State(state): State<Events>,
    Query(query): Query<EventsQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let subscription = state.bus.subscribe(query.since, query.run.as_deref());
    upgrade.on_upgrade(move |socket| stream(socket, subscription, state.closing))
}

async fn stream(
    mut socket: WebSocket,
    mut subscription: Subscription,
    mut closing: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            () = server_stops(&mut closing) => break,
            event = subscription.next() => {
                let Some(event) = event else { break };
                let text = serde_json::to_string(&*event).unwrap();
                if socket.send(Message::Text(text.into())).await.is_err() {
                    return;
                }
            }
            message = socket.recv() => match message {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
        }
    }
    let frame = CloseFrame {
        code: close_code::AWAY,
        reason: "".into(),
    };
    if socket.send(Message::Close(Some(frame))).await.is_err() {
        return;
    }
    // A socket dropped with the client's answer unread may be reset, which can lose the frame.
    while let Some(Ok(_)) = socket.recv().await {}
}

async fn server_stops(closing: &mut watch::Receiver<bool>) {
    let _ = closing.wait_for(|closing| *closing).await;
}
