//! The machine tests' rig: a core and an sshd container (`hub_ssh::testing`) to add as a
//! machine. Needs `HUB_TEST_SSHD_IMAGE`; a rig with a remote hub also needs a Linux
//! `alweice-hub` for the container (`Sshd::linux_exe`), so those run on Linux only.

use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use hub_core::machines::{MachineState, MachineView, Reason, Route};
use hub_ssh::testing::{Account, Sshd};
use hub_ssh::{Ssh, parse_target};
use serde_json::Value;

use super::{JSON, Resp, TestCore, askpass_exe, next, origin, try_connect};

/// How long a connection may take: ssh, the remote core starting, the reads through it.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(60);
/// How long noticing a lost connection may take (the keepalives give up after about 12 s).
pub const OFFLINE_WITHIN: Duration = Duration::from_secs(15);

/// Where the rig's core sends a machine being added for the install script unless the test
/// serves one: nothing listens there, so no test ever downloads the real one.
pub const NO_RELEASE: &str = "http://127.0.0.1:9";

pub struct Rig {
    pub c: TestCore,
    pub sshd: Sshd,
}

/// A core and a container; `None` (said why) when the container tests cannot run here.
/// `remote_hub`: the container gets an `alweice-hub` installed for `keyuser`.
pub fn rig(remote_hub: bool) -> Option<Rig> {
    if remote_hub && Sshd::linux_exe().is_none() {
        eprintln!("skipped: no Linux alweice-hub for the container");
        return None;
    }
    let sshd = Sshd::start()?;
    if remote_hub {
        sshd.install_hub(Account::Key);
    }
    let mut c = TestCore::start(&[]);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    c.ssh_config = Some(config);
    c.install_base = Some(NO_RELEASE.to_string());
    Some(Rig { c, sshd })
}

/// A request signed in as the browser: the cookie, and for a write the page's `Origin` and a
/// JSON body.
pub fn browser(c: &TestCore, cookie: &str, method: &str, path: &str, body: Option<&str>) -> Resp {
    let origin = origin(c);
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(("Origin", &origin));
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

/// The same with the CLI's token.
pub fn with_token(c: &TestCore, method: &str, path: &str, body: Option<&str>) -> Resp {
    let bearer = c.bearer();
    let mut headers = vec![("Authorization", bearer.as_str())];
    if method != "GET" {
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

pub fn listens(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).is_ok()
}

/// Polls `check` until it is true; panics after `within`.
pub fn eventually(within: Duration, what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while !check() {
        assert!(Instant::now() < deadline, "not within {within:?}: {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

impl Rig {
    pub fn ssh(&self) -> Ssh {
        Ssh::new(self.c.data_dir(), askpass_exe())
            .with_config_file(self.c.ssh_config.clone().unwrap())
    }

    /// Puts the container's host key in the hub's `known_hosts` and the client key in place as
    /// the hub's own, then adds a `machines` row for `keyuser`. Takes effect on `restart()`.
    pub fn add_container(&self, id: &str) {
        self.add_container_as(id, Account::Key);
    }

    /// [`Rig::add_container`] for account `a`.
    pub fn add_container_as(&self, id: &str, a: Account) {
        self.sshd.put_hub_key(&self.c.data_dir());
        let target = self.sshd.target(a);
        let ssh = self.ssh();
        let pinned = self.c.rt.block_on(async {
            let probe = ssh.probe(&parse_target(&target).unwrap()).await.unwrap();
            ssh.pin(&probe).await.unwrap()
        });
        self.insert(id, &target, &pinned.alias, None);
    }

    pub fn insert(&self, id: &str, target: &str, alias: &str, remote_hub_id: Option<&str>) {
        let created_at = self
            .c
            .db()
            .query_row("SELECT COUNT(*) FROM machines", [], |r| r.get::<_, i64>(0));
        self.c
            .db()
            .execute(
                "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id,
                                       dedupe_key, os, created_at)
                 VALUES (?1, ?1, ?2, ?3, ?4, ?5, 'linux', ?6)",
                rusqlite::params![
                    id,
                    target,
                    alias,
                    remote_hub_id,
                    format!("pending-{id}"),
                    created_at.unwrap()
                ],
            )
            .unwrap();
    }

    pub fn view(&self, id: &str) -> MachineView {
        self.c
            .machines()
            .list()
            .into_iter()
            .find(|v| v.id == id)
            .unwrap_or_else(|| panic!("{id} is not on the list"))
    }

    /// Waits until the machine is `state`; offline counts once it has a reason (a machine
    /// that was never connected is offline without one).
    pub fn wait_state(&self, id: &str, state: MachineState, within: Duration) -> MachineView {
        let deadline = Instant::now() + within;
        loop {
            let view = self.view(id);
            if view.state == state && (state != MachineState::Offline || view.reason.is_some()) {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "{id} is not {state:?} within {within:?}: {view:?}\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.c.data_dir().join("logs").join("core.log")).unwrap_or_default()
    }

    pub fn connect(&self, id: &str) {
        let machines = self.c.machines();
        self.c.rt.block_on(machines.connect(&id.to_string()));
    }

    pub fn disconnect(&self, id: &str, reason: Reason) {
        let machines = self.c.machines();
        self.c
            .rt
            .block_on(machines.disconnect(&id.to_string(), reason));
    }

    pub fn route(&self, id: &str) -> Route {
        self.c.machines().route(&id.to_string())
    }

    /// The local port of the machine's forward.
    pub fn local_port(&self, id: &str) -> u16 {
        match self.route(id) {
            Route::Up { base, .. } => base.rsplit(':').next().unwrap().parse().unwrap(),
            other => panic!("{id}: {other:?}"),
        }
    }

    /// Whether `keyuser` has a `cat` running: the forward's remote command waiting for its
    /// stdin.
    pub fn remote_cat(&self) -> bool {
        self.sshd
            .exec(Account::Key, "pgrep -u keyuser -x cat")
            .status
            .success()
    }

    pub fn logins(&self) -> usize {
        self.sshd.sshd_log().matches("Accepted publickey").count()
    }

    pub fn db_hub_id(&self, id: &str) -> (Option<String>, String) {
        self.c
            .db()
            .query_row(
                "SELECT remote_hub_id, dedupe_key FROM machines WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    pub fn sh(&self, script: &str) -> String {
        let out = self.sshd.exec(Account::Key, script);
        assert!(
            out.status.success(),
            "{script}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

/// The `machine.state` events from the start of this run, read until `done` says so.
pub fn state_events(c: &TestCore, mut done: impl FnMut(&[Value]) -> bool) -> Vec<Value> {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut events = Vec::new();
    while !done(&events) {
        let event = next(&mut socket);
        if event["type"] == "machine.state" {
            events.push(event);
        }
    }
    events
}

pub fn states_of<'a>(events: &'a [Value], id: &str) -> Vec<&'a str> {
    events
        .iter()
        .filter(|e| e["data"]["id"] == id)
        .map(|e| e["data"]["state"].as_str().unwrap())
        .collect()
}

/// A `machines` row for a machine of `connect_for_test`.
pub fn test_row(id: &str) -> hub_core::machines::MachineRow {
    hub_core::machines::MachineRow {
        id: id.to_string(),
        name: format!("box-{id}"),
        target: "wc@box.example".to_string(),
        host_key_alias: format!("alweice-{id}"),
        remote_hub_id: Some(format!("hub-{id}")),
        dedupe_key: format!("hub-{id}"),
        os: "linux".to_string(),
        created_at: 1,
        trusted_build: None,
    }
}

/// Machine `id` of `a`, connected with `route` (`Machines::connect_for_test`).
pub fn connect_route(a: &TestCore, id: &str, route: Route) {
    let machines = a.machines();
    a.rt.block_on(machines.connect_for_test(test_row(id), route));
}

/// The route to the core listening on `port` with `token`, as a forward to it would give.
pub fn route_to(port: u16, token: &str) -> Route {
    Route::Up {
        base: format!("http://127.0.0.1:{port}"),
        host: format!("127.0.0.1:{port}"),
        token: token.to_string(),
    }
}

/// Machine `id` of `a`, connected straight to `b` (another core in this process).
pub fn connect_to(a: &TestCore, id: &str, b: &TestCore) {
    connect_route(a, id, route_to(b.port, &b.token));
}
