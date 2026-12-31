#![cfg(feature = "test-hooks")]

mod common;

use common::live::{PASSWORD, wait_until};
use common::machines::{browser, connect_route, connect_to, route_to};
use common::remote::ok_remote;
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

    fn watch_once_nobody_else_does(&self, terminal: &Value) -> Viewer {
        let mut alone = None;
        wait_until("the remote's socket to be closed", || {
            let mut viewer = self.watch(terminal);
            viewer.size(90, 25);
            let page = viewer.page();
            if (page.cols, page.rows) == (90, 25) {
                alone = Some(viewer);
            } else {
                viewer.leave();
            }
            alone.is_some()
        });
        alone.unwrap()
    }
}

fn refused(c: &TestCore, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let (status, body) = try_connect_at(c, path, headers).err().unwrap();
    let body: Value = serde_json::from_str(&body).unwrap();
    (status, body["error"]["code"].as_str().unwrap().to_string())
}

fn list(c: &TestCore, cookie: &str, path: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", path, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["terminals"].as_array().unwrap().clone()
}

#[test]
fn a_terminal_started_from_here_is_ours() {
    let hubs = hubs();
    let body = json!({ "shell": "cmd", "cwd": hubs.b.home() });
    let r = hubs.ask("POST", TERMINALS, body);
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(r.header("x-alweice-launch"), None);
    let terminal = r.json();

    let mut viewer = hubs.watch(&terminal);
    viewer.size(100, 30);
    let page = viewer.page();
    assert_eq!((page.cols, page.rows, page.mine), (100, 30, true));
    viewer.type_in("dir\r");
    wait_until("the input", || hubs.shell().written() == b"dir\r");
    hubs.shell().print(b"output");
    assert_eq!(viewer.output(6), b"output");
    assert!(hubs.a.pty.opened().is_empty());

    let own = hubs.ask("GET", "/api/launches", json!({})).json();
    let on_b = list(&hubs.b, &sign_in(&hubs.b), "/api/terminals");
    assert_eq!(own["owners"], json!([on_b[0]["owner"]]));
    assert_eq!(list(&hubs.a, &hubs.cookie, TERMINALS), on_b);
}

#[test]
fn only_one_hub_types() {
    let hubs = hubs();
    let terminal = hubs.create();
    let take_over = |c: &TestCore, cookie: &str, terminals: &str| {
        let path = format!("{terminals}/{}/take-over", terminal["id"].as_str().unwrap());
        let r = browser(c, cookie, "POST", &path, Some("{}"));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.header("x-alweice-launch"), None);
    };
    let mut before = hubs.watch(&terminal);
    before.size(80, 24);
    assert!(before.page().mine);
    take_over(&hubs.b, &sign_in(&hubs.b), "/api/terminals");
    assert_eq!(before.closed().0, 4410);

    let mut watching = hubs.watch(&terminal);
    assert!(!watching.page().mine);
    watching.type_in("lost");
    hubs.shell().print(b"read");
    assert_eq!(watching.output(4), b"read");

    take_over(&hubs.a, &hubs.cookie, TERMINALS);
    assert_eq!(watching.closed().0, 4410);
    let mut again = hubs.watch(&terminal);
    again.size(80, 24);
    assert!(again.page().mine);
    again.type_in("typed");
    wait_until("the input", || !hubs.shell().written().is_empty());
    assert_eq!(hubs.shell().written(), b"typed");
}

#[test]
fn only_a_browser_here_reaches_it() {
    let a = TestCore::start(&[]);
    a.set_password(PASSWORD);
    let cookie = sign_in(&a);
    let fake = ok_remote(&a);
    connect_route(&a, "m1", route_to(fake.port, &fake.token));
    let path = format!("{TERMINALS}/T1/socket");
    let reached = || fake.seen_at("/api/terminals/T1/socket").len();
    let bearer = a.bearer();
    let own = origin(&a);
    let with_token = [
        ("Authorization", bearer.as_str()),
        ("X-Alweice-Via", "browser"),
        ("Origin", own.as_str()),
    ];
    let elsewhere = [
        ("Cookie", cookie.as_str()),
        ("Origin", "https://evil.example"),
    ];
    for (headers, status, code) in [
        (&[][..], 401, "UNAUTHORIZED"),
        (&with_token, 403, "BROWSER_ONLY"),
        (&elsewhere, 403, "CROSS_SITE"),
    ] {
        assert_eq!(refused(&a, &path, headers), (status, code.to_string()));
    }
    assert_eq!(reached(), 0);

    let signed_in = [("Cookie", cookie.as_str()), ("Origin", own.as_str())];
    let _socket = try_connect_at(&a, &path, &signed_in).unwrap();
    wait_until("the request of a browser", || reached() == 1);
}

#[test]
fn locking_here_closes_it() {
    let secret = b"after the lock";
    for (path, code) in [("/api/lock", 4423), ("/api/auth/logout", 4401)] {
        let mut hubs = hubs();
        let terminal = hubs.create();
        let mut viewer = hubs.watch(&terminal);
        viewer.size(100, 30);
        viewer.page();
        let r = hubs.ask("POST", path, json!({}));
        assert_eq!(r.status, 204, "{}", r.body);
        hubs.cookie = sign_in(&hubs.a);
        let mut next = hubs.watch_once_nobody_else_does(&terminal);
        hubs.shell().print(secret);
        assert_eq!(next.output(secret.len()), secret);
        assert_eq!(viewer.closed(), (code, vec![]));
    }

    let mut hubs = hubs();
    let terminal = hubs.create();
    let mut viewer = hubs.watch(&terminal);
    viewer.size(100, 30);
    viewer.page();
    let closed = std::thread::spawn(move || viewer.closed().0);
    hubs.a.stop();
    assert_eq!(closed.join().unwrap(), 1001);
    hubs.a.restart();
    hubs.cookie = sign_in(&hubs.a);
    connect_to(&hubs.a, "m1", &hubs.b);
    hubs.watch_once_nobody_else_does(&terminal);
}
