//! `start`, `stop`, `restart`, `status` and `config` as processes, on temporary data folders and
//! ports the OS hands out (never 7800). Nothing here registers login start: the tests that do
//! are in `real_os.rs`, behind `HUB_TEST_REAL_OS=1`.

mod common;

use std::fs;
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{DataDir, free_port, hub, read_core_json, text};

const HELPER_ENV: &str = "HUB_TEST_HELPER";

/// With `HUB_TEST_HELPER=sleep` this test executable, run with this test's name, sleeps: an
/// unrelated live process for `stop` to leave alone.
#[test]
fn helper_sleep() {
    if std::env::var(HELPER_ENV).as_deref() != Ok("sleep") {
        return;
    }
    std::thread::sleep(Duration::from_secs(60));
}

/// Runs `test` of this file again in a process outside the job object cargo-nextest puts each test
/// in, and returns true; false when the caller is that process, or is in a job it cannot leave
/// (under `cargo test`), and is to do the testing itself.
///
/// Cargo is in a job that ends its processes and lets none leave; nextest's, inside it, lets them
/// leave. In nextest's, a test sees only that inner job, while a core it starts leaves it and
/// is held by cargo's. Outside it, the test and the core are in the same one.
#[cfg(windows)]
fn ran_outside_nextest_job(test: &str) -> bool {
    use std::os::windows::process::CommandExt;

    const OUTSIDE: &str = "outside-nextest-job";
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const ERROR_ACCESS_DENIED: i32 = 5;
    if std::env::var(HELPER_ENV).as_deref() == Ok(OUTSIDE) {
        return false;
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture"])
        .env(HELPER_ENV, OUTSIDE)
        .creation_flags(CREATE_BREAKAWAY_FROM_JOB)
        .status();
    match status {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => false,
        status => {
            assert!(status.unwrap().success(), "{test} failed, see above");
            true
        }
    }
}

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
fn config_get_set_list_and_mistakes() {
    let d = DataDir::new();
    let out = d.run(&["config", "list"]);
    assert!(out.status.success());
    assert_eq!(
        text(&out.stdout),
        "autostart=off\nport=7800\nproxy-origins=\nupdate-check=on\n"
    );

    let out = d.run(&["config", "set", "port", "7811"]);
    assert!(out.status.success());
    assert_eq!(
        text(&out.stdout),
        "Saved. Run alweice-hub restart to use it.\n"
    );
    assert_eq!(text(&d.run(&["config", "get", "port"]).stdout), "7811\n");
    assert_eq!(
        text(&d.run(&["config", "get", "autostart"]).stdout),
        "off\n"
    );
    assert_eq!(
        text(&d.run(&["config", "list"]).stdout),
        "autostart=off\nport=7811\nproxy-origins=\nupdate-check=on\n"
    );

    for (args, message) in [
        (
            vec!["config", "get", "colour"],
            "Unknown setting colour. Settings: autostart, port, update-check, proxy-origins.",
        ),
        (
            vec!["config", "set", "colour", "red"],
            "Unknown setting colour. Settings: autostart, port, update-check, proxy-origins.",
        ),
        (
            vec!["config", "set", "autostart", "yes"],
            "autostart must be on or off.",
        ),
        (vec!["config", "set", "port", "0"], "port must be 1-65535."),
        (
            vec!["config", "set", "port", "65536"],
            "port must be 1-65535.",
        ),
    ] {
        let out = d.run(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(text(&out.stderr).trim(), message, "{args:?}");
    }
    assert_eq!(
        text(&d.run(&["config", "list"]).stdout),
        "autostart=off\nport=7811\nproxy-origins=\nupdate-check=on\n"
    );
}

#[test]
fn config_update_check_on_and_off() {
    let d = DataDir::new();
    let file = d.path().join("config.json");
    let read_file = || -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap()
    };

    let out = d.run(&["config", "set", "update-check", "off"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Saved. Run alweice-hub restart to use it.\n"
    );
    assert_eq!(
        text(&d.run(&["config", "get", "update-check"]).stdout),
        "off\n"
    );
    let saved = read_file();
    assert_eq!(saved["updateCheck"], false);
    assert!(saved.get("update-check").is_none(), "{saved}");

    let before = fs::read(&file).unwrap();
    let out = d.run(&["config", "set", "update-check", "yes"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stderr).trim(), "update-check must be on or off.");
    assert_eq!(fs::read(&file).unwrap(), before);

    let out = d.run(&["config", "set", "update-check", "on"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&d.run(&["config", "get", "update-check"]).stdout),
        "on\n"
    );
    assert_eq!(read_file()["updateCheck"], true);
}

#[test]
fn config_proxy_origins_add_remove_list_get() {
    let d = DataDir::new();
    let file = d.path().join("config.json");
    let saved = "Saved. Run alweice-hub restart to use it.\n";
    let list_names =
        "Only proxy-origins has a list of values; use alweice-hub config set <name> <value>.";
    let unknown = "Unknown setting colour. Settings: autostart, port, update-check, proxy-origins.";

    // Empty: `get` prints nothing at all.
    let out = d.run(&["config", "get", "proxy-origins"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "");

    // Refusals before anything exists leave nothing behind.
    for (args, message) in [
        (
            vec!["config", "set", "proxy-origins", "https://a.lan"],
            "Use alweice-hub config add proxy-origins <origin> or config remove proxy-origins <origin>.",
        ),
        (vec!["config", "add", "autostart", "on"], list_names),
        (vec!["config", "remove", "port", "7800"], list_names),
        (vec!["config", "add", "update-check", "off"], list_names),
        (vec!["config", "add", "colour", "x"], unknown),
    ] {
        let out = d.run(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(text(&out.stderr).trim(), message, "{args:?}");
        assert!(!file.exists(), "{args:?}");
    }

    let out = d.run(&[
        "config",
        "add",
        "proxy-origins",
        "HTTPS://MyPC.example.ts.net/",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!("Added https://mypc.example.ts.net.\n{saved}")
    );
    let out = d.run(&["config", "add", "proxy-origins", "http://b.lan:8080"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!("Added http://b.lan:8080.\n{saved}")
    );
    let on_file: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        on_file["proxyOrigins"],
        serde_json::json!(["https://mypc.example.ts.net", "http://b.lan:8080"])
    );
    assert_eq!(
        text(&d.run(&["config", "get", "proxy-origins"]).stdout),
        "https://mypc.example.ts.net\nhttp://b.lan:8080\n"
    );
    assert_eq!(
        text(&d.run(&["config", "list"]).stdout),
        "autostart=off\nport=7800\nproxy-origins=https://mypc.example.ts.net,http://b.lan:8080\nupdate-check=on\n"
    );

    let before = fs::read(&file).unwrap();
    for (args, message) in [
        (
            vec!["config", "add", "proxy-origins", "mypc.example.ts.net"],
            "\"mypc.example.ts.net\" needs http:// or https:// in front, such as https://mypc.example.ts.net.",
        ),
        (
            vec!["config", "add", "proxy-origins", "ftp://a.lan"],
            "\"ftp://a.lan\" must start with http:// or https://.",
        ),
        (
            vec!["config", "add", "proxy-origins", "https://a.lan/x"],
            "\"https://a.lan/x\" must be only the start of the address, without a path, such as https://mypc.example.ts.net.",
        ),
        (
            vec!["config", "add", "proxy-origins", "https://[fd7a::5]"],
            "\"https://[fd7a::5]\": IPv6 addresses are not supported; use a host name or an IPv4 address.",
        ),
        (
            vec!["config", "add", "proxy-origins", "https://*.ts.net"],
            "\"https://*.ts.net\": wildcards are not supported; add each address.",
        ),
        (
            vec!["config", "add", "proxy-origins", "https://a_b.lan"],
            "\"https://a_b.lan\" is not a valid address.",
        ),
        (
            vec![
                "config",
                "add",
                "proxy-origins",
                "https://MyPC.example.ts.net:443",
            ],
            "https://mypc.example.ts.net is already in proxy-origins.",
        ),
        (
            vec!["config", "remove", "proxy-origins", "https://c.lan"],
            "https://c.lan is not in proxy-origins.",
        ),
        (
            vec!["config", "remove", "proxy-origins", "ftp://a.lan"],
            "\"ftp://a.lan\" must start with http:// or https://.",
        ),
        (
            vec!["config", "set", "proxy-origins", "https://a.lan"],
            "Use alweice-hub config add proxy-origins <origin> or config remove proxy-origins <origin>.",
        ),
        (vec!["config", "add", "autostart", "on"], list_names),
        (vec!["config", "add", "colour", "x"], unknown),
    ] {
        let out = d.run(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(text(&out.stderr).trim(), message, "{args:?}");
        assert_eq!(fs::read(&file).unwrap(), before, "{args:?}");
    }

    let out = d.run(&[
        "config",
        "remove",
        "proxy-origins",
        "https://MYPC.example.ts.net",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!("Removed https://mypc.example.ts.net.\n{saved}")
    );
    assert_eq!(
        text(&d.run(&["config", "get", "proxy-origins"]).stdout),
        "http://b.lan:8080\n"
    );
    let out = d.run(&["config", "remove", "proxy-origins", "http://b.lan:8080"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let out = d.run(&["config", "get", "proxy-origins"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), "");
}

#[test]
fn autostart_on_needs_the_installed_executable() {
    let d = DataDir::new();
    let out = d.run(&["config", "set", "autostart", "on"]);
    assert_eq!(out.status.code(), Some(1));
    let exe = d
        .path()
        .join("bin")
        .join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX));
    assert_eq!(
        text(&out.stderr).trim(),
        format!(
            "Install Alweice Hub first: {} does not exist.",
            exe.display()
        )
    );
    assert_eq!(
        text(&d.run(&["config", "get", "autostart"]).stdout),
        "off\n"
    );
}

#[test]
fn a_broken_config_json_is_reported_by_every_reader() {
    let d = DataDir::new();
    fs::create_dir_all(d.path()).unwrap();
    fs::write(d.path().join("config.json"), r#"{"autostart": 1}"#).unwrap();
    for args in [
        vec!["config", "list"],
        vec!["config", "get", "port"],
        vec!["config", "set", "port", "7811"],
        vec!["status"],
        vec!["start"],
    ] {
        let out = d.run(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(
            text(&out.stderr).trim(),
            "config.json is not valid: \"autostart\" must be true or false",
            "{args:?}"
        );
    }
    assert_eq!(
        fs::read_to_string(d.path().join("config.json")).unwrap(),
        r#"{"autostart": 1}"#
    );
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

    // HUB_PORT in start's environment changes nothing: the core uses the setting.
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

    // Again: nothing new.
    let out = start(&d);
    assert!(out.status.success());
    assert_eq!(
        text(&out.stdout),
        format!("Alweice Hub is already running at http://127.0.0.1:{port}/.\n")
    );
    assert_eq!(read_core_json(&d.path()).unwrap()["pid"], pid);

    // A new port is saved but the running core keeps its own.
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

fn hub_id(d: &DataDir) -> serde_json::Value {
    status_json(d)["hubId"].clone()
}

#[test]
fn status_reports_the_hub_id_of_a_running_core() {
    let d = DataDir::new();
    set_port(&d, free_port());
    // A new folder: no core has run yet.
    assert_eq!(hub_id(&d), serde_json::Value::Null);

    assert!(start(&d).status.success());
    let first = hub_id(&d);
    let id = first.as_str().unwrap();
    ulid::Ulid::from_string(id).unwrap();

    assert!(d.run(&["stop"]).status.success());
    assert_eq!(hub_id(&d), serde_json::Value::Null);

    assert!(start(&d).status.success());
    assert_eq!(hub_id(&d), first);
    assert!(d.run(&["stop"]).status.success());
}

/// `start` run inside a job that ends its processes when closed and lets none leave, as an SSH
/// session's is: the core cannot break away, so it reports being bound.
#[cfg(windows)]
#[test]
fn status_reports_a_core_bound_to_its_session() {
    if ran_outside_nextest_job("status_reports_a_core_bound_to_its_session") {
        return;
    }
    let d = DataDir::new();
    set_port(&d, free_port());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut cmd = tokio::process::Command::from(common::hub(&d.path(), &["start"]));
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let (child, group) = rt
        .block_on(async { hub_platform::spawn_grouped(cmd) })
        .unwrap();
    let out = rt.block_on(child.wait_with_output()).unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    // The job is still open (`group`), so the core in it still runs.
    assert_eq!(status_json(&d)["boundToSession"], true);
    assert!(d.run(&["stop"]).status.success());
    group.kill();

    // Started from this process, the core is bound only when this process is: a test run from
    // inside such a job (some terminals, agent tools, CI runners) has one the core cannot leave
    // either.
    let here = hub_platform::native().bound_to_session();
    assert!(start(&d).status.success());
    assert_eq!(status_json(&d)["boundToSession"], here);
    assert!(d.run(&["stop"]).status.success());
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

#[test]
fn restart_gives_a_new_process_on_the_set_port() {
    let d = DataDir::new();
    let port = free_port();
    set_port(&d, port);
    assert!(start(&d).status.success());
    let first = read_core_json(&d.path()).unwrap()["pid"].clone();
    let new_port = free_port();
    set_port(&d, new_port);
    let out = d.run(&["restart"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!("Stopped.\nAlweice Hub is running at http://127.0.0.1:{new_port}/.\n")
    );
    let core = read_core_json(&d.path()).unwrap();
    assert_ne!(core["pid"], first);
    assert_eq!(core["port"], new_port);
}

/// The error code of a sign-in through `host` (`None`: the core's own) from `origin`. No
/// password is set, so `NO_PASSWORD` means both the Host and the Origin check passed.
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
fn stop_when_nothing_runs() {
    let d = DataDir::new();
    let out = d.run(&["stop"]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "Alweice Hub is not running.\n");
    // A core.json whose process is gone.
    fs::create_dir_all(d.path()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_alweice-hub"))
        .arg("--version")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let gone = child.id();
    child.wait().unwrap();
    fs::write(
        d.path().join("core.json"),
        format!(r#"{{"pid":{gone},"port":1,"startedAt":1}}"#),
    )
    .unwrap();
    let out = d.run(&["stop"]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "Alweice Hub is not running.\n");
}

#[test]
fn stop_refuses_a_core_started_before_core_json_had_a_start_time() {
    let d = DataDir::new();
    fs::create_dir_all(d.path()).unwrap();
    // A live process (this test) under an old-format core.json.
    fs::write(
        d.path().join("core.json"),
        format!(r#"{{"pid":{},"port":1}}"#, std::process::id()),
    )
    .unwrap();
    let out = d.run(&["stop"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).trim(),
        "This core was started with alweice-hub serve; stop it with Ctrl+C in its terminal."
    );
}

/// An unrelated live process for `core.json` to name; ended when dropped.
struct Sleeper(std::process::Child);

impl Sleeper {
    fn start() -> Sleeper {
        Sleeper(
            Command::new(std::env::current_exe().unwrap())
                .args(["helper_sleep", "--exact"])
                .env(HELPER_ENV, "sleep")
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    fn alive(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// PRD-02 decision 26: `core.json` names a live process with another creation time, and nothing
/// listens on its port (the pid was reused after the core died). Not running: the file goes,
/// the process stays, and `restart` starts a core.
#[test]
fn a_stale_core_json_is_removed_and_its_process_left_alone() {
    let d = DataDir::new();
    fs::create_dir_all(d.path()).unwrap();
    let mut sleeper = Sleeper::start();
    let pid = sleeper.0.id();
    let write_stale = || {
        fs::write(
            d.path().join("core.json"),
            format!(r#"{{"pid":{pid},"port":{},"startedAt":1000}}"#, free_port()),
        )
        .unwrap();
    };
    write_stale();
    fs::write(d.path().join("token"), "x").unwrap();
    let out = d.run(&["stop"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Alweice Hub is not running (removed a stale core.json).\n"
    );
    assert!(read_core_json(&d.path()).is_none());
    assert!(sleeper.alive(), "stop killed an unrelated process");

    // status and start see no core; restart starts one.
    write_stale();
    assert_eq!(status_json(&d)["running"], false);
    let port = free_port();
    set_port(&d, port);
    let out = d.run(&["restart"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "Alweice Hub is not running (removed a stale core.json).\n\
             Alweice Hub is running at http://127.0.0.1:{port}/.\n"
        )
    );
    assert_ne!(read_core_json(&d.path()).unwrap()["pid"], pid);
    assert!(sleeper.alive());
}

/// The same, but something answers on the recorded port: it may be a core that cannot be
/// identified, so nothing is decided and nothing is ended.
#[test]
fn stop_never_kills_a_process_that_only_has_the_recorded_pid() {
    let d = DataDir::new();
    fs::create_dir_all(d.path()).unwrap();
    let mut sleeper = Sleeper::start();
    let pid = sleeper.0.id();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    fs::write(
        d.path().join("core.json"),
        format!(r#"{{"pid":{pid},"port":{port},"startedAt":1000}}"#),
    )
    .unwrap();
    fs::write(d.path().join("token"), "x").unwrap();
    let out = d.run(&["stop"]);
    assert!(sleeper.alive(), "stop killed an unrelated process");
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert_eq!(
        text(&out.stderr).trim(),
        format!(
            "Could not stop Alweice Hub (pid {pid}). Log: {}",
            d.path().join("logs").join("core.log").display()
        )
    );
    assert!(read_core_json(&d.path()).is_some());
    drop(listener);
}

#[cfg(feature = "test-hooks")]
#[test]
fn a_stuck_core_is_stopped_within_21_seconds() {
    let d = DataDir::new();
    let web = d.dir.path().join("web");
    let mut cmd = hub(&d.path(), &["serve", "--port", "0", "--web-dir"]);
    cmd.arg(&web).env("HUB_TEST_HANG", "1");
    let mut core = common::Core::start(cmd);
    // It accepts the connection and never answers.
    let started = Instant::now();
    let out = d.run(&["stop"]);
    let took = started.elapsed();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Stopped.\n");
    assert!(took < Duration::from_secs(21), "{took:?}");
    // Ended by force: no exit code on Linux.
    let _ = core.wait_exit();
    assert!(!hub_platform::native().is_alive(core.pid()));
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

#[test]
fn status_says_when_a_new_version_is_out() {
    const LINE: &str = "New version 0.4.0 is available. Run: alweice-hub update";
    let d = DataDir::new();
    let bin = d.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let update = d.path().join("update.json");
    let status = |d: &DataDir| {
        let out = d.run(&["status"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    let set = |d: &DataDir, value: &str| {
        let out = d.run(&["config", "set", "update-check", value]);
        assert!(out.status.success(), "{}", text(&out.stderr));
    };

    fs::write(bin.join("VERSION"), "0.3.0\n").unwrap();
    fs::write(&update, r#"{"latest":"0.4.0"}"#).unwrap();
    let with = status(&d);
    let lines: Vec<&str> = with.lines().collect();
    assert_eq!(lines.last(), Some(&LINE), "{with}");
    assert!(lines[lines.len() - 2].starts_with("Web app: "), "{with}");
    // Without the reminder, the rest stays the same.
    let without = with.replace(&format!("{LINE}\n"), "");

    fs::write(&update, r#"{"latest":"0.3.0"}"#).unwrap();
    assert_eq!(status(&d), without);

    fs::write(&update, r#"{"latest":"0.4.0"}"#).unwrap();
    set(&d, "off");
    assert_eq!(status(&d), without, "off takes effect at once");

    set(&d, "on");
    fs::write(&update, "not json").unwrap();
    assert_eq!(status(&d), without);

    fs::write(&update, r#"{"latest":"0.4.0"}"#).unwrap();
    fs::remove_file(bin.join("VERSION")).unwrap();
    assert_eq!(status(&d), without);
}

#[test]
fn status_text_when_not_running() {
    let d = DataDir::new();
    let out = d.run(&["status"]);
    assert!(out.status.success());
    let stdout = text(&out.stdout);
    assert!(
        stdout.starts_with(&format!(
            "Version: {}\nRunning: no\nPort: 7800\nStarts at login: ",
            env!("CARGO_PKG_VERSION")
        )),
        "{stdout}"
    );
}
