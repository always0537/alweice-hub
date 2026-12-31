#![cfg(feature = "test-hooks")]

mod common;

use std::sync::Arc;

use common::live::{PASSWORD, wait_until};
use common::machines::{browser, connect_to};
use common::{Resp, TestCore, origin, sign_in};
use hub_base::testing::try_connect_at;
use hub_platform::pty::FakePty;
use hub_terminals::testing::Viewer;
use serde_json::{Value, json};

const TERMINALS: &str = "/api/machines/m1/api/terminals";

struct Hubs {
    a: TestCore,
    b: TestCore,
    cookie: String,
}

fn hubs() -> Hubs {
    let [a, b] = [TestCore::start(&[]), TestCore::start(&[])];
    a.set_password(PASSWORD);
    b.set_password(PASSWORD);
    connect_to(&a, "m1", &b);
    let cookie = sign_in(&a);
    Hubs { a, b, cookie }
}

fn socket_of(terminal: &Value) -> String {
    format!("{TERMINALS}/{}/socket", terminal["id"].as_str().unwrap())
}

impl Hubs {
    fn ask(&self, method: &str, path: &str, body: Value) -> Resp {
        browser(&self.a, &self.cookie, method, path, Some(&body.to_string()))
    }

    fn create(&self) -> Value {
        let body = json!({ "shell": "cmd", "cwd": self.b.home() });
        let r = self.ask("POST", TERMINALS, body);
        assert_eq!(r.status, 201, "{}", r.body);
        r.json()
    }

    fn shell(&self) -> FakePty {
        self.b.pty.opened()[0].clone()
    }

    fn watch(&self, terminal: &Value) -> Viewer {
        Viewer::open_at(&self.a, &socket_of(terminal), &[("Cookie", &self.cookie)])
    }

    fn uses_of_b(&self) -> usize {
        Arc::strong_count(&self.b.terminals())
    }
}

fn refused(c: &TestCore, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let (status, body) = try_connect_at(c, path, headers).err().unwrap();
    let body: Value = serde_json::from_str(&body).unwrap();
    (status, body["error"]["code"].as_str().unwrap().to_string())
}

#[test]
fn only_a_browser_here_reaches_it() {
    let hubs = hubs();
    let path = socket_of(&hubs.create());
    let unused = hubs.uses_of_b();
    let bearer = hubs.a.bearer();
    let own = origin(&hubs.a);
    let with_token = [
        ("Authorization", bearer.as_str()),
        ("X-Alweice-Via", "browser"),
        ("Origin", own.as_str()),
    ];
    let elsewhere = [
        ("Cookie", hubs.cookie.as_str()),
        ("Origin", "https://evil.example"),
    ];
    for (headers, status, code) in [
        (&[][..], 401, "UNAUTHORIZED"),
        (&with_token, 403, "BROWSER_ONLY"),
        (&elsewhere, 403, "CROSS_SITE"),
    ] {
        let found = refused(&hubs.a, &path, headers);
        assert_eq!(found, (status, code.to_string()));
        assert_eq!(hubs.uses_of_b(), unused);
    }
}

#[test]
fn locking_here_closes_it() {
    let secret = b"after the lock";
    for (path, code) in [("/api/lock", 4423), ("/api/auth/logout", 4401)] {
        let hubs = hubs();
        let terminal = hubs.create();
        let unused = hubs.uses_of_b();
        let mut viewer = hubs.watch(&terminal);
        viewer.page();
        assert!(hubs.uses_of_b() > unused);
        let r = hubs.ask("POST", path, json!({}));
        assert_eq!(r.status, 204, "{}", r.body);
        wait_until("the remote's socket to close", || {
            hubs.uses_of_b() == unused
        });
        hubs.shell().print(secret);
        assert_eq!(viewer.closed(), (code, vec![]));
    }

    let mut hubs = hubs();
    let terminal = hubs.create();
    let unused = hubs.uses_of_b();
    let mut viewer = hubs.watch(&terminal);
    viewer.page();
    let closed = std::thread::spawn(move || viewer.closed().0);
    hubs.a.stop();
    assert_eq!(closed.join().unwrap(), 1001);
    wait_until("the remote's socket to close", || {
        hubs.uses_of_b() == unused
    });
}
