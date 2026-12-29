//! `/api/transfers` (PRD-39 I11): who may use it, and the plans it refuses before it asks a machine
//! anything. A is this machine, signed in with a cookie; B is another core in this process, A's
//! machine `m1`.

#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::Path;

use common::live::PASSWORD;
use common::machines::{browser, connect_route, connect_to};
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

const ID: &str = "01JF0000000000000000000000";

/// A core with the password set, so a browser can sign in.
fn core() -> TestCore {
    let c = common::start();
    c.set_password(PASSWORD);
    c
}

/// Every route, with a body a browser could send.
fn routes(plan: &Value) -> Vec<(&'static str, String, Option<String>)> {
    vec![
        ("GET", "/api/transfers".into(), None),
        (
            "POST",
            "/api/transfers".into(),
            Some(json!({"plan": ID}).to_string()),
        ),
        ("POST", "/api/transfers/plan".into(), Some(plan.to_string())),
        ("POST", "/api/transfers/clear".into(), Some("{}".into())),
        (
            "POST",
            format!("/api/transfers/{ID}/cancel"),
            Some("{}".into()),
        ),
        ("GET", format!("/api/transfers/{ID}/results"), None),
    ]
}

fn with(
    c: &TestCore,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
    let mut all = headers.to_vec();
    if method != "GET" {
        all.push(JSON);
    }
    c.req(method, path, &all, body)
}

// ---- V15 ----

#[test]
fn only_a_signed_in_browser_may_use_the_transfers() {
    let a = core();
    let b = common::start();
    connect_to(&a, "m1", &b);
    let src = a.home().join("data");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "a").unwrap();
    let dest = b.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let plan = json!({"op": "move", "from": "local", "paths": [s(&src)], "to": "m1",
                      "dest": s(&dest)});
    let bearer = a.bearer();
    for (method, path, body) in routes(&plan) {
        let token = [("Authorization", bearer.as_str())];
        let r = with(&a, method, &path, &token, body.as_deref());
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "BROWSER_ONLY"),
            "{path}"
        );
        // What another hub's forwarding adds for a browser is taken from a token's holder too.
        let forwarded = [
            ("Authorization", bearer.as_str()),
            ("x-alweice-via", "browser"),
        ];
        let r = with(&a, method, &path, &forwarded, body.as_deref());
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "BROWSER_ONLY"),
            "{path}"
        );
        let r = with(&a, method, &path, &[], body.as_deref());
        assert_eq!(r.status, 401, "{path}: {}", r.body);
    }
    let cookie = sign_in(&a);
    let r = browser(&a, &cookie, "GET", "/api/transfers", None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["transfers"], json!([]));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert!(src.join("a.txt").is_file());
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
}

#[test]
fn a_locked_browser_gets_423() {
    let a = core();
    let cookie = sign_in(&a);
    let r = browser(&a, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let plan = json!({"op": "copy", "from": "local", "paths": ["/x"], "to": "m1", "dest": "/y"});
    for (method, path, body) in routes(&plan) {
        let r = browser(&a, &cookie, method, &path, body.as_deref());
        assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"), "{path}");
    }
}

/// A signed in, B its machine `m1`.
struct Two {
    a: TestCore,
    b: TestCore,
    cookie: String,
}

fn two() -> Two {
    let a = core();
    let b = core();
    connect_to(&a, "m1", &b);
    let cookie = sign_in(&a);
    Two { a, b, cookie }
}

impl Two {
    fn post(&self, path: &str, body: &Value) -> Resp {
        browser(&self.a, &self.cookie, "POST", path, Some(&body.to_string()))
    }

    /// `<A home>/data` with `a.txt` and `sub/b.bin`; `<B home>/in`, empty.
    fn data(&self) -> (String, String) {
        let src = self.a.home().join("data");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), "aaa").unwrap();
        fs::write(src.join("sub").join("b.bin"), "bbbbb").unwrap();
        let dest = self.b.home().join("in");
        fs::create_dir_all(&dest).unwrap();
        (s(&src), s(&dest))
    }
}

fn assert_code(r: &Resp, status: u16, code: &str) {
    assert_eq!((r.status, r.code().as_str()), (status, code), "{}", r.body);
}

// ---- V6 ----

#[test]
fn a_machine_that_cannot_be_used_is_refused() {
    let t = two();
    let (src, dest) = t.data();
    connect_route(&t.a, "m2", hub_machines::machines::Route::Offline);
    connect_route(&t.a, "m3", hub_machines::machines::Route::Incompatible);
    let to =
        |m: &str| json!({"op": "copy", "from": "local", "paths": [src], "to": m, "dest": dest});
    let r = t.post("/api/transfers/plan", &to("m2"));
    assert_code(&r, 409, "MACHINE_UNAVAILABLE");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("m2")
    );
    let r = t.post("/api/transfers/plan", &to("m3"));
    assert_code(&r, 409, "MACHINE_INCOMPATIBLE");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("m3")
    );
    let r = t.post("/api/transfers/plan", &to("local"));
    assert_code(&r, 400, "BAD_REQUEST");
    let r = t.post("/api/transfers/plan", &to("nope"));
    assert_code(&r, 404, "MACHINE_NOT_FOUND");
    let mut bad_op = to("m1");
    bad_op["op"] = json!("link");
    let r = t.post("/api/transfers/plan", &bad_op);
    assert_code(&r, 400, "BAD_REQUEST");
}
