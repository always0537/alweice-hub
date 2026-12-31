#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Core, DataDir, hub_at, put_installed, sidecar, text};
use hub_client::testing::fake_release::FakeRelease;

struct Setup {
    core: Core,
    exe: PathBuf,
    d: DataDir,
}

impl Setup {
    fn start(sidecars: &[(&str, &str)], before: impl FnOnce(&DataDir, &Path)) -> Setup {
        let d = DataDir::new();
        let exe = put_installed(&d.path(), Some("0.0.1"));
        fs::write(d.path().join("bin").join("VERSION"), "0.0.1\n").unwrap();
        for (ending, contents) in sidecars {
            fs::write(sidecar(&exe, ending), contents).unwrap();
        }
        before(&d, &exe);
        let web = d.dir.path().join("no-web");
        let web = web.to_str().unwrap();
        let core = Core::start(hub_at(
            &exe,
            &d.path(),
            &["serve", "--port", "0", "--web-dir", web],
        ));
        Setup { core, exe, d }
    }

    fn update_file(&self) -> PathBuf {
        self.d.path().join("update.json")
    }

    fn log(&self) -> String {
        fs::read_to_string(self.d.path().join("logs").join("core.log")).unwrap_or_default()
    }
}

fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn latest_in(file: &Path) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    value["latest"].as_str().map(str::to_string)
}

#[test]
fn a_stuck_check_does_not_block_the_api_or_status() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!(
        "http://127.0.0.1:{}/latest.json",
        listener.local_addr().unwrap().port()
    );
    let s = Setup::start(
        &[("test-latest-url", &url), ("test-check-delay", "0")],
        |_, _| {},
    );
    let mut held = None;
    assert!(
        wait_for(Duration::from_secs(10), || {
            held = listener.accept().ok();
            held.is_some()
        }),
        "the check never connected"
    );

    let token = fs::read_to_string(s.d.path().join("token")).unwrap();
    let auth = format!("Bearer {}", token.trim());
    let began = Instant::now();
    let resp = common::http(
        s.core.port,
        "GET",
        "/api/hub",
        &[("Authorization", &auth)],
        None,
    );
    assert_eq!(resp.status, 200, "{}", resp.body);
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );

    let began = Instant::now();
    let mut status = hub_at(&s.exe, &s.d.path(), &["status"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut code = None;
    let ended = wait_for(Duration::from_secs(5), || {
        code = status.try_wait().unwrap();
        code.is_some()
    });
    if !ended {
        let _ = status.kill();
    }
    assert!(ended, "status still running after {:?}", began.elapsed());
    assert!(code.unwrap().success());
    drop(held);
}

fn sign_in(s: &Setup) -> String {
    const PASSWORD: &str = "correct horse battery";
    let set = common::password_set(&s.d.path(), &format!("{PASSWORD}\n{PASSWORD}\n"));
    assert!(set.status.success(), "{}", text(&set.stderr));
    let r = common::http(
        s.core.port,
        "POST",
        "/api/auth/login",
        &[("Content-Type", "application/json")],
        Some(&serde_json::json!({ "password": PASSWORD }).to_string()),
    );
    let set = r.headers("set-cookie");
    assert!(!set.is_empty(), "{} {}", r.status, r.body);
    set[0].split(';').next().unwrap().to_string()
}

fn check_now(s: &Setup, cookie: &str) {
    let headers = [("Content-Type", "application/json"), ("Cookie", cookie)];
    let r = common::http(
        s.core.port,
        "POST",
        "/api/update/check",
        &headers,
        Some("{}"),
    );
    assert_eq!(r.status, 204, "{}", r.body);
}

fn latest_listed(s: &Setup, cookie: &str) -> serde_json::Value {
    let headers = [("Cookie", cookie)];
    let r = common::http(s.core.port, "GET", "/api/machines", &headers, None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["latest"].clone()
}

#[test]
fn a_check_asked_for_finds_a_release_made_since_the_last_one() {
    let server = FakeRelease::start();
    server.put_latest("0.4.0");
    let s = Setup::start(
        &[
            ("test-latest-url", &server.latest_url()),
            ("test-check-delay", "0"),
        ],
        |_, _| {},
    );
    assert!(
        wait_for(Duration::from_secs(10), || latest_in(&s.update_file())
            .as_deref()
            == Some("0.4.0")),
        "no update.json; log: {}",
        s.log()
    );
    let cookie = sign_in(&s);
    server.put_latest("0.5.0");
    assert_eq!(latest_listed(&s, &cookie), "0.4.0");
    check_now(&s, &cookie);
    assert_eq!(latest_listed(&s, &cookie), "0.5.0");
}
