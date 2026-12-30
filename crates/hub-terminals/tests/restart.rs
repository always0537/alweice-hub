#![cfg(feature = "testing")]

mod common;

use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use hub_platform::pty::{Opened, Pty};
use hub_terminals::Hooks;
use serde_json::{Value, json};

const HUB_STOP_LIMIT: Duration = Duration::from_secs(4);

fn shut_down(c: &TestCore) {
    c.rt.block_on(c.terminals().shutdown());
}

fn reasons_kept(c: &TestCore) -> Vec<Option<String>> {
    let db = c.db();
    let mut rows = db.prepare("SELECT end_reason FROM terminals").unwrap();
    let reasons = rows.query_map([], |row| row.get(0)).unwrap();
    reasons.map(Result::unwrap).collect()
}

fn is_the_same_after_a_restart(stop: impl Fn(&TestCore, &str)) {
    let mut c = start();
    let terminal = c.create(&c.work("work"));
    let path = path_of(&terminal);
    for body in [json!({ "name": "dev" }), json!({ "pinned": true })] {
        assert_eq!(c.ask("PATCH", &path, body).status, 200);
    }
    wait_until("the folder", || {
        c.find(id(&terminal))["folder"]["kind"] == "plain"
    });
    let mut expected = c.find(id(&terminal));
    stop(&c, id(&terminal));
    c.stop();
    let typed = "UPDATE terminals SET last_typed_at = 5";
    c.db().execute(typed, []).unwrap();
    c.restart();

    expected["state"] = json!("ended");
    expected["endReason"] = json!("hub-stopped");
    expected["owner"] = Value::Null;
    expected["lastTypedAt"] = json!(5);
    assert_eq!(c.list(), [expected]);
    let r = c.ask("POST", &format!("{path}/start"), json!({}));
    assert_eq!((r.status, &r.json()["lastTypedAt"]), (200, &json!(5)));
}

#[test]
fn terminals_are_ended_after_a_restart() {
    is_the_same_after_a_restart(|c, id| {
        shut_down(c);
        c.wait_for_end(id);
    });
    is_the_same_after_a_restart(|_, _| {});
}

struct Endless(Arc<dyn Pty>);

impl Pty for Endless {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        self.0.resize(cols, rows)
    }

    fn programs(&self) -> io::Result<Vec<Program>> {
        self.0.programs()
    }

    fn end(&self) -> io::Result<()> {
        let ended = self.0.end();
        if ended.is_err() {
            std::thread::sleep(2 * HUB_STOP_LIMIT);
        }
        ended
    }

    fn wait(&self) -> io::Result<()> {
        self.0.wait()
    }
}

#[test]
fn stopping_ends_every_terminal() {
    let pty = FakePtyHost::default();
    let host = Changed(pty.clone(), |opened: Opened| Opened {
        pty: Arc::new(Endless(opened.pty)),
        ..opened
    });
    let c = start_with(pty, Arc::new(host), Hooks::default());
    let work = c.work("work");
    let terminals = [(); 3].map(|()| c.create(&work));
    c.shell(1).refuse_to_end(true);
    let before = Instant::now();
    shut_down(&c);
    let took = before.elapsed();
    assert!(took < HUB_STOP_LIMIT, "{took:?}");

    let ends = c.pty.opened().iter().map(FakePty::ends).collect::<Vec<_>>();
    assert_eq!(ends, [1, 1, 1]);
    let hub_stopped = Some("hub-stopped".to_string());
    assert_eq!(reasons_kept(&c), vec![hub_stopped; 3]);
    for n in [0, 2] {
        let ended = c.wait_for_end(id(&terminals[n]));
        assert_eq!(ended["endReason"], "hub-stopped");
    }

    c.shell(1).set_programs(vec![Program {
        pid: 7,
        name: "node.exe".to_string(),
    }]);
    c.shell(1).exit();
    let left = c.wait_for_end(id(&terminals[1]));
    assert_eq!(left["endReason"], "hub-stopped");
    let r = browser(&c, &c.cookie, "DELETE", &path_of(&left), None);
    assert_eq!((r.status, r.code().as_str()), (409, "TERMINAL_BUSY"));

    let r = c.ask("POST", TERMINALS, new(&work));
    let message = "Couldn't start the shell: the Hub is stopping";
    assert_error(&r, 422, "TERMINAL_START_FAILED", message);
    assert_eq!(c.pty.opened().len(), 3);
}

#[test]
fn nothing_holds_the_database_once_the_terminals_have_stopped() {
    let pty = FakePtyHost::default();
    let hooks = Hooks {
        busy_every: Some(Duration::from_secs(60 * 60)),
    };
    let c = start_with(pty.clone(), Arc::new(pty), hooks);
    let terminals = c.terminals();
    let without_requests = Arc::strong_count(&terminals);
    let work = c.work("work");
    for _ in 0..5 {
        c.create(&work);
    }
    wait_until("the requests to be over", || {
        Arc::strong_count(&terminals) <= without_requests
    });
    for _ in 0..200 {
        c.rt.block_on(terminals.shutdown());
        assert!(Arc::strong_count(&terminals) <= without_requests);
    }
    assert!(c.list().iter().all(|t| t["endReason"] == "hub-stopped"));
}
