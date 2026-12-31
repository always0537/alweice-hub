use std::future::{Future, pending};
use std::io;
use std::pin::pin;
use std::time::Duration;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{self, WebSocket, WebSocketUpgrade};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{Sink, SinkExt, Stream, StreamExt, stream};
use hub_base::auth::{VIA_BROWSER, VIA_HEADER};
use hub_base::error::ApiError;
use hub_live::sign_in_watch::{AWAY, LOCKED, SIGNED_OUT, SignInWatch};
use hub_live::socket::close;
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};

use super::forward::{Target, is_auth_error, launch_header, started_of};
use super::{MachineId, Machines, Reason, Route};
use crate::MachinesState;
use crate::events::Counted;

#[cfg(test)]
mod tests;

const NOT_FOUND: u16 = 4404;
const OFFLINE: u16 = 4409;
const TAKEN_OVER: u16 = 4410;

const MAX_MESSAGE: usize = 1024 * 1024;

const MAX_EARLY: usize = 16;

const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

const HANG_UP_WAIT: Duration = Duration::from_secs(2);

const SIGNED_OUT_LOG: &str = "Closed a socket to a machine: its sign-in is no longer valid.";
const LOCKED_LOG: &str = "Closed a socket to a machine: its device is locked.";

pub(crate) type RemoteSocket = WebSocketStream<TcpStream>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotOpened {
    Refused,
    NotFound,
    Offline,
    Failed,
}

impl NotOpened {
    fn of(status: StatusCode, body: &[u8]) -> NotOpened {
        match status {
            StatusCode::NOT_FOUND => NotOpened::NotFound,
            _ if is_auth_error(status, body) => NotOpened::Refused,
            _ => NotOpened::Failed,
        }
    }

    fn code(self) -> u16 {
        match self {
            NotOpened::Refused | NotOpened::Offline => OFFLINE,
            NotOpened::NotFound => NOT_FOUND,
            NotOpened::Failed => AWAY,
        }
    }
}

pub(crate) async fn connect(
    to: &Target,
    path: &str,
    extra: HeaderMap,
    config: Option<WebSocketConfig>,
) -> Result<RemoteSocket, NotOpened> {
    let addr = to.base.strip_prefix("http://").ok_or(NotOpened::Failed)?;
    let request = upgrade_request(to, addr, path, extra).ok_or(NotOpened::Failed)?;
    let opening = async {
        let stream = connect_without_delay(addr)
            .await
            .map_err(|_| NotOpened::Failed)?;
        match tokio_tungstenite::client_async_with_config(request, stream, config).await {
            Ok((socket, _)) => Ok(socket),
            Err(tungstenite::Error::Http(resp)) => {
                let body = resp.body().as_deref().unwrap_or_default();
                Err(NotOpened::of(resp.status(), body))
            }
            Err(_) => Err(NotOpened::Failed),
        }
    };
    tokio::time::timeout(OPEN_TIMEOUT, opening)
        .await
        .unwrap_or(Err(NotOpened::Failed))
}

async fn connect_without_delay(addr: &str) -> io::Result<TcpStream> {
    let stream = TcpStream::connect(addr).await?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn upgrade_request(to: &Target, addr: &str, path: &str, extra: HeaderMap) -> Option<Request<()>> {
    let mut request = format!("ws://{addr}{path}").into_client_request().ok()?;
    let headers = request.headers_mut();
    headers.extend(extra);
    headers.insert(header::HOST, HeaderValue::from_str(&to.host).ok()?);
    let bearer = HeaderValue::from_str(&format!("Bearer {}", to.token)).ok()?;
    headers.insert(header::AUTHORIZATION, bearer);
    Some(request)
}

pub(super) fn for_a_browser(launch: Option<(HeaderName, HeaderValue)>) -> HeaderMap {
    let via = HeaderValue::from_static(VIA_BROWSER);
    let mut headers = HeaderMap::from_iter([(HeaderName::from_static(VIA_HEADER), via)]);
    headers.extend(launch);
    headers
}

pub(super) struct Asked {
    pub(super) machine: MachineId,
    pub(super) rest: String,
    pub(super) path: String,
}

pub(super) fn open(
    state: &MachinesState,
    asked: Asked,
    id_hash: String,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return ApiError::bad_request("Connect with a WebSocket.").into_response();
    };
    let state = state.clone();
    let open = Counted::new(&state.sockets);
    let upgrade = upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE);
    upgrade.on_upgrade(async move |mut browser| {
        let mut remote = None;
        let code = serve(&mut browser, &mut remote, &state, &asked, id_hash).await;
        let close_browser = async move {
            if let Some(code) = code {
                close(&mut browser, code).await;
            }
        };
        tokio::join!(close_browser, hang_up(remote));
        drop(open);
    })
}

async fn hang_up(remote: Option<RemoteSocket>) {
    let Some(mut remote) = remote else {
        return;
    };
    let handshake = async {
        if remote.close(None).await.is_ok() {
            while let Some(Ok(_)) = remote.next().await {}
        }
    };
    let _ = tokio::time::timeout(HANG_UP_WAIT, handshake).await;
}

async fn serve(
    browser: &mut WebSocket,
    remote: &mut Option<RemoteSocket>,
    state: &MachinesState,
    asked: &Asked,
    id_hash: String,
) -> Option<u16> {
    let mut sign_in = SignInWatch::new(
        &state.auth,
        state.clock.clone(),
        Some(id_hash),
        state.closing.clone(),
        state.base_hooks.events_ping(),
    );
    tokio::select! {
        biased;
        code = sign_in.ended() => {
            match code {
                SIGNED_OUT => state.log.info(SIGNED_OUT_LOG),
                LOCKED => state.log.info(LOCKED_LOG),
                _ => {}
            }
            Some(code)
        }
        code = pass_on(browser, remote, &state.machines, asked) => code,
    }
}

async fn pass_on(
    browser: &mut WebSocket,
    remote: &mut Option<RemoteSocket>,
    machines: &Machines,
    asked: &Asked,
) -> Option<u16> {
    let (to_browser, from_browser) = browser.split();
    let mut from_browser = from_browser.map(heard_from_browser);
    let mut early = Vec::new();
    let opening = open_remote(machines, asked);
    let remote = match unless_it_leaves(opening, &mut from_browser, &mut early).await? {
        Ok(opened) => remote.insert(opened),
        Err(not_opened) => return Some(not_opened.code()),
    };
    let (to_remote, from_remote) = remote.split();
    let from_remote = from_remote.map(heard_from_remote);
    let early = stream::iter(early.into_iter().map(Heard::Message));
    pass_both_ways(
        early.chain(from_browser),
        to_remote,
        from_remote,
        to_browser,
    )
    .await
}

async fn open_remote(machines: &Machines, asked: &Asked) -> Result<RemoteSocket, NotOpened> {
    let id = &asked.machine;
    let extra = for_a_browser(launch_after_a_take_over(machines, asked).await);
    let opened = open_with_a_new_token(
        || target_of(machines.get(id).is_some(), machines.route(id)),
        |to| connect_with_limits(to, asked.path.clone(), extra.clone()),
        || machines.refresh_token(id),
    )
    .await;
    if let Err(NotOpened::Refused) = opened {
        let (machines, id) = (machines.clone(), id.clone());
        tokio::spawn(async move { machines.disconnect(&id, Reason::HubMissing).await });
    }
    opened
}

async fn launch_after_a_take_over(
    machines: &Machines,
    asked: &Asked,
) -> Option<(HeaderName, HeaderValue)> {
    let (kind, id) = started_of(&asked.rest)?;
    let _turn = machines.launches().turn(&asked.machine, id).await;
    launch_header(machines, &asked.machine, Some((kind, id))).await
}

async fn connect_with_limits(
    to: Target,
    path: String,
    extra: HeaderMap,
) -> Result<RemoteSocket, NotOpened> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    connect(&to, &path, extra, Some(config)).await
}

fn target_of(is_listed: bool, route: Route) -> Result<Target, NotOpened> {
    match route {
        _ if !is_listed => Err(NotOpened::NotFound),
        Route::Up { base, host, token } => Ok(Target { base, host, token }),
        Route::Offline | Route::Incompatible => Err(NotOpened::Offline),
    }
}

async fn open_with_a_new_token<T, Opening, Renewing>(
    target: impl Fn() -> Result<Target, NotOpened>,
    open: impl Fn(Target) -> Opening,
    renew: impl FnOnce() -> Renewing,
) -> Result<T, NotOpened>
where
    Opening: Future<Output = Result<T, NotOpened>>,
    Renewing: Future<Output = bool>,
{
    match open(target()?).await {
        Err(NotOpened::Refused) if renew().await => open(target()?).await,
        opened => opened,
    }
}

#[derive(Debug, PartialEq)]
enum Heard<M> {
    Message(M),
    Control,
    Closed(Option<u16>),
}

fn heard_from_browser(message: Result<ws::Message, axum::Error>) -> Heard<Message> {
    match message {
        Ok(ws::Message::Text(text)) => Heard::Message(Message::text(text.as_str())),
        Ok(ws::Message::Binary(data)) => Heard::Message(Message::Binary(data)),
        Ok(ws::Message::Ping(_) | ws::Message::Pong(_)) => Heard::Control,
        Ok(ws::Message::Close(frame)) => Heard::Closed(frame.map(|frame| frame.code)),
        Err(_) => Heard::Closed(None),
    }
}

fn heard_from_remote(message: tungstenite::Result<Message>) -> Heard<ws::Message> {
    match message {
        Ok(Message::Text(text)) => Heard::Message(ws::Message::Text(text.as_str().into())),
        Ok(Message::Binary(data)) => Heard::Message(ws::Message::Binary(data)),
        Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => Heard::Control,
        Ok(Message::Close(frame)) => Heard::Closed(frame.map(|frame| frame.code.into())),
        Err(_) => Heard::Closed(None),
    }
}

fn code_for_browser(from_remote: Option<u16>) -> u16 {
    match from_remote {
        Some(code @ (AWAY | NOT_FOUND | TAKEN_OVER)) => code,
        _ => AWAY,
    }
}

async fn unless_it_leaves<T, M>(
    opening: impl Future<Output = T>,
    from: &mut (impl Stream<Item = Heard<M>> + Unpin),
    early: &mut Vec<M>,
) -> Option<T> {
    let mut opening = pin!(opening);
    loop {
        tokio::select! {
            opened = &mut opening => return Some(opened),
            heard = from.next(), if early.len() < MAX_EARLY => match heard {
                Some(Heard::Message(message)) => early.push(message),
                Some(Heard::Control) => {}
                Some(Heard::Closed(_)) | None => return None,
            }
        }
    }
}

async fn pass_both_ways<R, B>(
    from_browser: impl Stream<Item = Heard<R>> + Unpin,
    to_remote: impl Sink<R> + Unpin,
    from_remote: impl Stream<Item = Heard<B>> + Unpin,
    to_browser: impl Sink<B> + Unpin,
) -> Option<u16> {
    let typed = async {
        if let Passed::Unsent = pass_all(from_browser, to_remote).await {
            wait_for_the_remotes_code().await
        }
    };
    tokio::select! {
        () = typed => None,
        passed = pass_all(from_remote, to_browser) => match passed {
            Passed::Closed(code) => Some(code_for_browser(code)),
            Passed::Unsent => None,
        },
    }
}

async fn wait_for_the_remotes_code() {
    pending().await
}

enum Passed {
    Closed(Option<u16>),
    Unsent,
}

async fn pass_all<M>(
    mut from: impl Stream<Item = Heard<M>> + Unpin,
    mut to: impl Sink<M> + Unpin,
) -> Passed {
    while let Some(heard) = from.next().await {
        match heard {
            Heard::Message(message) => {
                if to.send(message).await.is_err() {
                    return Passed::Unsent;
                }
            }
            Heard::Control => {}
            Heard::Closed(code) => return Passed::Closed(code),
        }
    }
    Passed::Closed(None)
}
