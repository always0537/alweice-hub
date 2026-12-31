use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use axum::http::{HeaderValue, StatusCode, header};
use hub_base::bus::Bus;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};

use super::cache::{self, Coalesced};
use super::forward::is_auth_error;
use super::{MachineId, MachineState, Machines, Reason, Route};
use crate::events::EVENTS_PATH;
use crate::launches::Launches;
use crate::messages::Messages;
use crate::messages::requests::REQUEST;
use crate::push::notifier::{FromRemote, PLUGINS_NOTICE};
use crate::push::{NoticeKind, SessionNotice};

#[cfg(test)]
mod tests;

pub const BUFFER: usize = 10_000;

pub const RECONNECT_AFTER: Duration = Duration::from_secs(1);

const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

pub const DOWN_FOR: Duration = Duration::from_secs(8);

const _: () = assert!(RECONNECT_AFTER.as_secs() + DOWN_FOR.as_secs() + 2 <= 15);

#[derive(Debug, Default)]
struct Outage {
    since: Option<Instant>,
}

impl Outage {
    fn failed(&mut self, now: Instant) -> bool {
        let since = *self.since.get_or_insert(now);
        now.saturating_duration_since(since) >= DOWN_FOR
    }

    fn clear(&mut self) {
        self.since = None;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemoteEvent {
    pub machine: String,
    pub seq: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub session: Option<String>,
    pub data: Value,
    #[serde(skip)]
    pub is_new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub id: MachineId,
    pub run: String,
    pub seq: u64,
}

#[derive(Debug, Default)]
struct Kept {
    run: Option<String>,
    last: u64,
    buffer: VecDeque<Arc<RemoteEvent>>,
    live: bool,
}

impl Kept {
    fn covers(&self, since: u64) -> bool {
        let oldest = self.buffer.front().map_or(self.last + 1, |e| e.seq);
        !(self.last > since && oldest > since + 1)
    }
}

pub(crate) struct Buffers {
    kept: HashMap<MachineId, Kept>,
    sender: broadcast::Sender<Arc<RemoteEvent>>,
}

impl Buffers {
    pub(crate) fn new(capacity: usize) -> Buffers {
        Buffers {
            kept: HashMap::new(),
            sender: broadcast::channel(capacity.max(1)).0,
        }
    }

    fn hello(&mut self, id: &str, run: &str) -> bool {
        let kept = self.kept.entry(id.to_string()).or_default();
        let other = kept.run.as_deref().is_some_and(|r| r != run);
        if other {
            kept.buffer.clear();
            kept.last = 0;
        }
        kept.run = Some(run.to_string());
        kept.live = true;
        other
    }

    fn resync(&mut self, id: &str, seq: u64) {
        let kept = self.kept.entry(id.to_string()).or_default();
        kept.buffer.clear();
        kept.last = seq;
    }

    pub(crate) fn push(&mut self, event: RemoteEvent) {
        let kept = self.kept.entry(event.machine.clone()).or_default();
        kept.last = event.seq;
        if kept.buffer.len() == BUFFER {
            kept.buffer.pop_front();
        }
        let event = Arc::new(event);
        kept.buffer.push_back(event.clone());
        let _ = self.sender.send(event);
    }

    fn pause(&mut self, id: &str) {
        if let Some(kept) = self.kept.get_mut(id) {
            kept.live = false;
        }
    }

    fn forget(&mut self, id: &str) {
        self.kept.remove(id);
    }

    fn cursor(&self, id: &str) -> (u64, Option<String>) {
        self.kept
            .get(id)
            .map_or((0, None), |k| (k.last, k.run.clone()))
    }

    pub(crate) fn runs(&self) -> BTreeMap<MachineId, String> {
        self.kept
            .iter()
            .filter(|(_, k)| k.live)
            .filter_map(|(id, k)| Some((id.clone(), k.run.clone()?)))
            .collect()
    }

    pub(crate) fn subscribe(&self, cursors: &[Cursor]) -> RemoteSubscription {
        let mut backlog = VecDeque::new();
        let mut resync = Vec::new();
        let runs = self.runs();
        for (id, run) in &runs {
            let kept = &self.kept[id];
            match cursors.iter().rev().find(|c| &c.id == id) {
                Some(c) if &c.run == run && kept.covers(c.seq) => {
                    backlog.extend(kept.buffer.iter().filter(|e| e.seq > c.seq).cloned());
                }
                _ => resync.push(id.clone()),
            }
        }
        RemoteSubscription {
            runs,
            resync,
            backlog,
            receiver: Some(self.sender.subscribe()),
        }
    }
}

pub struct RemoteSubscription {
    pub runs: BTreeMap<MachineId, String>,
    pub resync: Vec<MachineId>,
    backlog: VecDeque<Arc<RemoteEvent>>,
    receiver: Option<broadcast::Receiver<Arc<RemoteEvent>>>,
}

impl RemoteSubscription {
    pub async fn next(&mut self) -> Option<Arc<RemoteEvent>> {
        if let Some(event) = self.backlog.pop_front() {
            return Some(event);
        }
        let receiver = self.receiver.as_mut()?;
        match receiver.recv().await {
            Ok(event) => Some(event),
            Err(_) => {
                self.receiver = None;
                None
            }
        }
    }
}

struct Inner {
    buffers: Mutex<Buffers>,
    machines: Machines,
    notices: UnboundedSender<FromRemote>,
    messages: Arc<Messages>,
    browsers: watch::Receiver<usize>,
    tasks: Mutex<HashMap<MachineId, JoinHandle<()>>>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone)]
pub struct Relay {
    inner: Arc<Inner>,
}

impl Relay {
    pub(crate) fn start(
        machines: Machines,
        bus: Weak<Bus>,
        notices: UnboundedSender<FromRemote>,
        messages: Arc<Messages>,
        browsers: watch::Receiver<usize>,
        capacity: usize,
    ) -> Relay {
        let relay = Relay {
            inner: Arc::new(Inner {
                buffers: Mutex::new(Buffers::new(capacity)),
                machines,
                notices,
                messages,
                browsers,
                tasks: Mutex::default(),
                supervisor: Mutex::default(),
            }),
        };
        let following = relay.clone();
        *locked(&relay.inner.supervisor) = Some(tokio::spawn(following.follow(bus)));
        relay
    }

    pub fn runs(&self) -> BTreeMap<MachineId, String> {
        locked(&self.inner.buffers).runs()
    }

    pub fn subscribe(&self, cursors: &[Cursor]) -> RemoteSubscription {
        locked(&self.inner.buffers).subscribe(cursors)
    }

    pub(crate) fn shutdown(&self) {
        if let Some(supervisor) = locked(&self.inner.supervisor).take() {
            supervisor.abort();
        }
        for (_, task) in locked(&self.inner.tasks).drain() {
            task.abort();
        }
    }

    async fn follow(self, bus: Weak<Bus>) {
        let mut since = 0;
        let mut run: Option<String> = None;
        loop {
            let Some(live) = bus.upgrade() else {
                return;
            };
            let mut subscription = live.subscribe(since, run.as_deref());
            drop(live);
            while let Some(event) = subscription.next().await {
                since = since.max(event.seq);
                match event.kind.as_str() {
                    "hello" => run = event.data["run"].as_str().map(str::to_string),
                    "resync" => self.reconcile(),
                    "machine.state" => self.on_state(&event.data),
                    "machine.removed" => {
                        if let Some(id) = event.data["id"].as_str() {
                            self.end(id, true);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn on_state(&self, data: &Value) {
        let Some(id) = data["id"].as_str() else {
            return;
        };
        if data["state"] == "connected" && data["compatible"] == true {
            if !self.is_running(id) {
                self.begin(id);
            }
        } else {
            self.end(id, false);
        }
    }

    fn reconcile(&self) {
        let machines = self.inner.machines.list();
        let listed: Vec<&str> = machines.iter().map(|m| m.id.as_str()).collect();
        let gone: Vec<MachineId> = locked(&self.inner.buffers)
            .kept
            .keys()
            .filter(|id| !listed.contains(&id.as_str()))
            .cloned()
            .collect();
        for id in gone {
            self.end(&id, true);
        }
        for m in &machines {
            if m.state == MachineState::Connected && m.compatible {
                if !self.is_running(&m.id) {
                    self.begin(&m.id);
                }
            } else {
                self.end(&m.id, false);
            }
        }
    }

    fn is_running(&self, id: &str) -> bool {
        locked(&self.inner.tasks)
            .get(id)
            .is_some_and(|t| !t.is_finished())
    }

    fn begin(&self, id: &str) {
        let task = tokio::spawn(self.clone().relay(id.to_string()));
        if let Some(old) = locked(&self.inner.tasks).insert(id.to_string(), task) {
            old.abort();
        }
    }

    fn end(&self, id: &str, forget: bool) {
        if let Some(task) = locked(&self.inner.tasks).remove(id) {
            task.abort();
        }
        let mut buffers = locked(&self.inner.buffers);
        if forget {
            buffers.forget(id);
        } else {
            buffers.pause(id);
        }
    }

    async fn relay(self, id: MachineId) {
        let machines = self.inner.machines.clone();
        let reader = machines.clone();
        let read_id = id.clone();
        let list = Coalesced::spawn(cache::EVERY, move || {
            let (machines, id) = (reader.clone(), read_id.clone());
            async move { machines.read_session_list(&id).await }
        });
        list.poke();
        let mut period = Period {
            announce: true,
            cut: Cut::default(),
        };
        let mut refreshed = false;
        let mut outage = Outage::default();
        loop {
            let Route::Up { base, host, token } = machines.route(&id) else {
                return;
            };
            let (since, run) = locked(&self.inner.buffers).cursor(&id);
            match open(&base, &host, &token, since, run.as_deref()).await {
                Ok(socket) => {
                    refreshed = false;
                    outage.clear();
                    self.read(&id, socket, &mut period, &list).await;
                }
                Err(OpenError::Refused) if !refreshed && machines.refresh_token(&id).await => {
                    refreshed = true;
                    continue;
                }
                Err(OpenError::Refused) => {
                    let (machines, id) = (machines.clone(), id.clone());
                    tokio::spawn(async move { machines.disconnect(&id, Reason::HubMissing).await });
                    return;
                }
                Err(OpenError::Failed) => {
                    if outage.failed(Instant::now()) {
                        if !machines.check_answers(&id).await {
                            return;
                        }
                        outage.clear();
                    }
                }
            }
            tokio::time::sleep(RECONNECT_AFTER).await;
        }
    }

    async fn read(
        &self,
        id: &str,
        mut socket: WebSocketStream<TcpStream>,
        period: &mut Period,
        list: &Coalesced,
    ) {
        use futures_util::{SinkExt, StreamExt};
        let mut browsers = self.inner.browsers.clone();
        let mut told = *browsers.borrow_and_update();
        if socket.send(viewers(told)).await.is_err() {
            return;
        }
        let mut counting = true;
        let mut announced = false;
        loop {
            // tungstenite answers the remote's pings only as it reads, and the remote closes one
            // that answers none: so the socket is read all along.
            tokio::select! {
                message = socket.next() => {
                    let Some(Ok(message)) = message else {
                        return;
                    };
                    match message {
                        Message::Text(text) => {
                            self.take(id, &text, period, &mut announced, list).await;
                        }
                        Message::Close(_) => return,
                        _ => {}
                    }
                }
                changed = browsers.changed(), if counting => {
                    if changed.is_err() {
                        counting = false;
                        continue;
                    }
                    let now = *browsers.borrow_and_update();
                    if viewers_due(told, now) {
                        told = now;
                        if socket.send(viewers(now)).await.is_err() {
                            return;
                        }
                    }
                }
            }
        }
    }

    async fn take(
        &self,
        id: &str,
        text: &str,
        period: &mut Period,
        announced: &mut bool,
        list: &Coalesced,
    ) {
        let Ok(event) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let seq = event["seq"].as_u64().unwrap_or(0);
        match event["type"].as_str() {
            Some("hello") => {
                let run = event["data"]["run"].as_str().unwrap_or_default();
                if period.cut.run.as_deref().is_some_and(|r| r != run) {
                    self.inner.machines.reread_after_restart(&id.to_string());
                }
                period.cut.hello(run, event["data"]["seq"].as_u64());
                let other = locked(&self.inner.buffers).hello(id, run);
                *announced = period.announce || other;
                if *announced {
                    period.announce = false;
                    self.resync_browsers(id);
                }
            }
            Some("resync") => {
                period.cut.resync();
                locked(&self.inner.buffers).resync(id, seq);
                if !*announced {
                    self.resync_browsers(id);
                }
                *announced = false;
            }
            Some(REQUEST) => self.inner.messages.requested(id, &event["data"]),
            Some(kind) => {
                *announced = false;
                let relayed = RemoteEvent {
                    machine: id.to_string(),
                    seq,
                    kind: kind.to_string(),
                    session: event["session"].as_str().map(str::to_string),
                    data: event.get("data").cloned().unwrap_or(Value::Null),
                    is_new: period.cut.is_new(seq),
                };
                if relayed.is_new {
                    match kind {
                        NOTICE => self.notify(&relayed).await,
                        PLUGINS_NOTICE => self.give(FromRemote::Plugins {
                            machine: relayed.machine.clone(),
                            data: relayed.data.clone(),
                        }),
                        _ => {}
                    }
                }
                let changes_the_list = cache::changes_the_list(kind, &relayed.data);
                locked(&self.inner.buffers).push(relayed);
                if changes_the_list {
                    list.poke();
                }
            }
            None => {}
        }
    }

    async fn notify(&self, event: &RemoteEvent) {
        match own_notice(self.inner.machines.launches(), event).await {
            Ok(Some(notice)) => self.give(FromRemote::Session(notice)),
            Ok(None) => {}
            Err(e) => self.inner.machines.inner.log.error(&e),
        }
    }

    fn give(&self, notice: FromRemote) {
        let _ = self.inner.notices.send(notice);
    }

    fn resync_browsers(&self, id: &str) {
        self.inner
            .machines
            .publish("machine.resync", json!({ "id": id }));
    }
}

enum OpenError {
    Refused,
    Failed,
}

async fn open(
    base: &str,
    host: &str,
    token: &str,
    since: u64,
    run: Option<&str>,
) -> Result<WebSocketStream<TcpStream>, OpenError> {
    let addr = base.strip_prefix("http://").ok_or(OpenError::Failed)?;
    let mut url = format!("ws://{addr}{EVENTS_PATH}?since={since}");
    if let Some(run) = run {
        url.push_str(&format!("&run={run}"));
    }
    url.push_str("&relay=1");
    let mut request = url.into_client_request().map_err(|_| OpenError::Failed)?;
    let headers = request.headers_mut();
    headers.insert(
        header::HOST,
        HeaderValue::from_str(host).map_err(|_| OpenError::Failed)?,
    );
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| OpenError::Failed)?,
    );
    let opening = async {
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|_| OpenError::Failed)?;
        match tokio_tungstenite::client_async(request, stream).await {
            Ok((socket, _)) => Ok(socket),
            Err(tungstenite::Error::Http(resp)) => {
                let status =
                    StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
                let body = resp.body().as_deref().unwrap_or_default();
                Err(if is_auth_error(status, body) {
                    OpenError::Refused
                } else {
                    OpenError::Failed
                })
            }
            Err(_) => Err(OpenError::Failed),
        }
    };
    tokio::time::timeout(OPEN_TIMEOUT, opening)
        .await
        .unwrap_or(Err(OpenError::Failed))
}

fn viewers(browsers: usize) -> Message {
    Message::Text(
        json!({ "type": "viewers", "browsers": browsers })
            .to_string()
            .into(),
    )
}

fn viewers_due(told: usize, now: usize) -> bool {
    (told > 0) != (now > 0)
}

const NOTICE: &str = "session.notice";

struct Period {
    announce: bool,
    cut: Cut,
}

#[derive(Debug, Default)]
struct Cut {
    run: Option<String>,
    hello: Option<u64>,
    at: Option<u64>,
}

impl Cut {
    fn hello(&mut self, run: &str, seq: Option<u64>) {
        let first = self.run.is_none();
        let other = self.run.as_deref().is_some_and(|r| r != run);
        self.run = Some(run.to_string());
        self.hello = seq;
        if first || other || seq.is_none() {
            self.at = seq;
        }
    }

    fn resync(&mut self) {
        self.at = self.hello;
    }

    fn is_new(&self, seq: u64) -> bool {
        self.at.is_some_and(|at| seq > at)
    }
}

async fn own_notice(
    launches: &Launches,
    event: &RemoteEvent,
) -> Result<Option<SessionNotice>, String> {
    let notice = remote_notice(event)?;
    let Some(owner) = event.data["owner"].as_str() else {
        return Ok(None);
    };
    let own = launches.owns(&event.machine, &notice.session, owner).await;
    Ok(own.then_some(notice))
}

/// The error is for the log and leaves the title out: that is the remote's text.
fn remote_notice(event: &RemoteEvent) -> Result<SessionNotice, String> {
    let dropped = |why: String| format!("Dropped a notice from machine {}: {why}.", event.machine);
    let Some(data) = event.data.as_object() else {
        return Err(dropped("its data is not an object".to_string()));
    };
    let word = data.get("kind").unwrap_or(&Value::Null);
    let Some(kind) = word.as_str().and_then(NoticeKind::from_word) else {
        return Err(dropped(format!("unknown kind {word}")));
    };
    let Some(session) = &event.session else {
        return Err(dropped(format!("no session for kind {word}")));
    };
    let title = data
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let is_so = |field: &str| data.get(field) == Some(&Value::Bool(true));
    Ok(SessionNotice {
        machine: Some(event.machine.clone()),
        session: session.clone(),
        kind,
        title: title.to_string(),
        by_user: is_so("byUser"),
        again: is_so("again"),
        quota_until: data.get("quotaUntil").and_then(Value::as_i64),
        for_worker: false,
    })
}
