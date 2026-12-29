//! The events of each connected remote hub, relayed to this core's `/api/events` (DESIGN-33 I5,
//! ADR-33-2). For every machine that is connected and compatible, one task holds a WebSocket to
//! the remote's `/api/events` through the forward and keeps what comes in: each event as the
//! remote numbered it (its `seq` and `run` are the remote's; only `machine` becomes the
//! machine's id), the last [`BUFFER`] of them per machine, apart from this core's own. A browser
//! that reconnects gives each machine's cursor and gets what it missed from there
//! ([`Relay::subscribe`]).
//!
//! When the socket to the remote ends while the forward is still up, the task opens it again
//! after [`RECONNECT_AFTER`] from where it was. When that keeps failing for [`DOWN_FOR`], the
//! remote core is asked whether it still answers; one that does not (stopped on the remote, the
//! forward still up) takes the machine offline. `machine.resync` (on this core's bus, `data.id`
//! the machine) tells the browsers to read a machine's sessions and agents again: once each time
//! the machine connects, when the relay first reaches it, and after that only when the remote
//! started over (another `run`, or `resync`). Another `run` while the machine stays connected
//! also has the machine read again ([`Machines::reread_after_restart`]): the remote core may be
//! another version, or installed again.
//!
//! The socket says it is a relay (`relay=1`, DESIGN-34 I2), and tells the remote whether any
//! browser looks at this core (`viewers`): the remote then reads its quotas as if one looked at
//! it. Of the remote's notices, those of the sessions that are this Hub's (PRD-57) are pushed
//! here, and all those of its plugins (PRD-67).
//!
//! A `hub.request` on the socket is no event: the remote asks this Hub to do something for a session
//! of its own there (PRD-57), and no browser gets it ([`Messages::requested`]).
//!
//! What starts and ends the tasks is this core's own bus: `machine.state` (and
//! `machine.removed`). The same task keeps the machine's session list for the forwarding
//! (`cache`).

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
use crate::push::NoticeKind;
use crate::push::notifier::{FromRemote, PLUGINS_NOTICE, RemoteNotice};

#[cfg(test)]
mod tests;

/// How many events of each machine are kept for browsers that reconnect.
pub const BUFFER: usize = 10_000;

/// How long the relay waits before opening a lost socket to the remote again.
pub const RECONNECT_AFTER: Duration = Duration::from_secs(1);

/// How long opening the socket to the remote may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

/// How long opening the socket to the remote again may keep failing before the remote core is
/// asked whether it still answers ([`Machines::check_answers`]). A remote core that restarts is
/// back well within it; one stopped on the remote, its forward still up, takes the machine
/// offline about [`RECONNECT_AFTER`] plus this after it went away.
pub const DOWN_FOR: Duration = Duration::from_secs(8);

// Seen offline within 15 s, as when the network is lost: the first open fails RECONNECT_AFTER
// after the socket ended, and the check (`GET /api/auth/state`, up to 2 s) DOWN_FOR after that.
const _: () = assert!(RECONNECT_AFTER.as_secs() + DOWN_FOR.as_secs() + 2 <= 15);

/// The failed opens since the socket to the remote last opened.
#[derive(Debug, Default)]
struct Outage {
    /// When the first of them failed.
    since: Option<Instant>,
}

impl Outage {
    /// One more failed at `now`; `true` once they have gone on for [`DOWN_FOR`].
    fn failed(&mut self, now: Instant) -> bool {
        let since = *self.since.get_or_insert(now);
        now.saturating_duration_since(since) >= DOWN_FOR
    }

    fn clear(&mut self) {
        self.since = None;
    }
}

/// A remote's event as this core sends it on: the remote's envelope with `machine` set to the
/// machine's id. JSON like this core's own (`BusEvent`), which keeps `machine` a `&'static str`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemoteEvent {
    pub machine: String,
    /// The remote's.
    pub seq: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub session: Option<String>,
    pub data: Value,
}

/// Where a browser is in one machine's events: `m=<id>:<run>:<seq>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub id: MachineId,
    pub run: String,
    pub seq: u64,
}

/// What is kept of one machine's events.
#[derive(Debug, Default)]
struct Kept {
    /// The remote's run, from its last `hello`.
    run: Option<String>,
    /// The `seq` of the last event (or `resync`) received.
    last: u64,
    buffer: VecDeque<Arc<RemoteEvent>>,
    /// Relayed now: connected, and the remote said `hello`.
    live: bool,
}

impl Kept {
    /// Whether everything after `since` is here.
    fn covers(&self, since: u64) -> bool {
        let oldest = self.buffer.front().map_or(self.last + 1, |e| e.seq);
        !(self.last > since && oldest > since + 1)
    }
}

/// Every machine's kept events and the channel the new ones go out on, behind one lock so a
/// subscriber's replay and its receiver match ([`Buffers::subscribe`]).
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

    /// The remote said `hello` with `run`; `true` when that is another run than the kept
    /// events' (which are then dropped).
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

    /// The remote could not give what came after `last` (`resync` at its `seq`).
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
        // No subscriber is not an error.
        let _ = self.sender.send(event);
    }

    /// The relay of `id` stopped; its events stay for when it connects again.
    fn pause(&mut self, id: &str) {
        if let Some(kept) = self.kept.get_mut(id) {
            kept.live = false;
        }
    }

    fn forget(&mut self, id: &str) {
        self.kept.remove(id);
    }

    /// Where to read `id`'s events from: the last `seq` and the run.
    fn cursor(&self, id: &str) -> (u64, Option<String>) {
        self.kept
            .get(id)
            .map_or((0, None), |k| (k.last, k.run.clone()))
    }

    /// The run of every machine relayed now.
    pub(crate) fn runs(&self) -> BTreeMap<MachineId, String> {
        self.kept
            .iter()
            .filter(|(_, k)| k.live)
            .filter_map(|(id, k)| Some((id.clone(), k.run.clone()?)))
            .collect()
    }

    /// For each machine relayed now: what came after its cursor, or (another run, a cursor too
    /// old, or none) that it must be read again. Then every new event.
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

/// What one browser gets of the remotes' events.
pub struct RemoteSubscription {
    /// The run of every machine relayed when it subscribed.
    pub runs: BTreeMap<MachineId, String>,
    /// The machines it must read again (`machine.resync` for it alone).
    pub resync: Vec<MachineId>,
    backlog: VecDeque<Arc<RemoteEvent>>,
    /// `None` once cut off.
    receiver: Option<broadcast::Receiver<Arc<RemoteEvent>>>,
}

impl RemoteSubscription {
    /// The next event. `None` for good once the subscriber fell too far behind (or the relay is
    /// gone). Cancel-safe.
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
    /// Where the `session.notice`s of this Hub's sessions and the `plugins.notice`s go to be pushed
    /// (the notifier).
    notices: UnboundedSender<FromRemote>,
    messages: Arc<Messages>,
    /// `MachinesState::browsers`: how many browsers look at this core, for `viewers`.
    browsers: watch::Receiver<usize>,
    tasks: Mutex<HashMap<MachineId, JoinHandle<()>>>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The relays of every machine. Cheap to clone; the clones share everything.
#[derive(Clone)]
pub struct Relay {
    inner: Arc<Inner>,
}

impl Relay {
    /// Starts following `bus` for the machines' states; the notices of this Hub's sessions and of
    /// the machines' plugins go to `notices`, what the remotes ask for to `messages`, and each
    /// remote is told whether `browsers` (this core's) is above 0.
    /// `capacity`: how far a subscriber may fall behind, as on the bus.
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

    /// The run of every machine relayed now (`hello`'s `machines`).
    pub fn runs(&self) -> BTreeMap<MachineId, String> {
        locked(&self.inner.buffers).runs()
    }

    /// See [`Buffers::subscribe`].
    pub fn subscribe(&self, cursors: &[Cursor]) -> RemoteSubscription {
        locked(&self.inner.buffers).subscribe(cursors)
    }

    /// Ends every relay (the core is stopping).
    pub(crate) fn shutdown(&self) {
        if let Some(supervisor) = locked(&self.inner.supervisor).take() {
            supervisor.abort();
        }
        for (_, task) in locked(&self.inner.tasks).drain() {
            task.abort();
        }
    }

    /// Reads the bus from its start and keeps the relays in step with the machines.
    async fn follow(self, bus: Weak<Bus>) {
        let mut since = 0;
        let mut run: Option<String> = None;
        loop {
            let Some(live) = bus.upgrade() else {
                return;
            };
            let mut subscription = live.subscribe(since, run.as_deref());
            drop(live);
            // `None`: this fell behind; reading again from `since` gives the rest, or `resync`.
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
            // Said again while connected (after a remote update, PRD-35): the relay that runs
            // follows the remote core's restart by itself.
            if !self.is_running(id) {
                self.begin(id);
            }
        } else {
            self.end(id, false);
        }
    }

    /// After missing some of the bus: every machine as it is now.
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

    /// The machine just connected: a new relay for it.
    fn begin(&self, id: &str) {
        let task = tokio::spawn(self.clone().relay(id.to_string()));
        if let Some(old) = locked(&self.inner.tasks).insert(id.to_string(), task) {
            old.abort();
        }
    }

    /// Stops the machine's relay; `forget` drops its events too (it was removed).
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

    /// One machine's relay, for as long as its route is up: one period of its being connected.
    async fn relay(self, id: MachineId) {
        let machines = self.inner.machines.clone();
        let reader = machines.clone();
        let read_id = id.clone();
        let list = Coalesced::spawn(cache::EVERY, move || {
            let (machines, id) = (reader.clone(), read_id.clone());
            async move { machines.read_session_list(&id).await }
        });
        // Read once on connecting.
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
                // Its sign-in turned this away: a restarted remote core has a new token.
                Err(OpenError::Refused) if !refreshed && machines.refresh_token(&id).await => {
                    refreshed = true;
                    continue;
                }
                Err(OpenError::Refused) => {
                    // Its own task: taking the machine offline ends this one.
                    let (machines, id) = (machines.clone(), id.clone());
                    tokio::spawn(async move { machines.disconnect(&id, Reason::HubMissing).await });
                    return;
                }
                Err(OpenError::Failed) => {
                    if outage.failed(Instant::now()) {
                        // The remote core may have been stopped while the forward stays up.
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

    /// Takes in one socket's events until it ends. Tells the remote how many browsers look at
    /// this core (`viewers`) once the socket is open, then each time that goes from none to
    /// some or back.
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
        // Gone only when the core is: the relay is about to end too.
        let mut counting = true;
        // Set right after `machine.resync` went out for `hello`, so the `resync` that follows
        // it does not send a second one.
        let mut announced = false;
        loop {
            // Both are cancel-safe. The remote's socket is read all along (also while the count
            // changes): tungstenite answers its pings only as it reads, and a relay that
            // answers none is closed by the remote.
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

    /// One text message of the remote's socket.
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
                // Another run while connected: the remote core restarted, maybe as another
                // version or another install.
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
                };
                // Passed on to the browsers as any other event; pushed as well when it is new, and
                // this Hub's if it is a session's.
                if period.cut.is_new(seq) {
                    match kind {
                        NOTICE => self.notify(&relayed).await,
                        PLUGINS_NOTICE => self.give(FromRemote::Plugins {
                            machine: relayed.machine.clone(),
                            data: relayed.data.clone(),
                        }),
                        _ => {}
                    }
                }
                locked(&self.inner.buffers).push(relayed);
                if cache::changes_the_list(kind) {
                    list.poke();
                }
            }
            None => {}
        }
    }

    /// Gives the notifier a new `session.notice` of the remote when it is about a session of
    /// this Hub's, or logs what is wrong with it.
    async fn notify(&self, event: &RemoteEvent) {
        match own_notice(self.inner.machines.launches(), event).await {
            Ok(Some(notice)) => self.give(FromRemote::Session(notice)),
            Ok(None) => {}
            Err(e) => self.inner.machines.inner.log.error(&e),
        }
    }

    fn give(&self, notice: FromRemote) {
        // The notifier gone: the core is stopping.
        let _ = self.inner.notices.send(notice);
    }

    /// `machine.resync` on this core's bus. After the kept run changed: a browser that
    /// subscribes in between sees the new run and may get two, which only reads it twice.
    fn resync_browsers(&self, id: &str) {
        self.inner
            .machines
            .publish("machine.resync", json!({ "id": id }));
    }
}

enum OpenError {
    /// The remote's sign-in turned it away ([`is_auth_error`]).
    Refused,
    Failed,
}

/// Opens `ws://<forward>/api/events?since=<since>&run=<run>&relay=1` as the remote expects it:
/// its `Host` and token. `relay=1` tells it a Hub relays it.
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

/// The `viewers` message saying this core has `browsers` browsers (DESIGN-34 I2).
fn viewers(browsers: usize) -> Message {
    Message::Text(
        json!({ "type": "viewers", "browsers": browsers })
            .to_string()
            .into(),
    )
}

/// Whether the remote is told again, having been told `told` and the count now `now`: only
/// whether there is any browser matters to it.
fn viewers_due(told: usize, now: usize) -> bool {
    (told > 0) != (now > 0)
}

/// The event a remote gives for each of its notices (DESIGN-34 I1).
const NOTICE: &str = "session.notice";

/// What one relay task keeps while the machine stays connected.
struct Period {
    /// `machine.resync` is still due for this period.
    announce: bool,
    cut: Cut,
}

/// Which of a remote's `session.notice`s and `plugins.notice`s are new (DESIGN-34 I2, ADR-34-1,
/// DESIGN-67 I4): those after the `seq` of the first `hello` since the machine connected. The ones
/// up to it the remote had before, and replays to every socket that starts from 0; they were pushed
/// (or not) back then. Further sockets of the same run go on from there; a remote that started over
/// counts from 1 again, so the cut moves to the `hello` of the socket that says so (another run, or
/// `resync`). One for each period of being connected: going offline ends the relay task that holds
/// it.
#[derive(Debug, Default)]
struct Cut {
    /// The run of the last `hello`; `None` before the first.
    run: Option<String>,
    /// The `seq` of the last `hello`.
    hello: Option<u64>,
    /// Notices after this are new. `None`: none is (no `hello` yet, or one without a `seq`:
    /// a remote too old to give notices at all).
    at: Option<u64>,
}

impl Cut {
    /// A socket of the same run keeps the cut: what it replays after the cursor came after the
    /// cut too. Its `seq` is kept for a `resync` that may follow.
    fn hello(&mut self, run: &str, seq: Option<u64>) {
        let first = self.run.is_none();
        let other = self.run.as_deref().is_some_and(|r| r != run);
        self.run = Some(run.to_string());
        self.hello = seq;
        if first || other || seq.is_none() {
            self.at = seq;
        }
    }

    /// The remote could not give what came after the cursor: it may have started over.
    fn resync(&mut self) {
        self.at = self.hello;
    }

    fn is_new(&self, seq: u64) -> bool {
        self.at.is_some_and(|at| seq > at)
    }
}

/// [`remote_notice`], when the session was this Hub's as the remote gave the notice (its
/// `data.owner`); `None` when it was the remote's own or another Hub's, which pushes it.
async fn own_notice(
    launches: &Launches,
    event: &RemoteEvent,
) -> Result<Option<RemoteNotice>, String> {
    let notice = remote_notice(event)?;
    let Some(owner) = event.data["owner"].as_str() else {
        return Ok(None);
    };
    let own = launches.owns(&notice.machine, &notice.session, owner).await;
    Ok(own.then_some(notice))
}

/// A remote's `session.notice`, checked (DESIGN-34 I1): `data.kind` one of the three, and
/// `session` a string; a missing or other `data.title` is `""`. Otherwise the line for the log,
/// which names the machine and the kind only: the title is the remote's text.
fn remote_notice(event: &RemoteEvent) -> Result<RemoteNotice, String> {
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
    Ok(RemoteNotice {
        machine: event.machine.clone(),
        session: session.clone(),
        kind,
        title: title.to_string(),
    })
}
