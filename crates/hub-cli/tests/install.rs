#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::time::{Duration, Instant};

use common::install_env::{Env, db_backups, real_os};
use common::{VERSION, free_port, text};

fn http_root(port: u16) -> common::Resp {
    common::http(port, "GET", "/", &[], None)
}

#[test]
#[ignore]
fn install_rerun_and_user_settings() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    let downloaded = e.downloaded(VERSION, false);
    let started = Instant::now();
    let out = e.install(&downloaded, &["--port", &port.to_string()]);
    assert!(started.elapsed() < Duration::from_secs(60));
    let stdout = text(&out.stdout);
    let url = format!("http://127.0.0.1:{port}/");
    assert!(
        stdout.starts_with(&format!("Alweice Hub {VERSION} is running at {url}.\n")),
        "{stdout}"
    );
    assert!(stdout.contains("Install the web app with: alweice-hub web install\n"));
    assert!(stdout.contains("Open a new terminal to use the alweice-hub command.\n"));
    assert!(e.exe().is_file());
    assert_eq!(e.installed_version(), VERSION);
    assert_eq!(e.config()["autostart"], true);
    assert_eq!(e.config()["port"], port);
    assert!(e.on_path());
    assert!(e.login_start());
    let s = e.status();
    assert_eq!(s["running"], true);
    assert_eq!(s["runningVersion"], VERSION);
    assert_eq!(s["port"], port);
    let pid = s["pid"].clone();
    assert_eq!(http_root(port).status, 404);
    assert!(e.olds().is_empty());

    let out = e.install(&downloaded, &["--port", &port.to_string()]);
    let stdout = text(&out.stdout);
    assert!(!stdout.contains("Open a new terminal"), "{stdout}");
    assert!(e.server.requests().is_empty());
    assert_eq!(e.status()["pid"], pid);
    assert!(e.login_start());
    if cfg!(windows) {
        let (value, _) = hub_platform::testing::env_value(&e.names.path_value)
            .unwrap()
            .unwrap();
        assert_eq!(value.matches(&*e.bin().display().to_string()).count(), 1);
    }

    let other = free_port();
    let other_text = other.to_string();
    for args in [
        ["config", "set", "autostart", "off"],
        ["config", "set", "port", &other_text],
        ["config", "set", "update-check", "off"],
        ["config", "add", "proxy-origins", "https://a.example.ts.net"],
    ] {
        let out = e.run(&e.exe(), &args);
        assert!(out.status.success(), "{}", text(&out.stderr));
    }
    assert!(!e.login_start());
    let out = e.install(&downloaded, &["--port", &port.to_string()]);
    assert!(
        text(&out.stdout).contains(&format!(
            "Port is already set to {other}; change it with alweice-hub config set port {port}.\n"
        )),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(e.config()["autostart"], false);
    assert_eq!(e.config()["port"], other);
    assert_eq!(e.config()["updateCheck"], false);
    assert_eq!(
        e.config()["proxyOrigins"],
        serde_json::json!(["https://a.example.ts.net"])
    );
    assert!(!e.login_start());
    assert_eq!(e.status()["running"], true);
}

#[test]
#[ignore]
fn a_newer_version_replaces_the_running_one() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    e.publish_web("0.0.1");
    e.publish_web("0.0.2");
    let out = e.install(
        &e.downloaded("0.0.1", false),
        &["--port", &port.to_string(), "--with-web"],
    );
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains(&format!("Web app: http://127.0.0.1:{port}/\n")),
        "{stdout}"
    );
    assert!(stdout.contains("Set a web sign-in password with: alweice-hub password set\n"));
    assert!(http_root(port).body.contains(common::APP_DIV));
    assert_eq!(e.status()["runningVersion"], "0.0.1");

    e.install(&e.downloaded("0.0.2", false), &[]);
    let s = e.status();
    assert_eq!(s["runningVersion"], "0.0.2");
    assert_eq!(s["version"], "0.0.2");
    assert_eq!(e.installed_version(), "0.0.2");
    assert!(e.olds().is_empty(), "{:?}", e.olds());
    assert_eq!(
        fs::read_to_string(e.bin().join("alweice-web").join("version.txt"))
            .unwrap()
            .trim(),
        "0.0.2"
    );
    assert!(http_root(port).body.contains(common::APP_DIV));
    assert!(
        db_backups(&e.data()).is_empty(),
        "{:?}",
        db_backups(&e.data())
    );
}

#[test]
#[ignore]
fn uninstall_and_purge() {
    if !real_os() {
        return;
    }
    let e = Env::new();
    let port = free_port();
    let downloaded = e.downloaded(VERSION, false);
    e.install(&downloaded, &["--port", &port.to_string()]);
    let pid = e.status()["pid"].as_u64().unwrap() as u32;
    let out = e.run(
        &e.exe(),
        &["config", "add", "proxy-origins", "https://a.example.ts.net"],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));

    let out = e.run(&e.exe(), &["uninstall"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.starts_with(&format!(
            "Alweice Hub was removed. Your data is still in {}; delete that folder, or run the \
             install command again to use it.\n",
            e.data().display()
        )),
        "{stdout}"
    );
    assert_eq!(
        stdout.contains("Linger was left as it is. To turn it off: loginctl disable-linger "),
        cfg!(unix)
    );
    assert!(!hub_platform::native().is_alive(pid));
    assert!(!e.login_start());
    assert!(!e.on_path());
    assert!(e.wait_gone(&e.bin()), "bin/ is still there");
    for kept in ["hub.db", "config.json", "logs"] {
        assert!(e.data().join(kept).exists(), "{kept}");
    }

    e.install(&downloaded, &["--port", &port.to_string()]);
    assert_eq!(
        e.config()["proxyOrigins"],
        serde_json::json!(["https://a.example.ts.net"])
    );
    let out = e.run(&e.exe(), &["uninstall", "--purge"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).starts_with("Alweice Hub and its data were removed.\n"));
    assert!(e.wait_gone(&e.data()), "the data folder is still there");
    assert!(!e.login_start());
    assert!(!e.on_path());

    e.install(&downloaded, &["--port", &port.to_string()]);
    let out = e.run(&e.exe(), &["config", "get", "proxy-origins"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "");
    let out = e.run(&e.exe(), &["uninstall", "--purge"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(e.wait_gone(&e.data()), "the data folder is still there");
    assert!(!e.login_start());
    assert!(!e.on_path());
}

#[test]
fn only_one_install_or_uninstall_at_a_time() {
    let e = Env::new();
    let _held = hub_client::install_lock::acquire(&e.data()).unwrap();
    let downloaded = e.downloaded(VERSION, false);
    for (exe, args) in [
        (&downloaded, vec!["install", "--port", "1"]),
        (&downloaded, vec!["uninstall"]),
    ] {
        let out = e.run(exe, &args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(
            text(&out.stderr).trim(),
            "Another install or uninstall is running. Try again when it finishes.",
            "{args:?}"
        );
    }
    assert!(!e.bin().exists());
    assert!(!e.data().join("config.json").exists());
}
