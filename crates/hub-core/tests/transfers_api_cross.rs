#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::live::PASSWORD;
use common::machines::{browser, connect_to};
use common::{Resp, TestCore, sign_in};
use serde_json::{Value, json};

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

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

    fn get(&self, path: &str) -> Resp {
        browser(&self.a, &self.cookie, "GET", path, None)
    }

    fn data(&self) -> (String, String) {
        let src = self.a.home().join("data");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), "aaa").unwrap();
        fs::write(src.join("sub").join("b.bin"), "bbbbb").unwrap();
        let dest = self.b.home().join("in");
        fs::create_dir_all(&dest).unwrap();
        (s(&src), s(&dest))
    }

    fn plan(&self, op: &str, paths: &[&str], dest: &str) -> Resp {
        self.post(
            "/api/transfers/plan",
            &json!({"op": op, "from": "local", "paths": paths, "to": "m1", "dest": dest}),
        )
    }
}

fn assert_code(r: &Resp, status: u16, code: &str) {
    assert_eq!((r.status, r.code().as_str()), (status, code), "{}", r.body);
}

impl Two {
    fn listed(&self) -> Vec<Value> {
        let r = self.get("/api/transfers");
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["transfers"].as_array().unwrap().clone()
    }

    fn ended(&self, id: &str, secs: u64) -> Value {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            let found = self.listed().into_iter().find(|t| t["id"] == id).unwrap();
            if !found["ended"].is_null() {
                return found;
            }
            assert!(Instant::now() < until, "{found}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn read_tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found: Vec<(String, Vec<u8>)> = common::files_under(dir)
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| {
            let rel = p
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (rel, fs::read(&p).unwrap())
        })
        .collect();
    found.sort();
    found
}

#[test]
fn a_planned_transfer_starts_and_ends() {
    let t = two();
    let (src, dest) = t.data();
    let r = t.plan("copy", &[&src], &dest);
    let plan = r.json()["plan"].clone();
    let r = t.post("/api/transfers", &json!({"plan": plan}));
    assert_eq!(r.status, 200, "{}", r.body);
    let transfer = r.json()["transfer"].clone();
    let mut keys: Vec<&str> = transfer
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "at",
            "bytes",
            "count",
            "dest",
            "doneBytes",
            "doneFiles",
            "ended",
            "eta",
            "failed",
            "files",
            "from",
            "id",
            "name",
            "op",
            "speed",
            "state",
            "to",
            "wait"
        ]
    );
    assert_eq!(transfer["id"], plan);
    assert!(
        ["queued", "running"].contains(&transfer["state"].as_str().unwrap()),
        "{transfer}"
    );
    assert_eq!(
        (
            &transfer["op"],
            &transfer["from"],
            &transfer["to"],
            &transfer["name"]
        ),
        (
            &json!("copy"),
            &json!("local"),
            &json!("m1"),
            &json!("data")
        )
    );
    assert_eq!(
        (transfer["files"].as_i64(), transfer["bytes"].as_i64()),
        (Some(2), Some(8))
    );
    let done = t.ended(plan.as_str().unwrap(), 60);
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["doneFiles"], 2);
    assert_eq!(
        read_tree(&Path::new(&dest).join("data")),
        read_tree(Path::new(&src))
    );
    let r = t.post("/api/transfers", &json!({"plan": plan}));
    assert_code(&r, 404, "PLAN_GONE");
}
