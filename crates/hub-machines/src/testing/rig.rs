use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hub_base::testing::{Client, askpass_exe, next, try_connect};
use hub_ssh::testing::{Account, Sshd};
use hub_ssh::{Ssh, parse_target};
use rusqlite::Connection;
use serde_json::Value;
use tokio::runtime::Runtime;

use crate::machines::{MachineRow, MachineState, MachineView, Machines, Reason, Route};

pub const CONNECT_WITHIN: Duration = Duration::from_secs(60);
pub const OFFLINE_WITHIN: Duration = Duration::from_secs(15);

pub const NO_RELEASE: &str = "http://127.0.0.1:9";

pub const SSH_CONFIG: &str = "ssh_config";

pub trait MachinesCore {
    fn rt(&self) -> &Runtime;
    fn data_dir(&self) -> PathBuf;
    fn db(&self) -> Connection;
    fn machines(&self) -> Arc<Machines>;
    fn dir(&self) -> &Path;
}

pub struct Rig<C> {
    pub c: C,
    pub sshd: Sshd,
}

pub fn container(remote_hub: bool) -> Option<Sshd> {
    if remote_hub && Sshd::linux_exe().is_none() {
        eprintln!("skipped: no Linux alweice-hub for the container");
        return None;
    }
    let sshd = Sshd::start()?;
    if remote_hub {
        sshd.install_hub(Account::Key);
    }
    Some(sshd)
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

impl<C: MachinesCore> Rig<C> {
    pub fn ssh(&self) -> Ssh {
        Ssh::new(self.c.data_dir(), askpass_exe()).with_config_file(self.c.dir().join(SSH_CONFIG))
    }

    pub fn add_container(&self, id: &str) {
        self.add_container_as(id, Account::Key);
    }

    pub fn add_container_as(&self, id: &str, a: Account) {
        self.sshd.put_hub_key(&self.c.data_dir());
        let target = self.sshd.target(a);
        let ssh = self.ssh();
        let pinned = self.c.rt().block_on(async {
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
        self.c.rt().block_on(machines.connect(&id.to_string()));
    }

    pub fn disconnect(&self, id: &str, reason: Reason) {
        let machines = self.c.machines();
        self.c
            .rt()
            .block_on(machines.disconnect(&id.to_string(), reason));
    }

    pub fn route(&self, id: &str) -> Route {
        self.c.machines().route(&id.to_string())
    }

    pub fn local_port(&self, id: &str) -> u16 {
        match self.route(id) {
            Route::Up { base, .. } => base.rsplit(':').next().unwrap().parse().unwrap(),
            other => panic!("{id}: {other:?}"),
        }
    }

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

pub fn state_events(c: &Client, mut done: impl FnMut(&[Value]) -> bool) -> Vec<Value> {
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

pub fn test_row(id: &str) -> MachineRow {
    MachineRow {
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

pub fn connect_route<C: MachinesCore>(a: &C, id: &str, route: Route) {
    let machines = a.machines();
    a.rt()
        .block_on(machines.connect_for_test(test_row(id), route));
}

pub fn route_to(port: u16, token: &str) -> Route {
    Route::Up {
        base: format!("http://127.0.0.1:{port}"),
        host: format!("127.0.0.1:{port}"),
        token: token.to_string(),
    }
}

pub fn connect_to<C: MachinesCore>(a: &C, id: &str, b: &Client) {
    connect_route(a, id, route_to(b.port, &b.token));
}
