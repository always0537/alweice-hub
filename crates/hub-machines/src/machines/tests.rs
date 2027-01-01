use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::http::StatusCode;
use base64::Engine;
use hub_base::API_VERSION;
use hub_base::Db;
use hub_base::clock::ManualClock;
use hub_base::log::Log;
use hub_base::testing::START;
use hub_ssh::{Output, Pinned, RemoteCmd, Ssh, SshError, Target};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};

use super::remote::{Answer, Forward, Remote, http_client};
use super::rules::{self, RemoteStatus};
use super::*;
use crate::push::Push;
use crate::push::updates::told_by;
use crate::testing::remote::FakeRemote as FakeHub;
use crate::testing::rig::route_to;

#[test]
fn parse_hub_reads_the_features_when_there_are_any() {
    let parse = |v: Value| parse_hub(v.to_string().as_bytes());
    assert_eq!(
        parse(json!({"api": 1, "version": "0.9.0", "features": ["files", "later"]})),
        Some((
            1,
            "0.9.0".to_string(),
            vec!["files".to_string(), "later".to_string()]
        ))
    );
    assert_eq!(
        parse(json!({"api": 1, "version": "0.8.0"})),
        Some((1, "0.8.0".to_string(), Vec::new()))
    );
    assert_eq!(
        parse(json!({"api": 1, "version": "0.8.0", "features": "files"})),
        Some((1, "0.8.0".to_string(), Vec::new()))
    );
    assert_eq!(
        parse(json!({"api": 1, "version": "0.8.0", "features": [1, "files", null]})),
        Some((1, "0.8.0".to_string(), vec!["files".to_string()]))
    );
    assert_eq!(
        parse(json!({"version": "0.8.0", "features": ["files"]})),
        None
    );
}

#[test]
fn only_a_running_update_forgotten_with_the_connection_is_lost() {
    let mut entry = Entry::new(row("m1", 0));
    entry.update = Some(UpdateResult::failed("boom"));
    entry.go_offline(Reason::Disconnected);
    assert_eq!(entry.update, Some(UpdateResult::failed("boom")));
    assert!(!entry.update_lost);
    entry.update = Some(UpdateResult::INSTALLING);
    entry.go_offline(Reason::Disconnected);
    assert_eq!(entry.update, None);
    assert!(entry.update_lost);
}

#[test]
fn warnings_follow_linger_and_the_session_binding() {
    assert_eq!(
        rules::warnings(Some(false), false, "wc"),
        vec![json!({"kind": "linger", "user": "wc"})]
    );
    assert_eq!(
        rules::warnings(Some(true), true, "wc"),
        vec![json!({"kind": "session_bound"})]
    );
    assert_eq!(rules::warnings(None, false, "wc"), Vec::<Value>::new());
    assert_eq!(
        rules::warnings(Some(true), false, "wc"),
        Vec::<Value>::new()
    );
    assert_eq!(
        rules::warnings(Some(false), true, "wc"),
        vec![
            json!({"kind": "linger", "user": "wc"}),
            json!({"kind": "session_bound"})
        ]
    );
}

#[test]
fn status_fields_missing_or_null_are_not_known() {
    let full = r#"{"version":"0.8.0","api":1,"running":true,"pid":1234,"runningVersion":"0.8.0",
        "port":7800,"autostart":true,"linger":false,"webInstalled":false,"hubId":"01JF",
        "boundToSession":true}"#;
    assert_eq!(
        rules::parse_status(full),
        Some(RemoteStatus {
            port: Some(7800),
            hub_id: Some("01JF".into()),
            bound_to_session: true,
            linger: Some(false),
        })
    );
    let stopped = r#"{"port":7800,"linger":null,"hubId":null,"boundToSession":false}"#;
    assert_eq!(
        rules::parse_status(stopped),
        Some(RemoteStatus {
            port: Some(7800),
            hub_id: None,
            bound_to_session: false,
            linger: None,
        })
    );
    let old = rules::parse_status(r#"{"port":7800}"#).unwrap();
    assert_eq!(
        (old.hub_id, old.bound_to_session, old.linger),
        (None, false, None)
    );
    assert!(rules::warnings(old.linger, old.bound_to_session, "wc").is_empty());
    assert_eq!(rules::parse_status("not json"), None);
    assert_eq!(rules::parse_status("[]"), None);
}

fn remote_error(code: i32, stderr: &str) -> SshError {
    SshError::Remote {
        code,
        stdout_tail: String::new(),
        stderr_tail: stderr.into(),
    }
}

#[test]
fn ssh_errors_give_reasons_and_actions() {
    let cases = [
        (SshError::Unreachable, Reason::Unreachable),
        (SshError::InvalidTarget, Reason::Unreachable),
        (SshError::ForwardFailed, Reason::Unreachable),
        (SshError::Timeout, Reason::Timeout),
        (SshError::AuthFailed, Reason::AuthFailed),
        (SshError::HostKeyChanged, Reason::HostKeyChanged),
        (SshError::HostKeyUnknown, Reason::HostKeyUnknown),
        (SshError::SshMissing, Reason::SshMissing),
        (SshError::Io("known_hosts".into()), Reason::StartFailed),
        (remote_error(127, "sh: not found"), Reason::HubMissing),
        (
            remote_error(
                1,
                "+ CategoryInfo : ObjectNotFound, CommandNotFoundException",
            ),
            Reason::HubMissing,
        ),
        (remote_error(1, "boom"), Reason::StartFailed),
        (remote_error(0, ""), Reason::StartFailed),
    ];
    for (e, reason) in cases {
        assert_eq!(rules::reason_of(&e), reason, "{e:?}");
    }
    assert_eq!(
        rules::ended_reason(&SshError::Timeout),
        Reason::Disconnected
    );
    assert_eq!(
        rules::ended_reason(&remote_error(0, "")),
        Reason::Disconnected
    );
    assert_eq!(
        rules::ended_reason(&remote_error(127, "")),
        Reason::HubMissing
    );
    assert_eq!(
        rules::ended_reason(&remote_error(1, "CommandNotFoundException")),
        Reason::HubMissing
    );

    assert_eq!(rules::actions(Some(Reason::AuthFailed)), ["password"]);
    assert_eq!(
        rules::actions(Some(Reason::HostKeyChanged)),
        ["accept_host_key"]
    );
    assert_eq!(rules::actions(Some(Reason::HubMissing)), ["redeploy"]);
    for reason in [
        Reason::Unreachable,
        Reason::Timeout,
        Reason::HostKeyUnknown,
        Reason::StartFailed,
        Reason::SshMissing,
        Reason::Disconnected,
    ] {
        assert!(rules::actions(Some(reason)).is_empty(), "{reason:?}");
    }
    assert!(rules::actions(None).is_empty());
}

#[test]
fn reasons_and_states_are_snake_case() {
    assert_eq!(json!(Reason::AuthFailed), json!("auth_failed"));
    assert_eq!(json!(Reason::HostKeyChanged), json!("host_key_changed"));
    assert_eq!(json!(MachineState::Connecting), json!("connecting"));
}

#[test]
fn compatible_only_with_the_same_api() {
    assert!(rules::compatible(API_VERSION));
    assert!(!rules::compatible(API_VERSION + 1));
}

#[test]
fn route_debug_hides_the_token() {
    let route = Route::Up {
        base: "http://127.0.0.1:1".into(),
        host: "127.0.0.1:2".into(),
        token: "secret-token".into(),
    };
    assert!(!format!("{route:?}").contains("secret-token"));
}

pub(crate) enum Call {
    Exec {
        cmd: String,
        reply: oneshot::Sender<Result<Output, SshError>>,
    },
    Forward {
        port: u16,
        cmd: String,
        reply: oneshot::Sender<Result<Box<dyn Forward>, SshError>>,
    },
    Get {
        port: u16,
        host: String,
        path: String,
        token: Option<String>,
        reply: oneshot::Sender<Result<Answer, String>>,
    },
    Post {
        port: u16,
        host: String,
        path: String,
        token: Option<String>,
        reply: oneshot::Sender<Result<Answer, String>>,
    },
    User {
        reply: oneshot::Sender<Option<String>>,
    },
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Call::Exec { cmd, .. } => write!(f, "Exec({cmd})"),
            Call::Forward { port, .. } => write!(f, "Forward({port})"),
            Call::Get { path, .. } => write!(f, "Get({path})"),
            Call::Post { path, .. } => write!(f, "Post({path})"),
            Call::User { .. } => f.write_str("User"),
        }
    }
}

struct FakeRemote {
    calls: mpsc::UnboundedSender<Call>,
}

async fn ask<T>(
    calls: &mpsc::UnboundedSender<Call>,
    call: impl FnOnce(oneshot::Sender<T>) -> Call,
) -> T {
    let (tx, rx) = oneshot::channel();
    calls.send(call(tx)).expect("the test is listening");
    match rx.await {
        Ok(answer) => answer,
        Err(_) => std::future::pending().await,
    }
}

#[async_trait::async_trait]
impl Remote for FakeRemote {
    async fn exec(&self, _p: &Pinned, cmd: &RemoteCmd) -> Result<Output, SshError> {
        let cmd = cmd.to_ssh_arg();
        ask(&self.calls, |reply| Call::Exec { cmd, reply }).await
    }

    async fn forward(
        &self,
        _p: &Pinned,
        remote_port: u16,
        cmd: &RemoteCmd,
    ) -> Result<Box<dyn Forward>, SshError> {
        let cmd = cmd.to_ssh_arg();
        ask(&self.calls, |reply| Call::Forward {
            port: remote_port,
            cmd,
            reply,
        })
        .await
    }

    async fn get(
        &self,
        local_port: u16,
        host: &str,
        path: &str,
        token: Option<&str>,
        _timeout: Duration,
    ) -> Result<Answer, String> {
        let (host, path, token) = (
            host.to_string(),
            path.to_string(),
            token.map(str::to_string),
        );
        ask(&self.calls, |reply| Call::Get {
            port: local_port,
            host,
            path,
            token,
            reply,
        })
        .await
    }

    async fn post(
        &self,
        local_port: u16,
        host: &str,
        path: &str,
        token: Option<&str>,
        _timeout: Duration,
    ) -> Result<Answer, String> {
        let (host, path, token) = (
            host.to_string(),
            path.to_string(),
            token.map(str::to_string),
        );
        ask(&self.calls, |reply| Call::Post {
            port: local_port,
            host,
            path,
            token,
            reply,
        })
        .await
    }

    async fn login_user(&self, _t: &Target) -> Option<String> {
        ask(&self.calls, |reply| Call::User { reply }).await
    }
}

pub(crate) struct ScriptRun {
    pub(crate) script: String,
    pub(crate) reply: oneshot::Sender<Result<(), String>>,
}

struct FakeScripts {
    runs: mpsc::UnboundedSender<ScriptRun>,
}

#[async_trait::async_trait]
impl ScriptRunner for FakeScripts {
    async fn run(&self, script: &str) -> Result<(), String> {
        let (reply, answer) = oneshot::channel();
        let script = script.to_string();
        let run = ScriptRun { script, reply };
        assert!(self.runs.send(run).is_ok(), "the test is listening");
        answer.await.expect("the test answers")
    }
}

struct FakeForward {
    port: u16,
    end: Option<oneshot::Receiver<SshError>>,
    closed: watch::Sender<bool>,
}

#[async_trait::async_trait]
impl Forward for FakeForward {
    fn local_port(&self) -> u16 {
        self.port
    }

    async fn closed(&mut self) -> SshError {
        match self.end.take() {
            Some(end) => match end.await {
                Ok(e) => e,
                Err(_) => std::future::pending().await,
            },
            None => std::future::pending().await,
        }
    }

    async fn close(self: Box<Self>) {
        self.closed.send_replace(true);
    }
}

pub(crate) struct ForwardControl {
    pub(crate) end: oneshot::Sender<SshError>,
    pub(crate) closed: watch::Receiver<bool>,
}

impl ForwardControl {
    pub(crate) fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    pub(crate) async fn wait_closed(&mut self) {
        tokio::time::timeout(Duration::from_secs(5), self.closed.wait_for(|c| *c))
            .await
            .expect("the forward was closed")
            .unwrap();
    }
}

pub(crate) fn fake_forward(port: u16) -> (Box<dyn Forward>, ForwardControl) {
    let (end_tx, end_rx) = oneshot::channel();
    let (closed_tx, closed_rx) = watch::channel(false);
    (
        Box::new(FakeForward {
            port,
            end: Some(end_rx),
            closed: closed_tx,
        }),
        ForwardControl {
            end: end_tx,
            closed: closed_rx,
        },
    )
}

pub(crate) fn ok(stdout: &str) -> Result<Output, SshError> {
    Ok(Output {
        code: 0,
        stdout: stdout.into(),
        stderr: String::new(),
    })
}

pub(crate) fn status_json(hub_id: Option<&str>, linger: Value, bound: bool) -> String {
    json!({"version": "0.8.0", "api": API_VERSION, "running": hub_id.is_some(), "port": 7800,
           "linger": linger, "hubId": hub_id, "boundToSession": bound})
    .to_string()
}

pub(crate) fn hub_json(api: u32) -> Answer {
    (
        200,
        Bytes::from(json!({"api": api, "version": "0.8.0", "pid": 1}).to_string()),
    )
}

pub(crate) struct Harness {
    pub(crate) machines: Machines,
    pub(crate) calls: mpsc::UnboundedReceiver<Call>,
    pub(crate) scripts: mpsc::UnboundedReceiver<ScriptRun>,
    pub(crate) events: Arc<Mutex<Vec<(String, Value)>>>,
    pub(crate) db: Db,
    pub(crate) dir: Arc<tempfile::TempDir>,
    pub(crate) push: Arc<Push>,
    told: Arc<Mutex<Vec<(MachineId, UpdateResult)>>>,
}

pub(crate) fn row(id: &str, created_at: i64) -> MachineRow {
    MachineRow {
        id: id.into(),
        name: format!("box-{id}"),
        target: "wc@box.example".into(),
        host_key_alias: format!("alweice-{id}"),
        remote_hub_id: Some(format!("hub-{id}")),
        dedupe_key: format!("hub-{id}"),
        os: "linux".into(),
        created_at,
        trusted_build: None,
    }
}

pub(crate) fn harness(rows: Vec<MachineRow>) -> Harness {
    harness_of(rows, false, None)
}

fn harness_with_release(rows: Vec<MachineRow>, release: Release) -> Harness {
    harness_of(rows, false, Some(Arc::new(OneRelease(release))))
}

struct OneRelease(Release);

impl Updater for OneRelease {
    fn latest(&self) -> Option<String> {
        None
    }

    fn check(&self) {}

    fn is_newer(&self, _: &str, _: &str) -> bool {
        false
    }

    fn prepare(
        &self,
        _: crate::self_update::AskedBy,
    ) -> Result<(), crate::self_update::StartFailure> {
        unreachable!()
    }

    fn install(
        &self,
        _: &str,
        _: crate::self_update::AskedBy,
    ) -> Result<(), crate::self_update::StartFailure> {
        unreachable!()
    }

    fn discard(&self) {}

    fn installing(&self) -> bool {
        false
    }

    fn result(&self) -> Option<crate::self_update::Progress> {
        None
    }

    fn clear(&self) {}

    fn release(&self, version: &str) -> Release {
        assert_eq!(version, "0.8.0");
        self.0.clone()
    }
}

pub(crate) fn harness_with_data_links(rows: Vec<MachineRow>) -> Harness {
    harness_of(rows, true, None)
}

fn harness_of(
    rows: Vec<MachineRow>,
    data_links: bool,
    releases: Option<Arc<dyn Updater>>,
) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let conn = crate::store::open(dir.path()).unwrap();
    for r in &rows {
        conn.execute(
            "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id, dedupe_key, os,
                                   created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                r.id,
                r.name,
                r.target,
                r.host_key_alias,
                r.remote_hub_id,
                r.dedupe_key,
                r.os,
                r.created_at
            ],
        )
        .unwrap();
    }
    harness_on(
        Arc::new(dir),
        Db::new(conn),
        rows,
        Vec::new(),
        data_links,
        releases,
    )
}

fn harness_on(
    dir: Arc<tempfile::TempDir>,
    db: Db,
    rows: Vec<MachineRow>,
    followed: Vec<MachineId>,
    data_links: bool,
    releases: Option<Arc<dyn Updater>>,
) -> Harness {
    let (calls_tx, calls) = mpsc::unbounded_channel();
    let (runs_tx, scripts) = mpsc::unbounded_channel();
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    let clock = Arc::new(ManualClock::new(START));
    let push = Arc::new(Push::new(db.clone(), Log::new(dir.path()), clock.clone()));
    let told: Arc<Mutex<Vec<_>>> = Arc::default();
    let (kept, push_it) = (told.clone(), told_by(push.clone()));
    let machines = Machines::new(
        rows,
        Setup {
            remote: Arc::new(FakeRemote { calls: calls_tx }),
            ssh: Ssh::new(dir.path().to_path_buf(), dir.path().join("askpass")),
            http: http_client(),
            db: db.clone(),
            log: Log::new(dir.path()),
            clock,
            followed,
            update_ended: Arc::new(move |machine, result| {
                kept.lock()
                    .unwrap()
                    .push((machine.id.clone(), result.clone()));
                push_it(machine, result);
            }),
            publish: Arc::new(move |kind: &str, data: Value| {
                seen.lock().unwrap().push((kind.to_string(), data));
            }),
            start_wait: START_WAIT,
            data_links,
            releases,
            connect_scripts: HashMap::new(),
            script_runner: Arc::new(FakeScripts { runs: runs_tx }),
        },
    );
    Harness {
        machines,
        calls,
        scripts,
        events,
        db,
        dir,
        push,
        told,
    }
}

impl Harness {
    pub(crate) async fn next(&mut self) -> Call {
        tokio::time::timeout(Duration::from_secs(60), self.calls.recv())
            .await
            .expect("a call to the remote")
            .expect("the machines are there")
    }

    pub(crate) async fn up_to_forward(&mut self, local_port: u16) -> ForwardControl {
        match self.next().await {
            Call::Exec { cmd, reply } => {
                assert!(cmd.contains("status --json"), "{cmd}");
                reply
                    .send(ok(&status_json(None, Value::Null, false)))
                    .unwrap();
            }
            other => panic!("expected the first status, got {other:?}"),
        }
        match self.next().await {
            Call::Forward { port, cmd, reply } => {
                assert_eq!(port, 7800);
                assert!(
                    cmd.contains("start >/dev/null 2>&1; cat >/dev/null"),
                    "{cmd}"
                );
                let (forward, control) = fake_forward(local_port);
                let _ = reply.send(Ok(forward));
                control
            }
            other => panic!("expected the forward, got {other:?}"),
        }
    }

    pub(crate) async fn after_forward(&mut self, status: &str, token: &str, api: u32) {
        self.after_forward_as(status, token, hub_json(api)).await;
    }

    pub(crate) async fn after_forward_as(&mut self, status: &str, token: &str, hub: Answer) {
        match self.next().await {
            Call::Get {
                path,
                token: t,
                reply,
                ..
            } => {
                assert_eq!(path, "/api/auth/state");
                assert_eq!(t, None);
                reply.send(Ok((200, Bytes::from("{}")))).unwrap();
            }
            other => panic!("expected auth/state, got {other:?}"),
        }
        self.answer_exec("status --json", ok(status)).await;
        self.answer_exec(".alweice-hub/token", ok(&format!("{token}\n")))
            .await;
        match self.next().await {
            Call::Get {
                path,
                host,
                token: t,
                reply,
                ..
            } => {
                assert_eq!(path, "/api/hub");
                assert_eq!(host, "127.0.0.1:7800");
                assert_eq!(t.as_deref(), Some(token));
                reply.send(Ok(hub)).unwrap();
            }
            other => panic!("expected /api/hub, got {other:?}"),
        }
    }

    pub(crate) async fn answer_exec(&mut self, want: &str, answer: Result<Output, SshError>) {
        match self.next().await {
            Call::Exec { cmd, reply } => {
                assert!(cmd.contains(want), "{cmd} lacks {want}");
                reply.send(answer).unwrap();
            }
            other => panic!("expected exec {want}, got {other:?}"),
        }
    }

    pub(crate) async fn connected(&mut self, id: &str, hub_id: &str) -> ForwardControl {
        let machines = self.machines.clone();
        let id_owned = id.to_string();
        let task = tokio::spawn(async move { machines.connect(&id_owned).await });
        let control = self.up_to_forward(4100).await;
        self.after_forward(
            &status_json(Some(hub_id), json!(true), false),
            "tok-1",
            API_VERSION,
        )
        .await;
        task.await.unwrap();
        assert_eq!(self.view(id).state, MachineState::Connected);
        control
    }

    pub(crate) async fn connect_to(&self, id: &str, hub: &FakeHub) {
        let route = route_to(hub.port, &hub.token);
        self.machines.connect_for_test(row(id, 1), route).await;
    }

    pub(crate) fn view(&self, id: &str) -> MachineView {
        self.machines
            .list()
            .into_iter()
            .find(|v| v.id == id)
            .expect("on the list")
    }

    pub(crate) fn states(&self) -> Vec<(String, Option<String>)> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .map(|(kind, data)| {
                assert_eq!(kind, "machine.state");
                (
                    data["state"].as_str().unwrap().to_string(),
                    data["reason"].as_str().map(str::to_string),
                )
            })
            .collect()
    }

    pub(crate) async fn data_forward(&mut self, local_port: u16) -> ForwardControl {
        match self.next().await {
            Call::Forward { port, cmd, reply } => {
                assert_eq!(port, 7800);
                assert_eq!(cmd, RemoteKind::Linux.data_hold().to_ssh_arg());
                let (forward, control) = fake_forward(local_port);
                let _ = reply.send(Ok(forward));
                control
            }
            other => panic!("expected the data link, got {other:?}"),
        }
    }

    pub(crate) async fn connected_with_data(
        &mut self,
        id: &str,
        hub_id: &str,
    ) -> (ForwardControl, ForwardControl) {
        let machines = self.machines.clone();
        let id_owned = id.to_string();
        let task = tokio::spawn(async move { machines.connect(&id_owned).await });
        let control = self.up_to_forward(4100).await;
        self.after_forward(
            &status_json(Some(hub_id), json!(true), false),
            "tok-1",
            API_VERSION,
        )
        .await;
        let data = self.data_forward(5100).await;
        task.await.unwrap();
        assert_eq!(self.view(id).state, MachineState::Connected);
        (control, data)
    }

    pub(crate) fn log_text(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("logs").join("core.log")).unwrap_or_default()
    }

    pub(crate) fn no_more_calls(&mut self) {
        assert!(
            self.calls.try_recv().is_err(),
            "the remote was called again"
        );
    }

    async fn db_row(&self, id: &str) -> (Option<String>, String) {
        let id = id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    "SELECT remote_hub_id, dedupe_key FROM machines WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
            })
            .await
            .unwrap()
    }
}

pub(crate) fn state(s: &str, reason: Option<&str>) -> (String, Option<String>) {
    (s.to_string(), reason.map(str::to_string))
}

#[tokio::test(start_paused = true)]
async fn connect_goes_connecting_then_connected() {
    let mut h = harness(vec![row("m1", 1)]);
    assert_eq!(
        serde_json::to_value(h.view("m1")).unwrap(),
        json!({"id": "m1", "name": "box-m1", "target": "wc@box.example", "os": "linux",
               "state": "offline", "reason": null, "actions": [], "warnings": [],
               "compatible": true, "remoteVersion": null, "remoteApi": null, "features": [],
               "script": null})
    );
    h.connected("m1", "hub-m1").await;
    assert_eq!(
        h.states(),
        vec![state("connecting", None), state("connected", None)]
    );
    let events = h.events.lock().unwrap().clone();
    assert_eq!(
        events[1].1,
        json!({"id": "m1", "state": "connected", "reason": null, "actions": [], "warnings": [],
               "compatible": true, "remoteVersion": "0.8.0", "remoteApi": API_VERSION,
               "features": [], "script": null})
    );
    assert_eq!(
        h.machines.route(&"m1".to_string()),
        Route::Up {
            base: "http://127.0.0.1:4100".into(),
            host: "127.0.0.1:7800".into(),
            token: "tok-1".into(),
        }
    );
    let view = h.view("m1");
    assert_eq!(
        (
            view.remote_version.as_deref(),
            view.remote_api,
            view.compatible
        ),
        (Some("0.8.0"), Some(API_VERSION), true)
    );
    assert_eq!(
        h.db_row("m1").await,
        (Some("hub-m1".into()), "hub-m1".into())
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn the_remote_core_is_awaited_through_the_forward() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let _forward = h.up_to_forward(4100).await;
    let started = tokio::time::Instant::now();
    for answer in [Err("refused".to_string()), Ok((503, Bytes::new()))] {
        match h.next().await {
            Call::Get {
                path,
                port,
                host,
                reply,
                ..
            } => {
                assert_eq!(
                    (path.as_str(), port, host.as_str()),
                    ("/api/auth/state", 4100, "127.0.0.1:7800")
                );
                reply.send(answer).unwrap();
            }
            other => panic!("{other:?}"),
        }
    }
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "t",
        API_VERSION,
    )
    .await;
    task.await.unwrap();
    assert_eq!(started.elapsed(), Duration::from_millis(1000));
    assert_eq!(h.view("m1").state, MachineState::Connected);
}

#[tokio::test(start_paused = true)]
async fn a_remote_core_that_does_not_start_is_start_failed() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let mut forward = h.up_to_forward(4100).await;
    let started = tokio::time::Instant::now();
    loop {
        tokio::select! {
            call = h.calls.recv() => match call.unwrap() {
                Call::Get { path, reply, .. } => {
                    assert_eq!(path, "/api/auth/state");
                    reply.send(Err("refused".into())).unwrap();
                }
                other => panic!("{other:?}"),
            },
            _ = forward.closed.wait_for(|c| *c) => break,
        }
    }
    task.await.unwrap();
    assert!(started.elapsed() >= START_WAIT);
    assert!(started.elapsed() < START_WAIT + Duration::from_secs(1));
    let view = h.view("m1");
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::StartFailed))
    );
}

#[tokio::test(start_paused = true)]
async fn a_missing_remote_hub_is_hub_missing() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    h.answer_exec("status --json", Err(remote_error(127, "not found")))
        .await;
    task.await.unwrap();
    let view = h.view("m1");
    assert_eq!(
        (view.state, view.reason, view.actions),
        (
            MachineState::Offline,
            Some(Reason::HubMissing),
            vec!["redeploy".to_string()]
        )
    );
    assert_eq!(
        h.states(),
        vec![
            state("connecting", None),
            state("offline", Some("hub_missing"))
        ]
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn a_connect_nobody_waits_for_any_more_still_ends() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&m1()).await });
    let Call::Exec { reply, .. } = h.next().await else {
        panic!("expected the first status");
    };
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(h.view("m1").state, MachineState::Connecting);
    let _ = reply.send(Err(remote_error(127, "not found")));
    let ended = async {
        while h.view("m1").state == MachineState::Connecting {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), ended)
        .await
        .expect("the machine stays in connecting");
    assert_eq!(h.view("m1").reason, Some(Reason::HubMissing));
}

#[tokio::test(start_paused = true)]
async fn a_failed_forward_gives_its_reason() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    h.answer_exec("status --json", ok(&status_json(None, Value::Null, false)))
        .await;
    match h.next().await {
        Call::Forward { reply, .. } => {
            let _ = reply.send(Err(SshError::AuthFailed));
        }
        other => panic!("{other:?}"),
    }
    task.await.unwrap();
    let view = h.view("m1");
    assert_eq!(
        (view.reason, view.actions),
        (Some(Reason::AuthFailed), vec!["password".to_string()])
    );
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_token_closes_the_forward() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let forward = h.up_to_forward(4100).await;
    match h.next().await {
        Call::Get { reply, .. } => reply.send(Ok((200, Bytes::new()))).unwrap(),
        other => panic!("{other:?}"),
    }
    h.answer_exec(
        "status --json",
        ok(&status_json(Some("h"), json!(true), false)),
    )
    .await;
    h.answer_exec(".alweice-hub/token", Err(remote_error(1, "No such file")))
        .await;
    task.await.unwrap();
    assert!(forward.is_closed());
    assert_eq!(h.view("m1").reason, Some(Reason::StartFailed));
}

#[tokio::test(start_paused = true)]
async fn warnings_name_the_ssh_login() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let _forward = h.up_to_forward(4100).await;
    match h.next().await {
        Call::Get { reply, .. } => reply.send(Ok((200, Bytes::new()))).unwrap(),
        other => panic!("{other:?}"),
    }
    h.answer_exec(
        "status --json",
        ok(&status_json(Some("hub-m1"), json!(false), true)),
    )
    .await;
    h.answer_exec(".alweice-hub/token", ok("t")).await;
    match h.next().await {
        Call::Get { reply, .. } => reply.send(Ok(hub_json(API_VERSION))).unwrap(),
        other => panic!("{other:?}"),
    }
    match h.next().await {
        Call::User { reply } => reply.send(Some("wc".into())).unwrap(),
        other => panic!("{other:?}"),
    }
    task.await.unwrap();
    assert_eq!(
        h.view("m1").warnings,
        vec![
            json!({"kind": "linger", "user": "wc"}),
            json!({"kind": "session_bound"})
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn another_api_is_connected_but_incompatible() {
    for api in [API_VERSION - 1, API_VERSION + 1] {
        let mut h = harness(vec![row("m1", 1)]);
        let machines = h.machines.clone();
        let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
        let forward = h.up_to_forward(4100).await;
        h.after_forward(&status_json(Some("hub-m1"), json!(true), false), "t", api)
            .await;
        task.await.unwrap();
        let view = h.view("m1");
        assert_eq!(
            (view.state, view.compatible, view.remote_api),
            (MachineState::Connected, false, Some(api))
        );
        assert_eq!(h.machines.route(&"m1".to_string()), Route::Incompatible);
        assert!(!forward.is_closed());
    }
}

#[tokio::test(start_paused = true)]
async fn disconnect_while_connecting_abandons_the_attempt() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let mut forward = h.up_to_forward(4100).await;
    let pending = match h.next().await {
        Call::Get { reply, .. } => reply,
        other => panic!("{other:?}"),
    };
    h.machines
        .disconnect(&"m1".to_string(), Reason::Disconnected)
        .await;
    assert_eq!(h.view("m1").reason, Some(Reason::Disconnected));
    pending.send(Ok((200, Bytes::new()))).unwrap();
    task.await.unwrap();
    forward.wait_closed().await;
    let view = h.view("m1");
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::Disconnected))
    );
    assert_eq!(h.machines.route(&"m1".to_string()), Route::Offline);
    assert_eq!(
        h.states(),
        vec![
            state("connecting", None),
            state("offline", Some("disconnected"))
        ]
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn disconnect_while_the_forward_opens_closes_it_when_it_is_there() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    h.answer_exec("status --json", ok(&status_json(None, Value::Null, false)))
        .await;
    let reply = match h.next().await {
        Call::Forward { reply, .. } => reply,
        other => panic!("{other:?}"),
    };
    h.machines
        .disconnect(&"m1".to_string(), Reason::HubMissing)
        .await;
    let (forward, mut control) = fake_forward(4100);
    let _ = reply.send(Ok(forward));
    task.await.unwrap();
    control.wait_closed().await;
    assert_eq!(h.view("m1").reason, Some(Reason::HubMissing));
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn remove_while_connecting_abandons_the_attempt() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let mut forward = h.up_to_forward(4100).await;
    let pending = match h.next().await {
        Call::Get { reply, .. } => reply,
        other => panic!("{other:?}"),
    };
    h.machines.remove(&"m1".to_string());
    pending.send(Ok((200, Bytes::new()))).unwrap();
    task.await.unwrap();
    forward.wait_closed().await;
    assert!(h.machines.list().is_empty());
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn connect_while_connecting_returns_at_once() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let first = match h.next().await {
        Call::Exec { reply, .. } => reply,
        other => panic!("{other:?}"),
    };
    h.machines.connect(&"m1".to_string()).await;
    h.no_more_calls();
    first
        .send(ok(&status_json(None, Value::Null, false)))
        .unwrap();
    let (forward, _control) = fake_forward(4100);
    match h.next().await {
        Call::Forward { reply, .. } => {
            let _ = reply.send(Ok(forward));
        }
        other => panic!("{other:?}"),
    }
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "t",
        API_VERSION,
    )
    .await;
    task.await.unwrap();
    h.machines.connect(&"m1".to_string()).await;
    h.no_more_calls();
    assert_eq!(
        h.states(),
        vec![state("connecting", None), state("connected", None)]
    );
}

#[tokio::test(start_paused = true)]
async fn the_first_try_is_over_once_it_connected_or_failed() {
    let mut h = harness(vec![row("m1", 1)]);
    let m1 = "m1".to_string();
    h.machines.first_try_over(&m1).await;
    h.machines.connect_all();
    let machines = h.machines.clone();
    let over = tokio::spawn(async move { machines.first_try_over(&m1).await });
    let Call::Exec { reply, .. } = h.next().await else {
        panic!("expected the first status");
    };
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!over.is_finished());
    reply.send(Err(SshError::Timeout)).unwrap();
    over.await.unwrap();
    assert_eq!(h.view("m1").state, MachineState::Offline);
}

#[tokio::test(start_paused = true)]
async fn connect_of_an_unknown_machine_does_nothing() {
    let mut h = harness(vec![]);
    h.machines.connect(&"nope".to_string()).await;
    h.machines
        .disconnect(&"nope".to_string(), Reason::Disconnected)
        .await;
    assert!(!h.machines.refresh_token(&"nope".to_string()).await);
    assert_eq!(h.machines.route(&"nope".to_string()), Route::Offline);
    h.no_more_calls();
    assert!(h.states().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_forward_that_ends_takes_the_machine_offline_for_good() {
    let mut h = harness(vec![row("m1", 1)]);
    let forward = h.connected("m1", "hub-m1").await;
    forward.end.send(SshError::Timeout).unwrap();
    while h.view("m1").state == MachineState::Connected {
        tokio::task::yield_now().await;
    }
    assert_eq!(h.view("m1").reason, Some(Reason::Disconnected));
    assert_eq!(h.machines.route(&"m1".to_string()), Route::Offline);
    tokio::time::sleep(Duration::from_secs(3600)).await;
    h.no_more_calls();
    assert_eq!(
        h.states(),
        vec![
            state("connecting", None),
            state("connected", None),
            state("offline", Some("disconnected"))
        ]
    );
    h.connected("m1", "hub-m1").await;
}

#[tokio::test(start_paused = true)]
async fn a_forward_whose_remote_command_is_gone_is_hub_missing() {
    let mut h = harness(vec![row("m1", 1)]);
    let forward = h.connected("m1", "hub-m1").await;
    forward.end.send(remote_error(127, "")).unwrap();
    while h.view("m1").state == MachineState::Connected {
        tokio::task::yield_now().await;
    }
    assert_eq!(h.view("m1").reason, Some(Reason::HubMissing));
}

#[tokio::test(start_paused = true)]
async fn disconnect_remove_and_rename_when_connected() {
    let mut h = harness(vec![row("m1", 1), row("m2", 2)]);
    let forward = h.connected("m1", "hub-m1").await;
    h.machines
        .disconnect(&"m1".to_string(), Reason::HubMissing)
        .await;
    assert!(forward.is_closed());
    let view = h.view("m1");
    assert_eq!(
        (view.state, view.reason, view.actions),
        (
            MachineState::Offline,
            Some(Reason::HubMissing),
            vec!["redeploy".to_string()]
        )
    );
    assert_eq!(view.remote_version.as_deref(), Some("0.8.0"));

    let mut forward = h.connected("m2", "hub-m2").await;
    h.machines.rename(&"m2".to_string(), "x");
    let view = h.view("m2");
    assert_eq!(
        (view.name.as_str(), view.state),
        ("x", MachineState::Connected)
    );
    h.no_more_calls();
    let events = h.states().len();
    h.machines.remove(&"m2".to_string());
    forward.wait_closed().await;
    assert_eq!(
        h.machines
            .list()
            .into_iter()
            .map(|v| v.id)
            .collect::<Vec<_>>(),
        ["m1"]
    );
    assert_eq!(h.states().len(), events);
}

#[tokio::test(start_paused = true)]
async fn list_is_oldest_first() {
    let h = harness(vec![row("b", 20), row("a", 30), row("c", 10)]);
    h.machines.insert(row("d", 5));
    let ids: Vec<String> = h.machines.list().into_iter().map(|v| v.id).collect();
    assert_eq!(ids, ["d", "c", "b", "a"]);
}

#[tokio::test(start_paused = true)]
async fn refresh_token_reads_the_file_again() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.connected("m1", "hub-m1").await;
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.refresh_token(&"m1".to_string()).await });
    h.answer_exec(".alweice-hub/token", ok("tok-2\n")).await;
    assert!(task.await.unwrap());
    match h.machines.route(&"m1".to_string()) {
        Route::Up { token, .. } => assert_eq!(token, "tok-2"),
        other => panic!("{other:?}"),
    }
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.refresh_token(&"m1".to_string()).await });
    h.answer_exec(".alweice-hub/token", Err(remote_error(1, "No such file")))
        .await;
    assert!(!task.await.unwrap());
    assert_eq!(h.view("m1").state, MachineState::Connected);
    match h.machines.route(&"m1".to_string()) {
        Route::Up { token, .. } => assert_eq!(token, "tok-2"),
        other => panic!("{other:?}"),
    }
    h.machines
        .disconnect(&"m1".to_string(), Reason::Disconnected)
        .await;
    assert!(!h.machines.refresh_token(&"m1".to_string()).await);
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn a_new_remote_hub_id_is_recorded() {
    let mut h = harness(vec![row("m1", 1)]);
    h.connected("m1", "hub-new").await;
    assert_eq!(
        h.db_row("m1").await,
        (Some("hub-new".into()), "hub-new".into())
    );
}

#[tokio::test(start_paused = true)]
async fn no_remote_hub_id_changes_nothing() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let _forward = h.up_to_forward(4100).await;
    h.after_forward(&status_json(None, json!(true), false), "t", API_VERSION)
        .await;
    task.await.unwrap();
    assert_eq!(h.view("m1").state, MachineState::Connected);
    assert_eq!(
        h.db_row("m1").await,
        (Some("hub-m1".into()), "hub-m1".into())
    );
}

#[tokio::test(start_paused = true)]
async fn a_remote_hub_id_of_another_machine_is_not_recorded() {
    let mut h = harness(vec![row("m1", 1), row("m2", 2)]);
    h.connected("m1", "hub-m2").await;
    assert_eq!(
        h.db_row("m1").await,
        (Some("hub-m1".into()), "hub-m1".into())
    );
    assert_eq!(h.view("m1").state, MachineState::Connected);
}

#[tokio::test(start_paused = true)]
async fn an_opened_link_becomes_a_new_machines_connection() {
    let mut h = harness(vec![]);
    let machines = h.machines.clone();
    let pinned = Pinned {
        target: hub_ssh::parse_target("wc@box.example").unwrap(),
        alias: "alweice-new".into(),
    };
    let task = tokio::spawn(async move { machines.open(&pinned, "linux").await });
    let _forward = h.up_to_forward(4200).await;
    h.after_forward(
        &status_json(Some("hub-new"), json!(true), false),
        "t",
        API_VERSION,
    )
    .await;
    let opened = task.await.unwrap().unwrap();
    assert_eq!(opened.hub_id.as_deref(), Some("hub-new"));
    let mut new = row("new", 1);
    new.remote_hub_id = Some("hub-new".into());
    new.dedupe_key = "hub-new".into();
    h.machines.insert(new);
    assert_eq!(h.view("new").state, MachineState::Offline);
    h.machines.attach(&"new".to_string(), opened).await;
    assert_eq!(h.view("new").state, MachineState::Connected);
    assert_eq!(
        h.machines.route(&"new".to_string()),
        Route::Up {
            base: "http://127.0.0.1:4200".into(),
            host: "127.0.0.1:7800".into(),
            token: "t".into(),
        }
    );
    assert_eq!(h.states(), vec![state("connected", None)]);
}

#[tokio::test(start_paused = true)]
async fn windows_machines_get_powershell() {
    let mut h = harness(vec![MachineRow {
        os: "windows".into(),
        ..row("w", 1)
    }]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"w".to_string()).await });
    match h.next().await {
        Call::Exec { cmd, reply } => {
            assert!(
                cmd.starts_with("powershell -NoProfile -NonInteractive -EncodedCommand "),
                "{cmd}"
            );
            reply.send(Err(SshError::Unreachable)).unwrap();
        }
        other => panic!("{other:?}"),
    }
    task.await.unwrap();
    assert_eq!(h.view("w").reason, Some(Reason::Unreachable));
}

#[tokio::test(start_paused = true)]
async fn shutdown_closes_every_forward() {
    let mut h = harness(vec![row("m1", 1), row("m2", 2)]);
    let a = h.connected("m1", "hub-m1").await;
    let b = h.connected("m2", "hub-m2").await;
    h.machines.shutdown().await;
    assert!(a.is_closed() && b.is_closed());
}

#[test]
fn the_stored_os_chooses_how_the_key_is_put_there() {
    assert_eq!(
        rules::remote_os("linux"),
        hub_ssh::RemoteOs::Linux {
            arch: String::new()
        }
    );
    assert_eq!(
        rules::remote_os("windows"),
        hub_ssh::RemoteOs::Windows {
            build: 0,
            arch: String::new()
        }
    );
}

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn connect_for_test_lists_it_connected_with_the_given_route() {
    let h = harness(vec![]);
    let up = Route::Up {
        base: "http://127.0.0.1:1".into(),
        host: "127.0.0.1:2".into(),
        token: "t1".into(),
    };
    h.machines.connect_for_test(row("m1", 1), up.clone()).await;
    let view = h.machines.get(&"m1".to_string()).unwrap();
    assert_eq!(view.state, MachineState::Connected);
    assert!(view.compatible);
    assert_eq!(h.machines.route(&"m1".to_string()), up);
    let stored: i64 =
        h.db.call(|c| {
            c.query_row("SELECT COUNT(*) FROM machines WHERE id = 'm1'", [], |r| {
                r.get(0)
            })
        })
        .await
        .unwrap();
    assert_eq!(stored, 1);
    let events = h.events.lock().unwrap().clone();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "machine.state");
    assert_eq!(events[0].1["state"], "connected");
    assert_eq!(events[0].1["compatible"], true);

    let id = "m1".to_string();
    assert!(!h.machines.refresh_token(&id).await);
    h.machines.set_token_for_test(&id, "t2");
    assert!(h.machines.refresh_token(&id).await);
    let Route::Up { token, .. } = h.machines.route(&id) else {
        panic!("not up");
    };
    assert_eq!(token, "t2");
    assert!(!h.machines.refresh_token(&id).await);

    h.machines.disconnect(&id, Reason::HubMissing).await;
    assert_eq!(h.machines.route(&id), Route::Offline);
    assert_eq!(
        h.machines.get(&id).unwrap().reason,
        Some(Reason::HubMissing)
    );
}

#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn connect_for_test_can_make_it_incompatible() {
    let h = harness(vec![]);
    h.machines
        .connect_for_test(row("m1", 1), Route::Incompatible)
        .await;
    let view = h.machines.get(&"m1".to_string()).unwrap();
    assert_eq!(view.state, MachineState::Connected);
    assert!(!view.compatible);
    assert_eq!(h.machines.route(&"m1".to_string()), Route::Incompatible);
}

use super::update::{LOST, NO_ANSWER_FOR, POLL_EVERY, QUIET_FOR, READ_FILE_EVERY};
use crate::self_update::{Button, ENDED_WITHOUT_RESULT, UpdateResult, Wait};
use crate::state::tests::state_with;

const UPDATE: &str = "/api/hub/update";

fn answer(status: u16, body: Value) -> Result<Answer, String> {
    Ok((status, Bytes::from(body.to_string())))
}

fn no_answer() -> Result<Answer, String> {
    Err("connection refused".into())
}

fn error_body(code: &str, message: &str) -> Value {
    json!({"error": {"code": code, "message": message}})
}

fn failed(message: &str) -> Value {
    json!({"status": "failed", "step": null, "message": message, "log": null, "kept": null,
           "rollbackFailed": false})
}

fn update_of_m1(mut result: Value) -> Value {
    result["id"] = json!("m1");
    result
}

pub(crate) fn m1() -> MachineId {
    "m1".to_string()
}

impl Harness {
    fn kinds(&self) -> Vec<(String, Value)> {
        self.events.lock().unwrap().clone()
    }

    fn forget_events(&self) {
        self.events.lock().unwrap().clear();
    }

    pub(crate) async fn next_within(&mut self, within: Duration) -> Option<Call> {
        tokio::time::timeout(within, self.calls.recv())
            .await
            .ok()
            .flatten()
    }

    async fn expect_post(&mut self, token: &str) -> oneshot::Sender<Result<Answer, String>> {
        self.expect_post_to(UPDATE, token).await
    }

    async fn expect_post_to(
        &mut self,
        wanted: &str,
        token: &str,
    ) -> oneshot::Sender<Result<Answer, String>> {
        match self.next().await {
            Call::Post {
                port,
                host,
                path,
                token: t,
                reply,
            } => {
                assert_eq!(
                    (port, host.as_str(), path.as_str(), t.as_deref()),
                    (4100, "127.0.0.1:7800", wanted, Some(token))
                );
                reply
            }
            other => panic!("expected the POST, got {other:?}"),
        }
    }

    async fn expect_get(&mut self, token: &str) -> oneshot::Sender<Result<Answer, String>> {
        match self.next().await {
            Call::Get {
                port,
                host,
                path,
                token: t,
                reply,
            } => {
                assert_eq!(
                    (port, host.as_str(), path.as_str(), t.as_deref()),
                    (4100, "127.0.0.1:7800", UPDATE, Some(token))
                );
                reply
            }
            other => panic!("expected GET {UPDATE}, got {other:?}"),
        }
    }

    async fn restarted(self) -> Harness {
        let rows = load(&self.db).await.unwrap();
        let followed = load_followed(&self.db).await.unwrap();
        harness_on(self.dir, self.db, rows, followed, false, None)
    }

    fn told(&self) -> Vec<(MachineId, Value)> {
        let told = self.told.lock().unwrap();
        let told = told.iter();
        told.map(|(id, result)| (id.clone(), json!(result)))
            .collect()
    }

    fn put_update(&self, update: UpdateResult) {
        self.put_update_of("m1", update);
    }

    pub(crate) fn put_update_of(&self, id: &str, update: UpdateResult) {
        let mut table = self.machines.inner.table();
        let entry = table.entries.get_mut(id).unwrap();
        self.machines.inner.emit_update(id, &update);
        entry.update = Some(update);
    }

    pub(crate) async fn expect_update_post(&mut self) {
        let post = self.expect_post("tok-1").await;
        post.send(answer(202, json!({}))).unwrap();
    }

    pub(crate) async fn updating(&mut self) -> ForwardControl {
        let forward = self.connected("m1", "hub-m1").await;
        self.machines.update(&m1()).unwrap();
        self.expect_post("tok-1")
            .await
            .send(answer(202, json!({"status": "running"})))
            .unwrap();
        self.forget_events();
        forward
    }

    pub(crate) async fn poll_finds(&mut self, update: Value) {
        let get = self.expect_get("tok-1").await;
        get.send(answer(200, update)).unwrap();
        self.settle().await;
    }

    pub(crate) async fn waiting(&mut self) -> ForwardControl {
        let forward = self.connected("m1", "hub-m1").await;
        self.can_wait("m1");
        self.machines.update(&m1()).unwrap();
        let preparing = Some(UpdateResult::PREPARING);
        assert_eq!(self.machines.update_of(&m1()), preparing);
        let accepted = answer(202, json!({"status": "running", "phase": "preparing"}));
        let post = self.expect_post("tok-1").await;
        post.send(accepted).unwrap();
        self.poll_finds(json!(a_wait())).await;
        assert_eq!(self.machines.update_of(&m1()), Some(a_wait()));
        self.forget_events();
        forward
    }

    pub(crate) fn can_wait(&self, id: &str) {
        let mut table = self.machines.inner.table();
        let entry = table.entries.get_mut(id).unwrap();
        entry.features = vec!["gentle-update".to_string()];
    }

    pub(crate) async fn read_again(&mut self, token: &str) {
        let status = status_json(Some("hub-m1"), json!(true), false);
        self.after_forward(&status, token, API_VERSION).await;
        self.settle().await;
    }

    pub(crate) async fn settle(&mut self) {
        tokio::time::sleep(Duration::from_millis(1)).await;
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_update_is_asked_for_every_two_seconds_until_it_ends() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.connected("m1", "hub-m1").await;
    h.forget_events();
    h.machines.update(&m1()).unwrap();
    assert!(h.machines.is_updating(&m1()));
    assert_eq!(h.machines.update_of(&m1()), Some(UpdateResult::INSTALLING));
    assert_eq!(
        h.kinds(),
        vec![(
            "machine.update".to_string(),
            json!({"id": "m1", "status": "running", "phase": "installing"})
        )]
    );
    h.expect_post("tok-1")
        .await
        .send(answer(202, json!({"status": "running"})))
        .unwrap();
    h.forget_events();
    let started = tokio::time::Instant::now();
    let replies = [
        no_answer(),
        answer(502, json!({})),
        answer(200, json!({"status": "running"})),
        answer(
            200,
            json!({"status": "done", "from": "0.8.0", "to": "0.9.0"}),
        ),
    ];
    for (i, reply) in replies.into_iter().enumerate() {
        let get = h.expect_get("tok-1").await;
        assert_eq!(started.elapsed(), POLL_EVERY * (i as u32 + 1));
        get.send(reply).unwrap();
    }
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-2",
        API_VERSION,
    )
    .await;
    h.settle().await;
    let done = json!({"id": "m1", "status": "done", "from": "0.8.0", "to": "0.9.0"});
    let events = h.kinds();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        (events[0].0.as_str(), &events[0].1["state"]),
        ("machine.state", &json!("connected"))
    );
    assert_eq!(events[1], ("machine.update".to_string(), done));
    assert!(!h.machines.is_updating(&m1()));
    assert_eq!(
        h.machines.update_of(&m1()),
        Some(UpdateResult::Done {
            from: Some("0.8.0".into()),
            to: "0.9.0".into()
        })
    );
    assert!(matches!(
        h.machines.route(&m1()),
        Route::Up { token, .. } if token == "tok-2"
    ));
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
}

#[tokio::test(start_paused = true)]
async fn an_update_without_a_result_or_never_sent_fails() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.updating().await;
    h.expect_get("tok-1")
        .await
        .send(answer(200, Value::Null))
        .unwrap();
    h.settle().await;
    assert_eq!(
        h.kinds(),
        vec![(
            "machine.update".to_string(),
            update_of_m1(failed(ENDED_WITHOUT_RESULT))
        )]
    );
    assert!(!h.machines.is_updating(&m1()));
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());

    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.connected("m1", "hub-m1").await;
    h.forget_events();
    h.machines.update(&m1()).unwrap();
    let started = tokio::time::Instant::now();
    h.expect_post("tok-1").await.send(no_answer()).unwrap();
    let mut gets = 0;
    while started.elapsed() < NO_ANSWER_FOR {
        match h.next_within(NO_ANSWER_FOR).await {
            Some(Call::Get { path, reply, .. }) if path == UPDATE => {
                gets += 1;
                reply.send(no_answer()).unwrap();
            }
            Some(other) => panic!("{other:?}"),
            None => break,
        }
    }
    assert_eq!(gets, NO_ANSWER_FOR.as_secs() / POLL_EVERY.as_secs());
    h.settle().await;
    assert_eq!(
        h.kinds()[1],
        ("machine.update".to_string(), update_of_m1(failed(LOST)))
    );
    assert!(!h.machines.is_updating(&m1()));
    assert_eq!(
        h.machines.update_of(&m1()),
        Some(UpdateResult::failed(LOST))
    );
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
}

async fn silent_remote(
    h: &mut Harness,
    started: tokio::time::Instant,
    until: Duration,
    mut get: impl FnMut(Duration) -> Result<Answer, String>,
    mut exec: impl FnMut(Duration) -> (Result<Output, SshError>, bool),
) -> Vec<(Duration, &'static str)> {
    let mut seen = Vec::new();
    while started.elapsed() < until {
        let Some(call) = h.next_within(until - started.elapsed()).await else {
            break;
        };
        let at = started.elapsed();
        match call {
            Call::Get { path, reply, .. } => {
                assert_eq!(path, UPDATE);
                seen.push((at, "get"));
                reply.send(get(at)).unwrap();
            }
            Call::Exec { cmd, reply } => {
                assert!(cmd.contains(".alweice-hub/update-result.json"), "{cmd}");
                seen.push((at, "exec"));
                let (out, stop) = exec(at);
                reply.send(out).unwrap();
                if stop {
                    break;
                }
            }
            other => panic!("{other:?}"),
        }
    }
    seen
}

fn execs(seen: &[(Duration, &str)]) -> Vec<u64> {
    seen.iter()
        .filter(|(_, what)| *what == "exec")
        .map(|(at, _)| at.as_secs())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_silent_remote_core_has_its_result_file_read() {
    let mut h = harness(vec![row("m1", 1)]);
    let mut forward = h.updating().await;
    let started = tokio::time::Instant::now();
    let rolled_back = json!({"status": "failed", "step": "start", "message": "boom",
        "log": "/home/wc/.alweice-hub/logs/core.log", "kept": null, "rollbackFailed": true});
    let file = rolled_back.to_string();
    let mut reads = 0;
    let seen = silent_remote(
        &mut h,
        started,
        Duration::from_secs(120),
        |_| no_answer(),
        |_| {
            reads += 1;
            if reads == 1 {
                (ok(r#"{"status":"running","pid":5,"startedAt":1}"#), false)
            } else {
                (ok(&file), true)
            }
        },
    )
    .await;
    assert_eq!(execs(&seen), vec![30, 40]);
    let gets: Vec<u64> = seen
        .iter()
        .filter(|(_, w)| *w == "get")
        .map(|(at, _)| at.as_secs())
        .collect();
    assert_eq!(gets, (1..=20).map(|i| i * 2).collect::<Vec<u64>>());
    forward.wait_closed().await;
    h.settle().await;
    let events = h.kinds();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        (
            events[0].0.as_str(),
            &events[0].1["state"],
            &events[0].1["reason"]
        ),
        ("machine.state", &json!("offline"), &json!("start_failed"))
    );
    assert_eq!(
        events[1],
        ("machine.update".to_string(), update_of_m1(rolled_back))
    );
    assert!(!h.machines.is_updating(&m1()));
    assert!(matches!(
        h.machines.update_of(&m1()),
        Some(UpdateResult::Failed {
            rollback_failed: true,
            ..
        })
    ));
}

#[tokio::test(start_paused = true)]
async fn no_result_file_is_waited_on_without_end() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.updating().await;
    let started = tokio::time::Instant::now();
    let seen = silent_remote(
        &mut h,
        started,
        Duration::from_secs(300),
        |_| no_answer(),
        |_| (Err(remote_error(1, "No such file or directory")), false),
    )
    .await;
    assert_eq!(
        execs(&seen),
        (0..27).map(|i| 30 + i * 10).collect::<Vec<u64>>()
    );
    assert!(h.kinds().is_empty());
    assert!(h.machines.is_updating(&m1()));
    assert_eq!(h.view("m1").state, MachineState::Connected);
}

#[tokio::test(start_paused = true)]
async fn an_answer_from_the_remote_core_starts_the_30_seconds_over() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.updating().await;
    let started = tokio::time::Instant::now();
    let seen = silent_remote(
        &mut h,
        started,
        Duration::from_secs(70),
        |at| {
            if at == Duration::from_secs(20) {
                answer(200, json!({"status": "running"}))
            } else {
                no_answer()
            }
        },
        |_| (ok(""), false),
    )
    .await;
    assert_eq!(execs(&seen), vec![50, 60]);
    assert!(QUIET_FOR == Duration::from_secs(30) && READ_FILE_EVERY == Duration::from_secs(10));
}

#[tokio::test(start_paused = true)]
async fn a_refused_token_is_read_again_without_going_offline() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.connected("m1", "hub-m1").await;
    h.machines.update(&m1()).unwrap();
    h.expect_post("tok-1")
        .await
        .send(answer(401, json!({})))
        .unwrap();
    h.answer_exec(".alweice-hub/token", ok("tok-2\n")).await;
    h.expect_post("tok-2")
        .await
        .send(answer(202, json!({"status": "running"})))
        .unwrap();
    h.expect_get("tok-2")
        .await
        .send(answer(401, json!({})))
        .unwrap();
    h.answer_exec(".alweice-hub/token", ok("tok-3\n")).await;
    h.expect_get("tok-3")
        .await
        .send(answer(403, error_body("NO_PASSWORD", "No password.")))
        .unwrap();
    h.answer_exec(".alweice-hub/token", ok("tok-4\n")).await;
    h.expect_get("tok-4")
        .await
        .send(answer(200, json!({"status": "running"})))
        .unwrap();
    h.expect_get("tok-4")
        .await
        .send(answer(401, json!({})))
        .unwrap();
    h.answer_exec(".alweice-hub/token", Err(SshError::Timeout))
        .await;
    h.expect_get("tok-4")
        .await
        .send(answer(200, json!({"status": "running"})))
        .unwrap();
    assert!(h.machines.is_updating(&m1()));
    assert_eq!(h.view("m1").state, MachineState::Connected);
}

#[tokio::test(start_paused = true)]
async fn a_remote_that_will_not_update_says_why() {
    for (status, code) in [
        (409, "UPDATE_RUNNING"),
        (424, "UPDATE_START_FAILED"),
        (502, "UPDATE_START_FAILED"),
    ] {
        let mut h = harness(vec![row("m1", 1)]);
        let _forward = h.connected("m1", "hub-m1").await;
        h.machines.update(&m1()).unwrap();
        h.forget_events();
        h.expect_post("tok-1")
            .await
            .send(answer(status, error_body(code, "Not now.")))
            .unwrap();
        h.settle().await;
        assert_eq!(
            h.kinds(),
            vec![(
                "machine.update".to_string(),
                update_of_m1(failed("Not now."))
            )],
            "{status}"
        );
        assert!(!h.machines.is_updating(&m1()));
        assert!(h.next_within(Duration::from_secs(60)).await.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn update_refuses_an_unknown_offline_connecting_or_updating_machine() {
    let mut h = harness(vec![row("m1", 1), row("m2", 2), row("m3", 3)]);
    assert_eq!(
        h.machines.update(&"nope".to_string()),
        Err(UpdateRefused::NotFound)
    );
    assert_eq!(
        h.machines.update(&"m2".to_string()),
        Err(UpdateRefused::Offline)
    );
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m3".to_string()).await });
    let Call::Exec { .. } = h.next().await else {
        panic!("expected the first status");
    };
    assert_eq!(
        h.machines.update(&"m3".to_string()),
        Err(UpdateRefused::Offline)
    );
    task.abort();
    let _forward = h.connected("m1", "hub-m1").await;
    h.machines.update(&m1()).unwrap();
    h.forget_events();
    assert_eq!(h.machines.update(&m1()), Err(UpdateRefused::Running));
    let _post = h.expect_post("tok-1").await;
    assert!(h.kinds().is_empty());
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
}

async fn post_without_answer(h: &mut Harness) -> ForwardControl {
    let forward = h.connected("m1", "hub-m1").await;
    h.machines.update(&m1()).unwrap();
    h.expect_post("tok-1").await.send(no_answer()).unwrap();
    h.forget_events();
    forward
}

#[tokio::test(start_paused = true)]
async fn a_post_without_an_answer_then_the_machine_lost_leaves_no_result() {
    let mut h = harness(vec![row("m1", 1)]);
    let forward = post_without_answer(&mut h).await;
    h.expect_get("tok-1").await.send(no_answer()).unwrap();
    let get = h.expect_get("tok-1").await;
    forward.end.send(SshError::Timeout).unwrap();
    h.settle().await;
    let _ = get.send(no_answer());
    h.settle().await;
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
    assert_eq!(h.machines.get(&m1()).unwrap().state, MachineState::Offline);
    assert_eq!(h.machines.update_of(&m1()), None);
    let events = h.kinds();
    assert!(
        events.iter().all(|(kind, _)| kind == "machine.state"),
        "{events:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_post_without_an_answer_is_followed_once_the_remote_says_it_runs() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = post_without_answer(&mut h).await;
    h.expect_get("tok-1").await.send(no_answer()).unwrap();
    h.expect_get("tok-1")
        .await
        .send(answer(200, json!({"status": "running"})))
        .unwrap();
    h.expect_get("tok-1")
        .await
        .send(answer(200, json!({"status": "running"})))
        .unwrap();
    h.settle().await;
    assert!(h.machines.is_updating(&m1()));
    assert_eq!(h.kinds(), vec![]);

    let mut h = harness(vec![row("m1", 1)]);
    let _forward = post_without_answer(&mut h).await;
    h.expect_get("tok-1")
        .await
        .send(answer(200, Value::Null))
        .unwrap();
    h.settle().await;
    assert_eq!(
        h.kinds(),
        vec![("machine.update".to_string(), update_of_m1(failed(LOST)))]
    );
}

pub(crate) fn a_wait() -> UpdateResult {
    UpdateResult::Waiting(Wait {
        to: "0.9.0".to_string(),
        held_by: None,
        sessions: Vec::new(),
    })
}

#[tokio::test(start_paused = true)]
async fn only_an_install_locks_the_machine() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.connected("m1", "hub-m1").await;
    let state = state_with(&h, Arc::default()).await;
    for (update, locked) in [
        (UpdateResult::PREPARING, false),
        (a_wait(), false),
        (UpdateResult::INSTALLING, true),
    ] {
        h.put_update(update.clone());
        assert_eq!(h.machines.is_updating(&m1()), locked, "{update:?}");
        assert!(h.machines.is_followed(&m1()), "{update:?}");
        assert_eq!(h.machines.update(&m1()), Err(UpdateRefused::Running));
        let refused = api::updating(&state, &m1()).map(|r| r.status());
        assert_eq!(refused, locked.then_some(StatusCode::CONFLICT));
    }
}

fn done_there() -> Value {
    json!({"status": "done", "from": "0.8.0", "to": "0.9.0"})
}

#[tokio::test(start_paused = true)]
async fn a_wait_outlives_a_lost_relay() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.waiting().await;
    for update in [UpdateResult::PREPARING, a_wait()] {
        h.put_update(update.clone());
        h.machines
            .inner
            .table()
            .entries
            .get_mut("m1")
            .unwrap()
            .remote_version = None;
        assert!(h.machines.check_answers(&m1()).await);
        h.no_more_calls();
        h.machines.reread_after_restart(&m1());
        h.read_again("tok-1").await;
        let view = h.view("m1");
        assert_eq!(view.state, MachineState::Connected);
        assert_eq!(view.remote_version.as_deref(), Some("0.8.0"));
        assert_eq!(h.machines.update_of(&m1()), Some(update));
    }
    h.poll_finds(json!(UpdateResult::INSTALLING)).await;
    assert!(h.machines.is_updating(&m1()));
}

#[tokio::test(start_paused = true)]
async fn now_and_cancel_reach_the_remote() {
    let running = "An update is already running. Wait for it to finish.";
    let updating = NotPressed::Updating(running.to_string());
    for (button, path) in [
        (Button::Now, "/api/hub/update/now"),
        (Button::Cancel, "/api/hub/update/cancel"),
    ] {
        let mut h = harness(vec![row("m1", 1)]);
        let _forward = h.waiting().await;
        let press = |h: &Harness| {
            let machines = h.machines.clone();
            tokio::spawn(async move { machines.press(&m1(), button).await })
        };
        for (answered, expected) in [
            (answer(202, json!({})), Ok(())),
            (
                answer(409, error_body("NOT_WAITING", "This update isn't waiting.")),
                Err(NotPressed::NotWaiting),
            ),
            (
                answer(409, error_body("UPDATE_RUNNING", running)),
                Err(updating.clone()),
            ),
            (no_answer(), Err(NotPressed::NoAnswer)),
            (answer(500, json!({})), Err(NotPressed::NoAnswer)),
        ] {
            let pressed = press(&h);
            let post = h.expect_post_to(path, "tok-1").await;
            post.send(answered).unwrap();
            assert_eq!(pressed.await.unwrap(), expected);
            h.no_more_calls();
        }
        let pressed = press(&h);
        let post = h.expect_post_to(path, "tok-1").await;
        post.send(answer(401, json!({}))).unwrap();
        h.answer_exec(".alweice-hub/token", ok("tok-1\n")).await;
        let post = h.expect_post_to(path, "tok-1").await;
        post.send(answer(202, json!({}))).unwrap();
        assert_eq!(pressed.await.unwrap(), Ok(()));

        h.poll_finds(json!(UpdateResult::INSTALLING)).await;
        assert_eq!(press(&h).await.unwrap(), Err(NotPressed::NotWaiting));
        h.no_more_calls();
    }
}

#[tokio::test(start_paused = true)]
async fn a_wait_goes_on_without_the_hub() {
    for found in [
        done_there(),
        json!(a_wait()),
        json!(UpdateResult::INSTALLING),
    ] {
        let mut h = harness(vec![row("m1", 1)]);
        let forward = h.waiting().await;
        forward.end.send(SshError::Timeout).unwrap();
        h.settle().await;
        assert_eq!(h.view("m1").state, MachineState::Offline);
        assert_eq!(h.machines.update_of(&m1()), None);

        let _forward = h.connected("m1", "hub-m1").await;
        h.poll_finds(found.clone()).await;
        assert_eq!(json!(h.machines.update_of(&m1())), found);
        let events = h.kinds();
        let told = ("machine.update".to_string(), update_of_m1(found.clone()));
        assert_eq!(events.last(), Some(&told));
        if found["status"] == "waiting" {
            let machines = h.machines.clone();
            let pressed = tokio::spawn(async move { machines.press(&m1(), Button::Now).await });
            let post = h.expect_post_to("/api/hub/update/now", "tok-1").await;
            post.send(answer(202, json!({}))).unwrap();
            assert_eq!(pressed.await.unwrap(), Ok(()));
        }
        if found["status"] != "done" {
            h.poll_finds(done_there()).await;
            h.read_again("tok-1").await;
            assert_eq!(json!(h.machines.update_of(&m1())), done_there());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_canceled_wait_ends_without_reading_the_machine_again() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.waiting().await;
    h.poll_finds(json!(UpdateResult::Canceled)).await;
    let canceled = json!({"id": "m1", "status": "canceled"});
    assert_eq!(h.kinds(), [("machine.update".to_string(), canceled)]);
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
}

#[tokio::test(start_paused = true)]
async fn an_update_from_a_terminal_there_is_no_failure() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.waiting().await;
    h.poll_finds(Value::Null).await;
    h.read_again("tok-2").await;
    assert_eq!(h.machines.update_of(&m1()), None);
    let events = h.kinds();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].0, "machine.state");
    assert_eq!(events[0].1["state"], "connected");
    assert_eq!(events[0].1["remoteVersion"], "0.8.0");
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_silent_machine_waits_no_more() {
    let no_file = || Err(remote_error(1, "No such file or directory"));
    let preparing = || ok(r#"{"status":"running","pid":5,"startedAt":1,"phase":"preparing"}"#);
    let files: [&dyn Fn() -> Result<Output, SshError>; 2] = [&no_file, &preparing];
    for file in files {
        let mut h = harness(vec![row("m1", 1)]);
        let mut forward = h.waiting().await;
        let started = tokio::time::Instant::now();
        let limit = Duration::from_secs(60);
        let silent = |_| no_answer();
        let seen = silent_remote(&mut h, started, limit, silent, |_| (file(), false)).await;
        assert_eq!(execs(&seen).len(), 1);
        let last = seen.last().unwrap().0;
        assert!(
            last > QUIET_FOR - POLL_EVERY && last <= QUIET_FOR + POLL_EVERY,
            "{last:?}"
        );
        forward.wait_closed().await;
        assert_eq!(h.machines.update_of(&m1()), None);
        let offline = state("offline", Some("disconnected"));
        assert_eq!(h.states(), [offline]);
    }
}

#[tokio::test(start_paused = true)]
async fn an_install_that_began_unseen_is_followed_to_its_end() {
    let mut h = harness(vec![row("m1", 1)]);
    let mut forward = h.waiting().await;
    let started = tokio::time::Instant::now();
    let limit = Duration::from_secs(120);
    let ended = failed("The new version did not start.");
    let mut reads = 0;
    let file = |_| {
        reads += 1;
        match reads {
            1 => (ok(r#"{"status":"running","pid":5,"startedAt":1}"#), false),
            _ => (ok(&ended.to_string()), true),
        }
    };
    silent_remote(&mut h, started, limit, |_| no_answer(), file).await;
    forward.wait_closed().await;
    h.settle().await;
    let updates: Vec<Value> = h
        .kinds()
        .into_iter()
        .filter_map(|(kind, data)| (kind == "machine.update").then_some(data))
        .collect();
    let installing = json!({"status": "running", "phase": "installing"});
    assert_eq!(updates, [installing, ended.clone()].map(update_of_m1));
    while h.told().is_empty() {
        h.settle().await;
    }
    assert_eq!(h.told(), [(m1(), ended)]);
}

#[tokio::test(start_paused = true)]
async fn a_restarted_hub_follows_on() {
    let ends = [
        (json!(a_wait()), Some(done_there())),
        (json!(UpdateResult::INSTALLING), Some(failed("boom"))),
        (done_there(), None),
        (failed("boom"), None),
    ];
    for (found, later) in ends {
        let mut h = harness(vec![row("m1", 1)]);
        let _forward = h.waiting().await;
        let mut h = h.restarted().await;
        let _forward = h.connected("m1", "hub-m1").await;
        h.poll_finds(found.clone()).await;
        assert_eq!(json!(h.machines.update_of(&m1())), found);
        let ended = later.clone().unwrap_or(found);
        if let Some(later) = later {
            assert_eq!(h.told(), []);
            h.poll_finds(later).await;
            h.read_again("tok-1").await;
        }
        let told = [(m1(), ended)];
        while h.told().is_empty() {
            h.settle().await;
        }
        assert_eq!(h.told(), told);
        assert_eq!(load_followed(&h.db).await.unwrap(), Vec::<MachineId>::new());

        let mut h = h.restarted().await;
        let _forward = h.connected("m1", "hub-m1").await;
        assert!(h.next_within(Duration::from_secs(60)).await.is_none());
        assert_eq!(h.told(), []);
    }
}

#[tokio::test(start_paused = true)]
async fn a_question_without_an_answer_is_asked_again() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.waiting().await;
    let mut h = h.restarted().await;
    let forward = h.connected("m1", "hub-m1").await;
    h.expect_get("tok-1").await.send(no_answer()).unwrap();
    h.settle().await;
    assert_eq!(h.view("m1").state, MachineState::Connected);
    forward.end.send(SshError::Timeout).unwrap();
    h.settle().await;

    let forward = h.connected("m1", "hub-m1").await;
    let unanswered = h.expect_get("tok-1").await;
    forward.end.send(SshError::Timeout).unwrap();
    h.settle().await;
    let _forward = h.connected("m1", "hub-m1").await;
    let _ = unanswered.send(no_answer());
    h.poll_finds(done_there()).await;
    assert_eq!(json!(h.machines.update_of(&m1())), done_there());
}

#[tokio::test(start_paused = true)]
async fn an_update_that_is_gone_is_followed_no_more() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.waiting().await;
    assert_eq!(load_followed(&h.db).await.unwrap(), [m1()]);
    let mut h = h.restarted().await;
    let _forward = h.connected("m1", "hub-m1").await;
    h.poll_finds(Value::Null).await;
    while !load_followed(&h.db).await.unwrap().is_empty() {
        h.settle().await;
    }
    assert_eq!(h.machines.update_of(&m1()), None);
    assert_eq!(h.told(), []);
}

#[tokio::test(start_paused = true)]
async fn an_older_remote_updates_as_before() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.updating().await;
    assert_eq!(h.machines.update_of(&m1()), Some(UpdateResult::INSTALLING));
    h.poll_finds(json!({"status": "running"})).await;
    for button in [Button::Now, Button::Cancel] {
        let pressed = h.machines.press(&m1(), button).await;
        assert_eq!(pressed, Err(NotPressed::NotWaiting));
    }
    assert!(h.kinds().is_empty());
    h.poll_finds(done_there()).await;
    h.read_again("tok-1").await;
    assert_eq!(json!(h.machines.update_of(&m1())), done_there());
}

#[tokio::test(start_paused = true)]
async fn losing_the_machine_while_it_updates_stops_following_it() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.updating().await;
    h.expect_get("tok-1")
        .await
        .send(answer(200, json!({"status": "running"})))
        .unwrap();
    let get = h.expect_get("tok-1").await;
    h.machines.disconnect(&m1(), Reason::Disconnected).await;
    assert!(!h.machines.is_updating(&m1()));
    assert_eq!(h.machines.update_of(&m1()), None);
    let _ = get.send(answer(
        200,
        json!({"status": "done", "from": "0.8.0", "to": "0.9.0"}),
    ));
    h.settle().await;
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
    let events = h.kinds();
    assert!(
        events.iter().all(|(kind, _)| kind == "machine.state"),
        "{events:?}"
    );
    assert_eq!(h.machines.update_of(&m1()), None);
}

#[tokio::test(start_paused = true)]
async fn a_lost_update_is_asked_for_until_the_restarted_core_answers() {
    for result in [done_there(), failed("boom")] {
        let mut h = harness(vec![row("m1", 1)]);
        let _forward = h.updating().await;
        drop(h.expect_get("tok-1").await);
        h.machines.disconnect(&m1(), Reason::Disconnected).await;
        let _again = h.connected("m1", "hub-m1").await;
        let machines = h.machines.clone();
        let old = Some("0.7.0".to_string());
        machines
            .inner
            .table()
            .entries
            .get_mut("m1")
            .unwrap()
            .remote_version = old;
        for _ in 0..2 {
            let get = h.expect_get("tok-1").await;
            get.send(no_answer()).unwrap();
            h.settle().await;
            assert_eq!(h.machines.update_of(&m1()), None);
        }
        h.poll_finds(result.clone()).await;
        assert!(h.machines.is_updating(&m1()));
        h.read_again("tok-1").await;
        assert_eq!(h.view("m1").remote_version.as_deref(), Some("0.8.0"));
        assert_eq!(json!(h.machines.update_of(&m1())), result);
        while h.told().is_empty() {
            h.settle().await;
        }
        assert_eq!(h.told(), [(m1(), result)]);
        assert!(h.next_within(Duration::from_secs(60)).await.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn the_forward_ending_while_it_updates_stops_following_it() {
    let mut h = harness(vec![row("m1", 1)]);
    let forward = h.updating().await;
    forward.end.send(SshError::Timeout).unwrap();
    h.settle().await;
    assert_eq!(h.view("m1").state, MachineState::Offline);
    assert_eq!(h.machines.update_of(&m1()), None);
    assert!(h.next_within(Duration::from_secs(60)).await.is_none());
}

#[tokio::test(start_paused = true)]
async fn an_incompatible_machine_can_be_updated() {
    let mut h = harness(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&m1()).await });
    let _forward = h.up_to_forward(4100).await;
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-1",
        API_VERSION + 1,
    )
    .await;
    task.await.unwrap();
    assert_eq!(h.machines.route(&m1()), Route::Incompatible);
    assert_eq!(h.machines.update(&m1()), Ok(()));
    h.expect_post("tok-1")
        .await
        .send(answer(202, json!({"status": "running"})))
        .unwrap();
    h.expect_get("tok-1")
        .await
        .send(answer(
            200,
            json!({"status": "up_to_date", "version": "0.8.0"}),
        ))
        .unwrap();
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-1",
        API_VERSION,
    )
    .await;
    h.settle().await;
    assert!(h.view("m1").compatible);
    assert!(matches!(h.machines.route(&m1()), Route::Up { .. }));
}

#[tokio::test(start_paused = true)]
async fn a_remote_core_that_does_not_come_back_is_start_failed_then_the_result() {
    let mut h = harness(vec![row("m1", 1)]);
    let mut forward = h.updating().await;
    h.expect_get("tok-1")
        .await
        .send(answer(
            200,
            json!({"status": "done", "from": "0.8.0", "to": "0.9.0"}),
        ))
        .unwrap();
    let started = tokio::time::Instant::now();
    while let Some(call) = h.next_within(Duration::from_secs(5)).await {
        match call {
            Call::Get { path, reply, .. } => {
                assert_eq!(path, "/api/auth/state");
                reply.send(no_answer()).unwrap();
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(started.elapsed() >= START_WAIT);
    forward.wait_closed().await;
    let events = h.kinds();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        (
            events[0].0.as_str(),
            &events[0].1["state"],
            &events[0].1["reason"]
        ),
        ("machine.state", &json!("offline"), &json!("start_failed"))
    );
    assert_eq!(
        events[1],
        (
            "machine.update".to_string(),
            json!({"id": "m1", "status": "done", "from": "0.8.0", "to": "0.9.0"})
        )
    );
    assert!(!h.machines.is_updating(&m1()));
}

#[test]
fn the_forward_puts_back_a_cut_off_update_before_it_starts_the_core() {
    assert_eq!(
        RemoteKind::Linux.hold(),
        RemoteCmd::sh(
            r#""$HOME/.alweice-hub/bin/alweice-hub" update --recover >/dev/null 2>&1; "$HOME/.alweice-hub/bin/alweice-hub" start >/dev/null 2>&1; cat >/dev/null"#
        )
    );
    let hold = windows_script(&RemoteKind::Windows.hold());
    let steps = [
        "$sshd = $null;",
        r#"& "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" update --recover *> $null;"#,
        r#"& "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" start *> $null;"#,
        "$sshd.HasExited",
    ]
    .map(|step| {
        hold.find(step)
            .unwrap_or_else(|| panic!("no {step} in {hold}"))
    });
    assert!(steps.is_sorted(), "{hold}");
}

#[test]
fn the_result_file_is_read_from_the_default_data_folder() {
    assert_eq!(
        RemoteKind::Linux.update_result(),
        RemoteCmd::sh(r#"cat "$HOME/.alweice-hub/update-result.json""#)
    );
    assert_eq!(
        RemoteKind::Windows.update_result(),
        RemoteCmd::powershell(
            r#"Get-Content -Raw "$env:USERPROFILE\.alweice-hub\update-result.json""#
        )
    );
}

#[tokio::test(start_paused = true)]
async fn connecting_opens_the_data_link_before_the_machine_is_connected() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let _forward = h.up_to_forward(4100).await;
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-1",
        API_VERSION,
    )
    .await;
    let reply = match h.next().await {
        Call::Forward { port, cmd, reply } => {
            assert_eq!(port, 7800);
            assert_eq!(cmd, RemoteKind::Linux.data_hold().to_ssh_arg());
            reply
        }
        other => panic!("expected the data link, got {other:?}"),
    };
    assert_eq!(h.view("m1").state, MachineState::Connecting);
    let (data, data_control) = fake_forward(5100);
    let _ = reply.send(Ok(data));
    task.await.unwrap();
    assert_eq!(h.view("m1").state, MachineState::Connected);
    assert_eq!(
        h.states(),
        vec![state("connecting", None), state("connected", None)]
    );
    assert_eq!(
        h.machines.route(&"m1".to_string()),
        Route::Up {
            base: "http://127.0.0.1:4100".into(),
            host: "127.0.0.1:7800".into(),
            token: "tok-1".into(),
        }
    );
    assert!(!data_control.is_closed());
    h.no_more_calls();
}

fn windows_script(cmd: &RemoteCmd) -> String {
    let arg = cmd.to_ssh_arg();
    let encoded = arg.rsplit(' ').next().unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap();
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    String::from_utf16(&units).unwrap()
}

#[test]
fn the_data_link_only_waits_for_its_stdin() {
    assert_eq!(
        RemoteKind::Linux.data_hold().to_ssh_arg(),
        "sh -c 'cat >/dev/null'"
    );
    let script = windows_script(&RemoteKind::Windows.data_hold());
    assert!(!script.contains("alweice-hub"), "{script}");
}

/// Windows' sshd ends without closing the stdin of the command it started. Here a copy of cmd
/// named `sshd.exe` stands in for it.
#[cfg(windows)]
#[test]
fn on_windows_the_wait_ends_with_stdin_and_with_sshd() {
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let sshd = dir.path().join("sshd.exe");
    let cmd_exe = std::path::Path::new(&std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("cmd.exe");
    std::fs::copy(cmd_exe, &sshd).unwrap();
    let wait = windows_script(&RemoteKind::Windows.data_hold());
    let script = wait.replacen(
        "$in = ",
        "[Console]::Out.WriteLine(\"sshd:$($sshd.Name)\"); $in = ",
        1,
    );
    assert_ne!(script, wait);
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);

    for close_stdin in [true, false] {
        let mut child = Command::new(&sshd)
            .args(["/d", "/c", "powershell", "-NoProfile", "-NonInteractive"])
            .args(["-EncodedCommand", &encoded])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = stdout.read_line(&mut line);
            let _ = tx.send(line);
            let _ = stdout.read_to_end(&mut Vec::new());
            let _ = tx.send("ended".to_string());
        });
        let found = rx.recv_timeout(Duration::from_secs(60)).unwrap();
        assert_eq!(found.trim(), "sshd:sshd");
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_err(),
            "it did not wait"
        );
        if close_stdin {
            drop(stdin.take());
        } else {
            child.kill().unwrap();
        }
        let end = rx.recv_timeout(Duration::from_secs(30));
        drop(stdin);
        let _ = child.wait();
        assert_eq!(end.as_deref(), Ok("ended"), "close_stdin: {close_stdin}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_data_link_that_does_not_open_leaves_the_machine_connected() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let forward = h.up_to_forward(4100).await;
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-1",
        API_VERSION,
    )
    .await;
    match h.next().await {
        Call::Forward { reply, .. } => {
            let _ = reply.send(Err(SshError::Timeout));
        }
        other => panic!("expected the data link, got {other:?}"),
    }
    task.await.unwrap();
    assert_eq!(h.view("m1").state, MachineState::Connected);
    assert_eq!(
        h.states(),
        vec![state("connecting", None), state("connected", None)]
    );
    assert!(!forward.is_closed());
    assert!(
        h.log_text()
            .contains("Couldn't open the data link of machine box-m1: "),
        "{}",
        h.log_text()
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn the_data_link_closes_with_the_connection() {
    let mut h = harness_with_data_links(vec![row("m1", 1), row("m2", 2)]);
    let m1 = "m1".to_string();

    let (forward, data) = h.connected_with_data("m1", "hub-m1").await;
    h.machines.disconnect(&m1, Reason::Disconnected).await;
    assert!(forward.is_closed() && data.is_closed());

    let (mut forward, mut data) = h.connected_with_data("m1", "hub-m1").await;
    h.machines.remove(&m1);
    forward.wait_closed().await;
    data.wait_closed().await;

    let (a, a_data) = h.connected_with_data("m2", "hub-m2").await;
    h.machines.shutdown().await;
    assert!(a.is_closed() && a_data.is_closed());
}

#[tokio::test(start_paused = true)]
async fn the_data_link_closes_when_the_forward_ends_by_itself() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let (forward, mut data) = h.connected_with_data("m1", "hub-m1").await;
    forward.end.send(SshError::Timeout).unwrap();
    data.wait_closed().await;
    assert_eq!(h.view("m1").reason, Some(Reason::Disconnected));
    tokio::time::sleep(Duration::from_secs(3600)).await;
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn an_opened_link_not_attached_closes_its_data_link_too() {
    let mut h = harness_with_data_links(vec![]);
    let machines = h.machines.clone();
    let pinned = Pinned {
        target: hub_ssh::parse_target("wc@box.example").unwrap(),
        alias: "alweice-new".into(),
    };
    let task = tokio::spawn(async move { machines.open(&pinned, "linux").await });
    let mut forward = h.up_to_forward(4200).await;
    h.after_forward(
        &status_json(Some("hub-new"), json!(true), false),
        "t",
        API_VERSION,
    )
    .await;
    let mut data = h.data_forward(5200).await;
    let opened = task.await.unwrap().unwrap();
    assert!(!forward.is_closed() && !data.is_closed());
    opened.close().await;
    forward.wait_closed().await;
    data.wait_closed().await;
}

#[tokio::test(start_paused = true)]
async fn disconnect_while_the_data_link_opens_closes_both() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let mut forward = h.up_to_forward(4100).await;
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-1",
        API_VERSION,
    )
    .await;
    let reply = match h.next().await {
        Call::Forward { reply, .. } => reply,
        other => panic!("expected the data link, got {other:?}"),
    };
    h.machines
        .disconnect(&"m1".to_string(), Reason::Disconnected)
        .await;
    let (data, mut data_control) = fake_forward(5100);
    let _ = reply.send(Ok(data));
    task.await.unwrap();
    forward.wait_closed().await;
    data_control.wait_closed().await;
    assert_eq!(
        h.states(),
        vec![
            state("connecting", None),
            state("offline", Some("disconnected"))
        ]
    );
    h.no_more_calls();
}

const OURS: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OTHER: &str = "ff23456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn official() -> Release {
    Release::Hashes(vec!["00".repeat(32), OURS.to_string()])
}

#[test]
fn a_build_is_one_sha256() {
    assert_eq!(rules::build_of(&format!("{OURS}\r\n")), OURS);
    assert_eq!(rules::build_of(&format!("{OURS}\n{OURS}\n")), OURS);
    for bad in [
        String::new(),
        "unknown\n".to_string(),
        format!("{OURS}\n{OTHER}\n"),
        format!("{OURS}\nunknown\n"),
        OURS.to_uppercase(),
        OURS[1..].to_string(),
    ] {
        assert_eq!(rules::build_of(&bad), rules::UNKNOWN_BUILD, "{bad}");
    }
}

#[test]
fn a_build_is_judged_by_the_release_then_by_the_users_choice() {
    use rules::{Build, UNKNOWN_BUILD, judge};
    let gone = Release::NotReleased("404".into());
    let down = Release::Unavailable("no network".into());
    for (build, release, trusted, want) in [
        (OURS, official(), None, Build::Official),
        (OTHER, official(), None, Build::Unofficial),
        (OTHER, official(), Some(OTHER), Build::Trusted),
        (OTHER, official(), Some(OURS), Build::Unofficial),
        (UNKNOWN_BUILD, official(), None, Build::Unofficial),
        (
            UNKNOWN_BUILD,
            official(),
            Some(UNKNOWN_BUILD),
            Build::Trusted,
        ),
        (OURS, gone.clone(), None, Build::Unofficial),
        (OTHER, gone, Some(OTHER), Build::Trusted),
        (OTHER, down.clone(), None, Build::Unchecked),
        (OTHER, down.clone(), Some(OTHER), Build::Trusted),
        (UNKNOWN_BUILD, down, None, Build::Unofficial),
        (OTHER, Release::Off, None, Build::Official),
    ] {
        assert_eq!(judge(build, &release, trusted), want, "{build} {release:?}");
    }
}

async fn connect_finding(h: &mut Harness, build: &str) -> ForwardControl {
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&"m1".to_string()).await });
    let control = h.up_to_forward(4100).await;
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-1",
        API_VERSION,
    )
    .await;
    h.answer_exec("7800", ok(&format!("{build}\n"))).await;
    task.await.unwrap();
    control
}

#[tokio::test]
async fn an_official_program_connects() {
    let mut h = harness_with_release(vec![row("m1", 1)], official());
    connect_finding(&mut h, OURS).await;
    let view = h.view("m1");
    assert_eq!(view.state, MachineState::Connected);
    assert_eq!((view.warnings, view.held_build), (Vec::new(), None));
}

#[tokio::test]
async fn another_program_is_held_until_the_user_chooses_it() {
    let mut h = harness_with_release(vec![row("m1", 1)], official());
    let mut control = connect_finding(&mut h, OTHER).await;
    control.wait_closed().await;
    let view = h.view("m1");
    assert_eq!(
        (view.state, view.reason, view.held_build.as_deref()),
        (MachineState::Offline, Some(Reason::Unofficial), Some(OTHER))
    );
    assert_eq!(view.actions, ["trust_build"]);
    assert_eq!(h.machines.route(&"m1".to_string()), Route::Offline);
    let last = h.events.lock().unwrap().last().unwrap().1.clone();
    assert_eq!(
        (&last["reason"], &last["heldBuild"]),
        (&json!("unofficial"), &json!(OTHER))
    );

    h.machines.set_trusted_build(&"m1".to_string(), OTHER);
    connect_finding(&mut h, OTHER).await;
    let view = h.view("m1");
    assert_eq!(view.state, MachineState::Connected);
    assert_eq!(view.warnings, [json!({"kind": "unofficial"})]);
    assert_eq!(view.held_build, None);
}

#[tokio::test]
async fn a_release_that_cannot_be_asked_connects_with_a_warning() {
    let release = Release::Unavailable("no network".into());
    let mut h = harness_with_release(vec![row("m1", 1)], release);
    connect_finding(&mut h, OTHER).await;
    let view = h.view("m1");
    assert_eq!(view.state, MachineState::Connected);
    assert_eq!(view.warnings, [json!({"kind": "unchecked"})]);
}

#[tokio::test]
async fn a_program_replaced_while_connected_is_held_once_its_core_restarts() {
    let mut h = harness_with_release(vec![row("m1", 1)], official());
    let mut control = connect_finding(&mut h, OURS).await;
    h.machines.reread_after_restart(&"m1".to_string());
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-2",
        API_VERSION,
    )
    .await;
    h.answer_exec("7800", ok(OTHER)).await;
    control.wait_closed().await;
    let view = h.view("m1");
    assert_eq!(
        (view.state, view.reason, view.held_build.as_deref()),
        (MachineState::Offline, Some(Reason::Unofficial), Some(OTHER))
    );
}

#[tokio::test]
async fn a_check_that_fails_after_a_restart_is_told() {
    let mut h = harness_with_release(vec![row("m1", 1)], official());
    connect_finding(&mut h, OURS).await;
    h.machines.reread_after_restart(&"m1".to_string());
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "tok-2",
        API_VERSION,
    )
    .await;
    h.answer_exec("7800", Err(SshError::Timeout)).await;
    let machines = h.machines.clone();
    tokio::time::timeout(Duration::from_secs(5), async {
        while machines.list()[0].warnings.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a warning");
    let view = h.view("m1");
    assert_eq!(view.state, MachineState::Connected);
    assert_eq!(view.warnings, [json!({"kind": "unchecked"})]);
}
