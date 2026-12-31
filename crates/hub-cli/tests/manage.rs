mod common;

use std::fs;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::{DataDir, free_port, hub, read_core_json, text};

fn status_json(d: &DataDir) -> serde_json::Value {
    let out = d.run(&["status", "--json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    serde_json::from_str(text(&out.stdout).trim()).unwrap()
}

fn set_port(d: &DataDir, port: u16) {
    let out = d.run(&["config", "set", "port", &port.to_string()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
}

fn start(d: &DataDir) -> std::process::Output {
    hub(&d.path(), &["start"]).output().unwrap()
}

#[test]
fn start_status_and_stop() {
    let d = DataDir::new();
    let port = free_port();
    set_port(&d, port);
    let other = free_port();

    let s = status_json(&d);
    assert_eq!(s["running"], false);
    assert_eq!(s["pid"], serde_json::Value::Null);
    assert_eq!(s["port"], port);

    let started = Instant::now();
    let out = hub(&d.path(), &["start"])
        .env("HUB_PORT", other.to_string())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(
        text(&out.stdout),
        format!("Alweice Hub is running at http://127.0.0.1:{port}/.\n")
    );
    let core = read_core_json(&d.path()).unwrap();
    assert_eq!(core["port"], port);
    let pid = core["pid"].as_u64().unwrap();

    let s = status_json(&d);
    assert_eq!(s["running"], true);
    assert_eq!(s["pid"], pid);
    assert_eq!(s["runningVersion"], env!("CARGO_PKG_VERSION"));
    assert_eq!(s["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(s["api"], hub_client::API_VERSION);
    assert_eq!(s["port"], port);
    assert_eq!(s["autostart"], false);
    assert_eq!(s["webInstalled"], false);
    let out = d.run(&["status"]);
    assert!(
        text(&out.stdout).contains(&format!(
            "Running: yes, pid {pid}, version {}\nPort: {port}\n",
            env!("CARGO_PKG_VERSION")
        )),
        "{}",
        text(&out.stdout)
    );

    let out = start(&d);
    assert!(out.status.success());
    assert_eq!(
        text(&out.stdout),
        format!("Alweice Hub is already running at http://127.0.0.1:{port}/.\n")
    );
    assert_eq!(read_core_json(&d.path()).unwrap()["pid"], pid);

    set_port(&d, other);
    assert_eq!(read_core_json(&d.path()).unwrap()["port"], port);
    assert_eq!(
        common::http(port, "GET", "/api/auth/state", &[], None).status,
        200
    );

    let started = Instant::now();
    let out = d.run(&["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Stopped.\n");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(read_core_json(&d.path()).is_none());
    assert!(!hub_platform::native().is_alive(pid as u32));

    let out = d.run(&["stop"]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "Alweice Hub is not running.\n");
    assert_eq!(status_json(&d)["running"], false);
}

#[test]
fn start_on_a_used_port_says_how_to_pick_another() {
    let d = DataDir::new();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    set_port(&d, port);
    let out = start(&d);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        format!("Port {port} is in use. Use alweice-hub config set port <port> to pick another.")
    );
    assert!(read_core_json(&d.path()).is_none());
}

fn login_code(port: u16, host: Option<&str>, origin: &str) -> (u16, String) {
    let mut headers = vec![("Content-Type", "application/json"), ("Origin", origin)];
    if let Some(h) = host {
        headers.push(("Host", h));
    }
    let r = common::http(
        port,
        "POST",
        "/api/auth/login",
        &headers,
        Some(r#"{"password":"x"}"#),
    );
    let code = r.json()["error"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("{} {}", r.status, r.body))
        .to_string();
    (r.status, code)
}

#[test]
fn proxy_origins_take_effect_on_restart() {
    let d = DataDir::new();
    let port = free_port();
    set_port(&d, port);
    for origin in ["https://a.example.ts.net", "http://b.lan:8080"] {
        let out = d.run(&["config", "add", "proxy-origins", origin]);
        assert!(out.status.success(), "{}", text(&out.stderr));
    }
    let out = start(&d);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let a = (Some("a.example.ts.net"), "https://a.example.ts.net");
    let b = (Some("b.lan:8080"), "http://b.lan:8080");
    assert_eq!(login_code(port, a.0, a.1), (403, "NO_PASSWORD".to_string()));
    assert_eq!(login_code(port, b.0, b.1), (403, "NO_PASSWORD".to_string()));

    let restart = |origin: &str| {
        let out = d.run(&["config", "remove", "proxy-origins", origin]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let out = d.run(&["restart"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
    };
    restart("https://a.example.ts.net");
    assert_eq!(login_code(port, a.0, a.1), (421, "BAD_HOST".to_string()));
    assert_eq!(login_code(port, None, a.1), (403, "CROSS_SITE".to_string()));
    assert_eq!(login_code(port, b.0, b.1), (403, "NO_PASSWORD".to_string()));

    restart("http://b.lan:8080");
    assert_eq!(login_code(port, b.0, b.1), (421, "BAD_HOST".to_string()));
    assert_eq!(login_code(port, None, b.1), (403, "CROSS_SITE".to_string()));
}

#[test]
fn status_shows_the_installed_web_app() {
    let d = DataDir::new();
    let line = |d: &DataDir| {
        text(&d.run(&["status"]).stdout)
            .lines()
            .find(|l| l.starts_with("Web app: "))
            .unwrap()
            .to_string()
    };
    assert_eq!(line(&d), "Web app: not installed");
    let web = d.path().join("bin").join("alweice-web");
    fs::create_dir_all(&web).unwrap();
    fs::write(web.join("index.html"), "x").unwrap();
    assert_eq!(line(&d), "Web app: installed");
    assert_eq!(status_json(&d)["webInstalled"], true);
    fs::write(web.join("version.txt"), "0.3.0\n").unwrap();
    assert_eq!(line(&d), "Web app: installed 0.3.0");
}
