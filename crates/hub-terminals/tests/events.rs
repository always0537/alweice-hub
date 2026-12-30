#![cfg(feature = "testing")]

mod common;

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::*;
use hub_platform::pty::{Opened, Pty};
use hub_terminals::Hooks;
use serde_json::{Value, json};

struct Looked {
    pty: Arc<dyn Pty>,
    looks: Arc<AtomicUsize>,
    found: &'static [u8],
}

impl Pty for Looked {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        self.pty.resize(cols, rows)
    }

    fn programs(&self) -> io::Result<Vec<Program>> {
        let look = self.looks.fetch_add(1, Ordering::SeqCst);
        Ok(match self.found.get(look) {
            Some(b'1') => vec![Program {
                pid: 7,
                name: "node.exe".to_string(),
            }],
            _ => Vec::new(),
        })
    }

    fn end(&self) -> io::Result<()> {
        self.pty.end()
    }

    fn wait(&self) -> io::Result<()> {
        self.pty.wait()
    }
}

fn start_finding(found: &'static str) -> (TestCore, Arc<AtomicUsize>) {
    let (pty, looks) = (FakePtyHost::default(), Arc::<AtomicUsize>::default());
    let counted = looks.clone();
    let host = Changed(pty.clone(), move |opened: Opened| Opened {
        pty: Arc::new(Looked {
            pty: opened.pty,
            looks: counted.clone(),
            found: found.as_bytes(),
        }),
        ..opened
    });
    let hooks = Hooks {
        busy_every: Some(Duration::from_millis(20)),
        ..Hooks::default()
    };
    (start_with(pty, Arc::new(host), hooks), looks)
}

fn wait_for_looks(looks: &AtomicUsize, count: usize) {
    wait_until("the looks", || looks.load(Ordering::SeqCst) > count);
}

fn busy_told(c: &TestCore) -> Vec<Value> {
    let events = c.events().into_iter();
    let patches = events.filter(|event| event["type"] == "terminal.patch");
    let data = patches.map(|mut event| event["data"].take());
    data.filter(|data| data.get("busy").is_some()).collect()
}

#[test]
fn busy_changes_after_two_looks_the_same() {
    let once = "0101010";
    let (c, looks) = start_finding(once);
    let terminal = c.create(&c.work("work"));
    wait_for_looks(&looks, once.len() + 2);
    assert_eq!(busy_told(&c), Vec::<Value>::new());
    assert_eq!(c.find(id(&terminal))["busy"], false);

    let to_the_end = "0110101111";
    let (c, looks) = start_finding(to_the_end);
    let terminal = c.create(&c.work("work"));
    wait_for_looks(&looks, to_the_end.len() + 3);
    let told = [true, false].map(|busy| json!({ "id": terminal["id"], "busy": busy }));
    assert_eq!(busy_told(&c), told);
    assert_eq!(c.find(id(&terminal))["busy"], false);
}

#[test]
fn a_busy_terminal_says_so_until_it_ends() {
    let (c, looks) = start_finding(ALWAYS);
    let terminal = c.create(&c.work("work"));
    wait_until("busy", || c.find(id(&terminal))["busy"] == true);
    c.shell(0).exit();
    assert_eq!(c.wait_for_end(id(&terminal))["busy"], false);
    let before = looks.load(Ordering::SeqCst);
    c.create(&c.work("work"));
    wait_for_looks(&looks, before + 3);
    let told = busy_told(&c);
    assert_eq!(told[0], json!({ "id": terminal["id"], "busy": true }));
    assert!(told[1..].iter().all(|data| data["id"] != terminal["id"]));
}

const ALWAYS: &str = "1111111111111111111111111111111111111111111111111111111111111111";

#[test]
fn every_change_is_told() {
    let c = start();
    let work = c.work("work");
    let terminal = c.create(&work);
    let path = path_of(&terminal);
    let kind = || c.find(id(&terminal))["folder"]["kind"].clone();
    wait_until("the folder", || kind() == "plain");
    hub_folders::testing::init(&work);
    wait_until("the repo", || kind() == "main");
    for body in [
        json!({ "name": "dev" }),
        json!({ "name": "dev" }),
        json!({ "pinned": true }),
        json!({ "pinned": true }),
    ] {
        assert_eq!(c.ask("PATCH", &path, body).status, 200);
    }
    let own = c.ask("POST", &format!("{path}/take-over"), json!({}));
    assert_eq!(own.status, 200);
    let taken = from_a_hub(&c, "POST", &format!("{path}/take-over"), "", json!({}));
    assert_eq!(taken.status, 200);
    c.shell(0).exit();
    let ended = c.wait_for_end(id(&terminal));
    let started = c.ask("POST", &format!("{path}/start"), json!({}));
    assert_eq!(started.status, 200);
    let r = browser(&c, &c.cookie, "DELETE", &path, None);
    assert_eq!(r.status, 204);

    let events = c.events();
    assert!(events.iter().all(|event| event["session"].is_null()));
    let (patches, changes): (Vec<_>, Vec<_>) = events
        .into_iter()
        .partition(|event| event["type"] == "terminal.patch");
    let kinds: Vec<_> = changes
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    let mut expected = vec!["terminal.updated"; 7];
    expected[0] = "terminal.added";
    expected[6] = "terminal.removed";
    assert_eq!(kinds, expected);
    let data: Vec<_> = changes.iter().map(|e| &e["data"]).collect();
    assert_eq!(data[0]["id"], terminal["id"]);
    assert_eq!(data[1]["name"], "dev");
    assert_eq!(data[2]["pinnedAt"], START);
    assert_eq!(data[3], &taken.json());
    assert_eq!(data[4], &ended);
    assert_eq!(data[5], &started.json());
    assert_eq!(data[6], &json!({ "id": terminal["id"] }));
    let repo = patches.last().unwrap()["data"].clone();
    assert_eq!(repo.as_object().unwrap().len(), 2);
    assert_eq!(repo["id"], terminal["id"]);
    assert_eq!(repo["folder"]["kind"], "main");
}
