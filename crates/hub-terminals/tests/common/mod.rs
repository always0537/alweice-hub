#![allow(dead_code, unused_imports)]

mod viewer;

pub use hub_base::testing::*;
pub use hub_platform::pty::{FakePty, FakePtyHost, Program, ShellInfo};
pub use viewer::{Got, Page, Viewer};

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hub_base::paths::PathRules;
use hub_platform::pty::{Open, Opened, PtyHost};
use hub_terminals::{Deps, Hooks, Terminals, TerminalsState};
use serde_json::{Value, json};

pub const TERMINALS: &str = "/api/terminals";

pub struct TestCore {
    core: PartCore<TerminalsState, Hooks>,
    pub pty: FakePtyHost,
    pub cookie: String,
}

pub fn start() -> TestCore {
    let pty = FakePtyHost::default();
    start_with(pty.clone(), Arc::new(pty), patient())
}

pub fn patient() -> Hooks {
    Hooks {
        stale_after: Some(Duration::from_secs(60)),
        ..Hooks::default()
    }
}

pub fn start_with(pty: FakePtyHost, host: Arc<dyn PtyHost>, hooks: Hooks) -> TestCore {
    let core = PartCore::start(
        PathRules::new(hub_terminals::rules()),
        hub_terminals::testing::migrations(),
        hooks,
        move |env, hooks| {
            let (env, pty) = (env.clone(), host.clone());
            Box::pin(async move {
                let deps = Deps {
                    pty,
                    ..Deps::for_test(&env).await
                };
                let folders = deps.folders.clone();
                let part = hub_terminals::assemble(&env, deps, hooks).await?;
                folders.forget_unused().await;
                Ok(part)
            })
        },
    );
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    TestCore { core, pty, cookie }
}

pub struct Changed<F>(pub FakePtyHost, pub F);

impl<F: Fn(Opened) -> Opened + Send + Sync> PtyHost for Changed<F> {
    fn shells(&self) -> Vec<ShellInfo> {
        self.0.shells()
    }

    fn open(&self, o: &Open) -> std::io::Result<Opened> {
        self.0.open(o).map(&self.1)
    }
}

impl TestCore {
    pub fn restart(&mut self) {
        self.core.restart();
        self.cookie = sign_in(&self.core);
    }

    pub fn events(&self) -> Vec<Value> {
        let mut socket = try_connect(self, "since=0", &[("Cookie", &self.cookie)]).unwrap();
        let count = next(&mut socket)["data"]["seq"].as_u64().unwrap();
        (0..count).map(|_| next(&mut socket)).collect()
    }

    pub fn wait_for_end(&self, id: &str) -> Value {
        wait_until("the end", || self.find(id)["state"] == "ended");
        self.find(id)
    }

    pub fn work(&self, name: &str) -> PathBuf {
        let dir = self.home().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn ask(&self, method: &str, path: &str, body: Value) -> Resp {
        browser(self, &self.cookie, method, path, Some(&body.to_string()))
    }

    pub fn read(&self, path: &str) -> Value {
        let r = browser(self, &self.cookie, "GET", path, None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    pub fn list(&self) -> Vec<Value> {
        self.read(TERMINALS)["terminals"]
            .as_array()
            .unwrap()
            .clone()
    }

    pub fn find(&self, id: &str) -> Value {
        let found = self.list().into_iter().find(|t| t["id"] == id);
        found.unwrap_or_else(|| panic!("no terminal {id}"))
    }

    pub fn create(&self, cwd: &Path) -> Value {
        let r = self.ask("POST", TERMINALS, new(cwd));
        assert_eq!(r.status, 201, "{}", r.body);
        let created = r.json();
        self.wait_for_folder(id(&created));
        self.find(id(&created))
    }

    pub fn wait_for_folder(&self, id: &str) {
        wait_until("the folder", || {
            self.find(id)["folder"]["kind"] != "unknown"
        });
    }

    pub fn watch(&self, terminal: &Value) -> Viewer {
        Viewer::open(self, terminal, &[("Cookie", &self.cookie)])
    }

    pub fn shown(&self, terminal: &Value) -> String {
        let mut viewer = self.watch(terminal);
        viewer.size(80, 24);
        let shown = viewer.page().text();
        viewer.leave();
        shown
    }

    pub fn watch_wide(&self, terminal: &Value) -> (Viewer, Page) {
        let mut viewer = self.watch(terminal);
        viewer.size(250, 24);
        let page = viewer.page();
        (viewer, page)
    }

    pub fn print_over_a_mebibyte(&self, terminal: &Value) {
        self.watch_wide(terminal).0.leave();
        let line = "0123456789".repeat(24);
        let lines: String = (0..5000).map(|n| format!("{n} {line}\r\n")).collect();
        let shell = self.pty.opened().pop().unwrap();
        let before = shell.written().len();
        shell.print(lines.as_bytes());
        shell.print(b"\x1b[6n");
        wait_until("the answer", || shell.written().len() > before);
    }

    pub fn shell(&self, n: usize) -> FakePty {
        self.pty.opened()[n].clone()
    }

    pub fn terminals(&self) -> Arc<Terminals> {
        self.state().terminals.clone()
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.data_dir().join("logs/core.log")).unwrap_or_default()
    }
}

impl Deref for TestCore {
    type Target = PartCore<TerminalsState, Hooks>;

    fn deref(&self) -> &PartCore<TerminalsState, Hooks> {
        &self.core
    }
}

impl DerefMut for TestCore {
    fn deref_mut(&mut self) -> &mut PartCore<TerminalsState, Hooks> {
        &mut self.core
    }
}

pub fn new(cwd: &Path) -> Value {
    json!({ "shell": "powershell", "cwd": cwd })
}

pub fn id(terminal: &Value) -> &str {
    terminal["id"].as_str().unwrap()
}

pub fn path_of(terminal: &Value) -> String {
    format!("{TERMINALS}/{}", id(terminal))
}

pub fn from_a_hub(c: &TestCore, method: &str, path: &str, launch: &str, body: Value) -> Resp {
    let bearer = c.bearer();
    let headers = [
        ("Authorization", bearer.as_str()),
        ("X-Alweice-Via", "browser"),
        ("X-Alweice-Launch", launch),
        JSON,
    ];
    c.req(method, path, &headers, Some(&body.to_string()))
}
