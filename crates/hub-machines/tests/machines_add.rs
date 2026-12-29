//! Adding a machine (PRD-33 C9): `POST /api/machines/probe` and `POST /api/machines`. The tests
//! that need a machine run against the sshd container (`common::machines`; needs
//! `HUB_TEST_SSHD_IMAGE`), those that put a hub on it on Linux only. A job is followed on the
//! event socket (`machine.add`) until it ends, never for a fixed time.

#![cfg(feature = "testing")]

mod common;

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::machines::{CONNECT_WITHIN, NO_RELEASE, Rig, browser, free_port, rig, with_token};
use common::{Socket, TestCore, files_under, next, read_message, sign_in, try_connect};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::scripts::{render_scripts, sha256sums};
use hub_machines::machines::{MachineState, Reason};
use hub_machines::self_update;
use hub_ssh::testing::{Account, PASSWORD, Sshd};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{self, Message};

/// The longest a job may take: deploying (300 s) and connecting (60 s).
const JOB_WITHIN: Duration = Duration::from_secs(360);

/// A core with a password and an empty ssh config of its own.
fn core() -> TestCore {
    let mut c = common::start();
    c.set_password(common::live::PASSWORD);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    c.hooks_mut().ssh_config = Some(config);
    c.hooks_mut().install_base = Some(NO_RELEASE.to_string());
    c.restart();
    c
}

/// Gives the rig's core the container's client key as its own, a password, and `ssh_config`;
/// restarts it and signs in. The cookie.
fn ready(r: &mut Rig, ssh_config: &str) -> String {
    r.sshd.put_hub_key(&r.c.data_dir());
    std::fs::write(r.c.dir.path().join("ssh_config"), ssh_config).unwrap();
    r.c.set_password(common::live::PASSWORD);
    r.c.restart();
    sign_in(&r.c)
}

fn probe_body(target: &str) -> String {
    json!({ "target": target }).to_string()
}

/// `POST /api/machines/probe` for `target`, which must answer 200; its body.
fn probe(c: &TestCore, cookie: &str, target: &str) -> Value {
    let r = browser(
        c,
        cookie,
        "POST",
        "/api/machines/probe",
        Some(&probe_body(target)),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// `Host dev-box` going to the container as `keyuser`.
fn dev_box_config(sshd: &Sshd) -> String {
    format!(
        "Host dev-box\n  HostName 127.0.0.1\n  Port {}\n  User keyuser\n",
        sshd.port()
    )
}

fn add_body(probe: &str, name: &str, password: Option<&str>) -> String {
    let mut body = json!({ "probe": probe, "name": name });
    if let Some(password) = password {
        body["password"] = json!(password);
    }
    body.to_string()
}

/// `POST /api/machines`, which must answer 202; the job's id.
fn start(c: &TestCore, cookie: &str, probe: &str, name: &str, password: Option<&str>) -> String {
    let body = add_body(probe, name, password);
    let r = browser(c, cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(r.status, 202, "{}", r.body);
    let job = r.json()["job"].as_str().unwrap().to_string();
    assert_eq!(r.json(), json!({ "job": job }));
    job
}

/// An event socket that gets only what comes from now on.
fn watch(c: &TestCore) -> Socket {
    let mut socket =
        try_connect(c, "since=999999999999", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// The `machine.add` events of `job` and every `machine.added`, read until `until` holds for
/// one of them (which is the last); read timeouts in between are waited out up to `within`.
fn read_job(
    socket: &mut Socket,
    job: &str,
    within: Duration,
    until: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let deadline = Instant::now() + within;
    let mut out = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "not within {within:?}: {out:?}");
        match read_message(socket) {
            Ok(Message::Text(text)) => {
                let event: Value = serde_json::from_str(&text).unwrap();
                let ours = (event["type"] == "machine.add" && event["data"]["job"] == job)
                    || event["type"] == "machine.added";
                if ours {
                    let stop = until(&event);
                    out.push(event);
                    if stop {
                        return out;
                    }
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => panic!("{e}"),
        }
    }
}

fn ended(event: &Value) -> bool {
    event["type"] == "machine.add" && event["data"]["status"] != "running"
}

/// The job's events up to its end.
fn until_end(socket: &mut Socket, job: &str) -> Vec<Value> {
    read_job(socket, job, JOB_WITHIN, ended)
}

/// The job's events up to `step` running (it must get there).
fn until_step(socket: &mut Socket, job: &str, step: &str) -> Vec<Value> {
    let events = read_job(socket, job, JOB_WITHIN, |e| {
        ended(e) || e["data"]["step"] == step
    });
    let last = events.last().unwrap();
    assert_eq!(last["data"]["step"], step, "{events:?}");
    events
}

/// The `data` of the job's last event, which must be `failed` with `code`.
fn assert_failed(events: &[Value], code: &str) -> Value {
    let last = &events.last().unwrap()["data"];
    assert_eq!(last["status"], "failed", "{events:?}");
    assert_eq!(last["error"]["code"], code, "{events:?}");
    last.clone()
}

fn rows(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM machines", [], |r| r.get(0))
        .unwrap()
}

/// The lines of the hub's `known_hosts` (none when there is no file).
fn host_key_lines(c: &TestCore) -> Vec<String> {
    std::fs::read_to_string(c.data_dir().join("ssh").join("known_hosts"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// The hash of every file under this user's `~/.ssh`.
fn own_ssh_files() -> BTreeMap<PathBuf, u64> {
    let home = hub_platform::native().home_dir().unwrap();
    files_under(&home.join(".ssh"))
        .into_iter()
        .map(|f| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            std::fs::read(&f).unwrap_or_default().hash(&mut h);
            (f, h.finish())
        })
        .collect()
}

/// No file under the core's folder (the database, the log, the ssh files) holds `secret`.
fn nowhere_on_disk(c: &TestCore, secret: &str) {
    for file in files_under(c.dir.path()) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "{} holds the password",
            file.display()
        );
    }
}

/// The key part (type and base64) of the hub's public key.
fn hub_public_key(c: &TestCore) -> String {
    let text = std::fs::read_to_string(c.data_dir().join("ssh").join("id_ed25519.pub")).unwrap();
    text.split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee kept@box";

fn sh_ok(sshd: &Sshd, a: Account, script: &str) -> String {
    let out = sshd.exec(a, script);
    assert!(
        out.status.success(),
        "{script}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

// ---- probing ----

#[test]
fn probing_shows_the_host_key_and_whether_the_keys_work() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let config = dev_box_config(&r.sshd);
    let cookie = ready(&mut r, &config);
    let port = r.sshd.port();

    let by_address = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let id = by_address["probe"].as_str().unwrap();
    assert_eq!(id.len(), 26, "a ULID: {id}");
    let mut rest = by_address.clone();
    rest.as_object_mut().unwrap().remove("probe");
    assert_eq!(
        rest,
        json!({
            "resolved": {"host": "127.0.0.1", "port": port, "user": "keyuser"},
            "keyType": "ssh-ed25519",
            "fingerprint": r.sshd.host_fingerprint(),
            "keyWorks": true,
            "suggestedName": "127.0.0.1",
        })
    );

    let by_alias = probe(&r.c, &cookie, "dev-box");
    assert_eq!(by_alias["suggestedName"], "dev-box");
    assert_eq!(by_alias["resolved"], by_address["resolved"]);
    assert_eq!(by_alias["keyWorks"], true);
    assert_ne!(by_alias["probe"], by_address["probe"]);

    let password_only = probe(&r.c, &cookie, &r.sshd.target(Account::Password));
    assert_eq!(password_only["keyWorks"], false);
    assert_eq!(password_only["resolved"]["user"], "pwuser");
    // Probing trusts nothing.
    assert!(host_key_lines(&r.c).is_empty());
}

#[test]
fn a_bad_target_is_invalid_target() {
    let c = core();
    let cookie = sign_in(&c);
    for body in [
        probe_body("-oProxyCommand=x"),
        probe_body(""),
        probe_body("a b"),
        "{}".to_string(),
        r#"{"target":5}"#.to_string(),
    ] {
        let r = browser(&c, &cookie, "POST", "/api/machines/probe", Some(&body));
        assert_eq!(
            (r.status, r.code()),
            (400, "INVALID_TARGET".into()),
            "{body}"
        );
        assert_eq!(
            r.json()["error"]["message"],
            "Enter an SSH host from your config or user@host[:port]."
        );
    }
}

#[test]
fn probing_a_port_nobody_listens_on_is_unreachable() {
    let c = core();
    let cookie = sign_in(&c);
    let target = format!("user@127.0.0.1:{}", free_port());
    let r = browser(
        &c,
        &cookie,
        "POST",
        "/api/machines/probe",
        Some(&probe_body(&target)),
    );
    assert_eq!(
        (r.status, r.code()),
        (424, "UNREACHABLE".into()),
        "{}",
        r.body
    );
}

#[test]
fn probing_a_machine_that_does_not_answer_is_timeout() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let quiet = Quiet::new(&mut r);
    let cookie = ready(&mut r, "");
    quiet.now(&r);
    let body = probe_body(&r.sshd.target(Account::Key));
    let resp = browser(&r.c, &cookie, "POST", "/api/machines/probe", Some(&body));
    assert_eq!(
        (resp.status, resp.code()),
        (424, "TIMEOUT".into()),
        "{}",
        resp.body
    );
}

#[test]
fn the_writes_take_a_browser() {
    let c = core();
    let writes = [
        ("POST", "/api/machines/probe", probe_body("u@h")),
        ("POST", "/api/machines", add_body("p", "box", None)),
        ("DELETE", "/api/machines/jobs/x", String::new()),
        ("POST", "/api/machines/m/redeploy", "{}".to_string()),
    ];
    for (method, path, body) in writes {
        let r = with_token(&c, method, path, Some(&body));
        assert_eq!(
            (r.status, r.code()),
            (403, "BROWSER_ONLY".into()),
            "{method} {path}"
        );
    }
}

// ---- starting a job ----

#[test]
fn a_probe_nobody_made_is_probe_expired() {
    let c = core();
    let cookie = sign_in(&c);
    let body = add_body("nope", "box", None);
    let r = browser(&c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(
        (r.status, r.code()),
        (404, "PROBE_EXPIRED".into()),
        "{}",
        r.body
    );
}

#[test]
fn a_bad_name_is_invalid_name() {
    let c = core();
    let cookie = sign_in(&c);
    let long = "a".repeat(41);
    for name in ["", "   ", long.as_str()] {
        let body = add_body("nope", name, None);
        let r = browser(&c, &cookie, "POST", "/api/machines", Some(&body));
        assert_eq!(
            (r.status, r.code()),
            (400, "INVALID_NAME".into()),
            "{name:?}"
        );
    }
    let r = browser(
        &c,
        &cookie,
        "POST",
        "/api/machines",
        Some(r#"{"probe":"nope"}"#),
    );
    assert_eq!((r.status, r.code()), (400, "INVALID_NAME".into()));
}

#[test]
fn a_probe_older_than_ten_minutes_is_probe_expired() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    r.c.clock.advance(601);
    // A browser idle that long is locked.
    let cookie = sign_in(&r.c);
    let body = add_body(probed["probe"].as_str().unwrap(), "box", None);
    let resp = browser(&r.c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!((resp.status, resp.code()), (404, "PROBE_EXPIRED".into()));
}

// ---- connect and system ----

#[test]
fn keys_that_do_not_work_need_the_password_then_a_wrong_one_is_auth_failed() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let before = own_ssh_files();
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Password));
    let probe_id = probed["probe"].as_str().unwrap();
    let mut socket = watch(&r.c);

    let job = start(&r.c, &cookie, probe_id, "box", None);
    let events = until_end(&mut socket, &job);
    assert_eq!(
        events.last().unwrap()["data"],
        json!({ "job": job, "status": "needs_password" })
    );
    assert_eq!(events[0]["data"]["step"], "connect");
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty(), "the pin is gone");

    // The probe is still good.
    let wrong = "not-the-password";
    let job = start(&r.c, &cookie, probe_id, "box", Some(wrong));
    let events = until_end(&mut socket, &job);
    let failed = assert_failed(&events, "AUTH_FAILED");
    assert_eq!(
        failed["error"]["message"],
        "Wrong password, or this account doesn't accept it."
    );
    assert!(failed["error"].get("log").is_none());
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());

    // Used up now.
    let body = add_body(probe_id, "box", None);
    let resp = browser(&r.c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(resp.code(), "PROBE_EXPIRED");
    nowhere_on_disk(&r.c, wrong);
    assert_eq!(own_ssh_files(), before);
}

#[test]
fn the_password_puts_the_hubs_key_there_and_keeps_the_others() {
    // Installs for pwuser where a Linux hub is at hand; elsewhere the install has nowhere to
    // download from and fails, after the key was put there.
    let release = Release::start();
    let Some(mut r) = rig(false) else {
        return;
    };
    let before = own_ssh_files();
    // The hub makes a key of its own for this account.
    std::fs::write(r.c.dir.path().join("ssh_config"), "").unwrap();
    if let Some(release) = &release {
        r.c.hooks_mut().install_base = Some(release.base.clone());
    }
    r.c.set_password(common::live::PASSWORD);
    r.c.restart();
    let cookie = sign_in(&r.c);
    sh_ok(
        &r.sshd,
        Account::Password,
        &format!(
            "mkdir -p ~/.ssh && chmod 700 ~/.ssh && echo '{OTHER_KEY}' > ~/.ssh/authorized_keys \
             && chmod 600 ~/.ssh/authorized_keys"
        ),
    );
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Password));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        Some(PASSWORD),
    );
    let events = until_end(&mut socket, &job);
    let keys = sh_ok(&r.sshd, Account::Password, "cat ~/.ssh/authorized_keys");
    assert!(keys.contains(OTHER_KEY), "{keys}");
    assert!(keys.contains(&hub_public_key(&r.c)), "{keys}");
    nowhere_on_disk(&r.c, PASSWORD);
    assert_eq!(own_ssh_files(), before);
    if release.is_none() {
        assert_failed(&events, "INSTALL_FAILED");
        return;
    }
    let id = done(&events);
    // From now on the key logs in.
    r.c.restart();
    r.wait_state(&id, MachineState::Connected, CONNECT_WITHIN);
    nowhere_on_disk(&r.c, PASSWORD);
}

#[test]
fn root_is_refused() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Root));
    assert_eq!(probed["keyWorks"], true);
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    let steps: Vec<&Value> = events.iter().map(|e| &e["data"]["step"]).collect();
    assert_eq!(steps[..2], [&json!("connect"), &json!("system")]);
    let failed = assert_failed(&events, "ROOT_USER");
    assert_eq!(
        failed["error"]["message"],
        "Alweice Hub doesn't run as root. Use another account."
    );
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
    sh_ok(&r.sshd, Account::Root, "test ! -e /root/.alweice-hub");
}

#[test]
fn a_machine_gone_quiet_after_the_probe_is_timeout() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let quiet = Quiet::new(&mut r);
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    quiet.now(&r);
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    assert_failed(&events, "TIMEOUT");
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
}

// ---- install ----

const VERSION: &str = env!("CARGO_PKG_VERSION");
const LINUX_ASSETS: [&str; 2] = [
    "alweice-hub-x86_64-unknown-linux-musl",
    "alweice-hub-aarch64-unknown-linux-musl",
];

/// A fake Release the container installs from: this build's Linux `alweice-hub` under the
/// release's Linux asset names, their `SHA256SUMS`, and `install.sh` rendered to download from
/// it, at `<base>/install.sh` as on the Pages site.
struct Release {
    server: FakeRelease,
    base: String,
    _scripts: tempfile::TempDir,
}

impl Release {
    /// `None` (said why) without a Linux `alweice-hub` for the container.
    fn start() -> Option<Release> {
        let Some(exe) = Sshd::linux_exe() else {
            eprintln!("skipped: no Linux alweice-hub for the container");
            return None;
        };
        let exe = std::fs::read(exe).unwrap();
        let server = FakeRelease::start_on(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let assets: Vec<(&str, &[u8])> = LINUX_ASSETS.iter().map(|n| (*n, &exe[..])).collect();
        for (name, bytes) in &assets {
            server.put(VERSION, name, bytes);
        }
        server.put(VERSION, "SHA256SUMS", sha256sums(&assets).as_bytes());
        let base = server.base_for(Sshd::host_gateway());
        let scripts = tempfile::tempdir().unwrap();
        render_scripts(VERSION, &base, scripts.path());
        let script = std::fs::read(scripts.path().join("install.sh")).unwrap();
        server.put_file("/install.sh", &script);
        Some(Release {
            server,
            base,
            _scripts: scripts,
        })
    }

    /// Every download of the executable fails its checksum.
    fn break_checksum(&self) {
        let sums: String = LINUX_ASSETS
            .iter()
            .map(|name| format!("{}  {name}\n", "0".repeat(64)))
            .collect();
        self.server.put(VERSION, "SHA256SUMS", sums.as_bytes());
    }

    /// Every download of the executable hangs.
    fn hang(&self) {
        for name in LINUX_ASSETS {
            self.server.hang(VERSION, name);
        }
    }
}

/// A rig with no hub in the container, whose core installs from `release`; signed in.
fn deploy_rig(release: &Release) -> Option<(Rig, String)> {
    let mut r = rig(false)?;
    r.c.hooks_mut().install_base = Some(release.base.clone());
    let cookie = ready(&mut r, "");
    Some((r, cookie))
}

/// Whether anything of an install runs in the container: the script, or its pid file.
fn installing(sshd: &Sshd) -> bool {
    // `[.]`: the pattern must not find the shell running pgrep.
    sshd.exec(Account::Key, "pgrep -f 'install[.]sh'")
        .status
        .success()
        || sshd
            .exec(Account::Key, "test -e ~/.alweice-hub-install.pid")
            .status
            .success()
}

/// The remote hub of `keyuser` runs: its `status --json` says so.
fn remote_hub_runs(sshd: &Sshd) -> bool {
    let out = sshd.exec(
        Account::Key,
        "~/.alweice-hub/bin/alweice-hub status --json 2>/dev/null",
    );
    serde_json::from_slice::<Value>(&out.stdout).is_ok_and(|s| s["running"] == true)
}

#[test]
fn deploying_installs_the_hub_listening_on_this_machine_only() {
    let Some(release) = Release::start() else {
        return;
    };
    let Some((r, cookie)) = deploy_rig(&release) else {
        return;
    };
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let mut events = until_step(&mut socket, &job, "hub");
    // ssh said the install was over only once it was.
    assert!(!installing(&r.sshd));
    events.extend(until_end(&mut socket, &job));
    assert_eq!(
        running_steps(&events),
        ["connect", "system", "install", "hub", "connect_hub"]
    );
    let id = done(&events);
    assert_eq!(r.view(&id).state, MachineState::Connected);
    let status = r.sshd.hub_status(Account::Key);
    assert_eq!(status["running"], true, "{status}");
    let port = status["port"].as_u64().unwrap();
    assert!((7800..=7899).contains(&port), "{status}");
    let listening = sh_ok(&r.sshd, Account::Key, "ss -ltnH");
    let on_port: Vec<&str> = listening
        .lines()
        .filter(|l| l.contains(&format!(":{port} ")))
        .collect();
    assert!(!on_port.is_empty(), "{listening}");
    for line in on_port {
        assert!(line.contains(&format!("127.0.0.1:{port}")), "{listening}");
    }
    sh_ok(
        &r.sshd,
        Account::Key,
        "test ! -e ~/.alweice-hub/alweice-web && test ! -e ~/.alweice-hub/bin/alweice-web",
    );
}
#[test]
fn a_failed_install_says_why() {
    let Some(release) = Release::start() else {
        return;
    };
    release.break_checksum();
    let Some((r, cookie)) = deploy_rig(&release) else {
        return;
    };
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    let failed = assert_failed(&events, "INSTALL_FAILED");
    let log = failed["error"]["log"].as_str().unwrap();
    assert!(log.contains("Checksum mismatch"), "{log}");
    assert!(log.len() <= 4096);
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
    assert!(!remote_hub_runs(&r.sshd));
    assert!(!installing(&r.sshd));
}

#[test]
fn the_same_machine_is_added_once_at_a_time() {
    let Some(release) = Release::start() else {
        return;
    };
    release.hang();
    let Some((r, cookie)) = deploy_rig(&release) else {
        return;
    };
    let target = r.sshd.target(Account::Key);
    let first = probe(&r.c, &cookie, &target);
    let second = probe(&r.c, &cookie, &target);
    let mut socket = watch(&r.c);
    let job = start(&r.c, &cookie, first["probe"].as_str().unwrap(), "box", None);
    until_step(&mut socket, &job, "install");
    let body = add_body(second["probe"].as_str().unwrap(), "box 2", None);
    let resp = browser(&r.c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!((resp.status, resp.code()), (409, "DUPLICATE".into()));
    assert_eq!(
        resp.json()["error"]["message"],
        "This machine is already being added."
    );
    cancel(&r.c, &cookie, &job);
    assert_failed(&until_end(&mut socket, &job), "CANCELLED");
}

// ---- hub and connect_hub ----

/// The steps the job said it was running, in order.
fn running_steps(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter(|e| e["type"] == "machine.add" && e["data"]["status"] == "running")
        .map(|e| e["data"]["step"].as_str().unwrap())
        .collect()
}

/// The machine the job added: its last event is `done`, and `machine.added` came before it.
fn done(events: &[Value]) -> String {
    let last = &events.last().unwrap()["data"];
    assert_eq!(last["status"], "done", "{events:?}");
    let id = last["machine"].as_str().unwrap().to_string();
    assert_eq!(
        last,
        &json!({ "job": last["job"], "status": "done", "machine": id })
    );
    let added: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "machine.added")
        .collect();
    assert_eq!(added.len(), 1, "{events:?}");
    assert_eq!(added[0]["data"]["id"], id);
    assert_eq!(added[0]["machine"], "local");
    id
}

/// `remote_hub_id`, `dedupe_key`, `os` and `target` of the machine's row.
fn row(c: &TestCore, id: &str) -> (Option<String>, String, String, String) {
    c.db()
        .query_row(
            "SELECT remote_hub_id, dedupe_key, os, target FROM machines WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap()
}

/// Adds the container's account `a` (with `password` when given), which must be done; the
/// machine's id.
fn add_ok(r: &Rig, cookie: &str, target: &str, name: &str, password: Option<&str>) -> String {
    let probed = probe(&r.c, cookie, target);
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        cookie,
        probed["probe"].as_str().unwrap(),
        name,
        password,
    );
    let events = until_end(&mut socket, &job);
    let id = done(&events);
    assert_eq!(events.last().unwrap()["data"]["job"], job);
    id
}

/// What `GET /api/sessions` of `keyuser`'s remote hub answers, asked in the container.
fn remote_sessions(sshd: &Sshd) -> Value {
    let status = sshd.hub_status(Account::Key);
    let port = status["port"].as_u64().unwrap();
    let out = sh_ok(
        sshd,
        Account::Key,
        &format!(
            "curl -fsS -H \"Authorization: Bearer $(cat ~/.alweice-hub/token)\" \
             http://127.0.0.1:{port}/api/sessions"
        ),
    );
    serde_json::from_str(&out).unwrap()
}

#[test]
fn a_hub_already_there_is_used_as_it_is_and_added_once() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let config = dev_box_config(&r.sshd);
    let cookie = ready(&mut r, &config);
    let before = r.sshd.hub_status(Account::Key);
    assert_eq!(before["running"], true, "{before}");
    let target = r.sshd.target(Account::Key);
    let probed = probe(&r.c, &cookie, &target);
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    // No install step at all when a hub is there.
    assert_eq!(
        running_steps(&events),
        ["connect", "system", "hub", "connect_hub"]
    );
    let id = done(&events);
    let added = events
        .iter()
        .find(|e| e["type"] == "machine.added")
        .unwrap();
    assert_eq!(added["data"], json!({ "id": id, "name": "box" }));
    let hub_id = before["hubId"].as_str().unwrap().to_string();
    assert_eq!(
        row(&r.c, &id),
        (Some(hub_id.clone()), hub_id, "linux".into(), target)
    );
    assert_eq!(r.view(&id).state, MachineState::Connected);
    assert_eq!(r.sshd.hub_status(Account::Key)["pid"], before["pid"]);
    assert_eq!(host_key_lines(&r.c).len(), 1);

    // The same hub through a config Host: refused once its id is read.
    let probed = probe(&r.c, &cookie, "dev-box");
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "again",
        None,
    );
    let events = until_end(&mut socket, &job);
    let failed = assert_failed(&events, "DUPLICATE");
    assert_eq!(
        failed["error"]["message"],
        "This Hub is already on the list as \"box\"."
    );
    assert_eq!(rows(&r.c), 1);
    assert_eq!(host_key_lines(&r.c).len(), 1, "only the first machine's");
    assert_eq!(r.sshd.hub_status(Account::Key)["pid"], before["pid"]);
    assert_eq!(r.view(&id).state, MachineState::Connected);
}

#[test]
fn this_hub_itself_is_refused() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let remote = r.sshd.hub_status(Account::Key);
    r.c.db()
        .execute(
            "UPDATE hub_meta SET hub_id = ?1 WHERE id = 1",
            [remote["hubId"].as_str().unwrap()],
        )
        .unwrap();
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    let failed = assert_failed(&events, "SELF");
    assert_eq!(
        failed["error"]["message"],
        "This is the Hub you're using now."
    );
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
    // A hub that was there before is left as it was.
    assert_eq!(r.sshd.hub_status(Account::Key)["pid"], remote["pid"]);
}

/// [`Sshd::install_hub`] with `--port auto`: another account's hub holds the default port.
fn install_hub_auto(sshd: &Sshd, a: Account) {
    let exe = Sshd::linux_exe().unwrap();
    let copy = format!("/tmp/alweice-hub-{}", sshd.user(a));
    let docker = |args: &[&str]| {
        let out = std::process::Command::new("docker")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "docker {args:?}: {out:?}");
    };
    docker(&[
        "cp",
        &exe.to_string_lossy(),
        &format!("{}:{copy}", sshd.id()),
    ]);
    docker(&["exec", sshd.id(), "chown", sshd.user(a), &copy]);
    docker(&["exec", sshd.id(), "chmod", "755", &copy]);
    sh_ok(sshd, a, &format!("cd ~ && {copy} install --port auto"));
}

#[test]
fn another_account_on_the_same_host_is_another_machine() {
    let Some(mut r) = rig(true) else {
        return;
    };
    install_hub_auto(&r.sshd, Account::Password);
    let cookie = ready(&mut r, "");
    let first = add_ok(&r, &cookie, &r.sshd.target(Account::Key), "key", None);
    let second = add_ok(
        &r,
        &cookie,
        &r.sshd.target(Account::Password),
        "pw",
        Some(PASSWORD),
    );
    assert_eq!(rows(&r.c), 2);
    let (key_hub, ..) = row(&r.c, &first);
    let (pw_hub, ..) = row(&r.c, &second);
    assert_eq!(
        key_hub.as_deref(),
        r.sshd.hub_status(Account::Key)["hubId"].as_str()
    );
    assert_eq!(
        pw_hub.as_deref(),
        r.sshd.hub_status(Account::Password)["hubId"].as_str()
    );
    assert_ne!(key_hub, pw_hub);
    r.wait_state(&second, MachineState::Connected, CONNECT_WITHIN);
}

#[test]
fn a_machine_removed_and_added_again_keeps_its_hub_and_data() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let target = r.sshd.target(Account::Key);
    let first = add_ok(&r, &cookie, &target, "box", None);
    let (hub_id, ..) = row(&r.c, &first);
    let status = r.sshd.hub_status(Account::Key);
    let sessions = remote_sessions(&r.sshd);

    let path = format!("/api/machines/{first}");
    let resp = browser(&r.c, &cookie, "DELETE", &path, None);
    assert_eq!(resp.status, 204, "{}", resp.body);
    assert_eq!(rows(&r.c), 0);

    let second = add_ok(&r, &cookie, &target, "box", None);
    assert_ne!(second, first);
    assert_eq!(row(&r.c, &second).0, hub_id);
    assert_eq!(remote_sessions(&r.sshd), sessions);
    assert_eq!(r.sshd.hub_status(Account::Key)["pid"], status["pid"]);
}

#[test]
fn a_hub_installed_by_a_job_that_fails_later_is_removed() {
    let Some(release) = Release::start() else {
        return;
    };
    let Some((mut r, _)) = deploy_rig(&release) else {
        return;
    };
    // The hub the job installs has an id nobody knows beforehand: it reads this one instead,
    // which a machine on the list has.
    r.c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id, dedupe_key,
                                   os, created_at)
             VALUES ('m', 'listed', ?1, 'alweice-listed', 'dup-for-test', 'dup-for-test',
                     'linux', 1)",
            [format!("u@127.0.0.1:{}", free_port())],
        )
        .unwrap();
    r.c.hooks_mut().add_hub_id = Some("dup-for-test".into());
    r.c.restart();
    let cookie = sign_in(&r.c);
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    assert!(running_steps(&events).contains(&"install"), "{events:?}");
    let failed = assert_failed(&events, "DUPLICATE");
    assert_eq!(
        failed["error"]["message"],
        "This Hub is already on the list as \"listed\"."
    );
    assert_eq!(rows(&r.c), 1);
    assert!(host_key_lines(&r.c).is_empty());
    sh_ok(&r.sshd, Account::Key, "test ! -e ~/.alweice-hub");
}

// ---- cancelling and redeploying ----

fn cancel(c: &TestCore, cookie: &str, job: &str) {
    let path = format!("/api/machines/jobs/{job}");
    let r = browser(c, cookie, "DELETE", &path, None);
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn cancelling_a_job_that_is_not_there_is_not_found() {
    let c = core();
    let cookie = sign_in(&c);
    let r = browser(&c, &cookie, "DELETE", "/api/machines/jobs/nope", None);
    assert_eq!(
        (r.status, r.code()),
        (404, "NOT_FOUND".into()),
        "{}",
        r.body
    );
}

#[test]
fn redeploying_a_machine_not_on_the_list_is_machine_not_found() {
    let c = core();
    let cookie = sign_in(&c);
    let r = browser(
        &c,
        &cookie,
        "POST",
        "/api/machines/nope/redeploy",
        Some("{}"),
    );
    assert_eq!(
        (r.status, r.code()),
        (404, "MACHINE_NOT_FOUND".into()),
        "{}",
        r.body
    );
}

#[test]
fn a_job_cancelled_at_once_leaves_nothing() {
    let Some(mut r) = rig(false) else {
        return;
    };
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    cancel(&r.c, &cookie, &job);
    let events = until_end(&mut socket, &job);
    let failed = assert_failed(&events, "CANCELLED");
    assert_eq!(failed["error"]["message"], "Cancelled.");
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
    // Gone: cancelling it again finds nothing.
    let path = format!("/api/machines/jobs/{job}");
    assert_eq!(browser(&r.c, &cookie, "DELETE", &path, None).status, 404);
}

#[test]
fn a_cancelled_install_is_ended_and_removed() {
    let Some(release) = Release::start() else {
        return;
    };
    release.hang();
    let Some((r, cookie)) = deploy_rig(&release) else {
        return;
    };
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    until_step(&mut socket, &job, "install");
    // The download hangs: the install is under way.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !r.sshd.exec(Account::Key, "pgrep -x curl").status.success() {
        assert!(Instant::now() < deadline, "no download");
        std::thread::sleep(Duration::from_millis(200));
    }
    cancel(&r.c, &cookie, &job);
    let events = until_end(&mut socket, &job);
    assert_failed(&events, "CANCELLED");
    assert!(!installing(&r.sshd));
    assert!(!r.sshd.exec(Account::Key, "pgrep -x curl").status.success());
    sh_ok(&r.sshd, Account::Key, "test ! -e ~/.alweice-hub");
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
}

#[test]
fn cancelling_leaves_a_hub_that_was_there_running() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let hold = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    r.c.hooks_mut().add_hold = Some(hold.clone());
    let cookie = ready(&mut r, "");
    let before = r.sshd.hub_status(Account::Key);
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    until_step(&mut socket, &job, "hub");
    // The job's forward is open (its remote command waits): the job holds after the hubId.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !r.remote_cat() {
        assert!(Instant::now() < deadline, "no forward");
        std::thread::sleep(Duration::from_millis(200));
    }
    cancel(&r.c, &cookie, &job);
    let events = until_end(&mut socket, &job);
    assert_failed(&events, "CANCELLED");
    assert_eq!(rows(&r.c), 0);
    assert!(host_key_lines(&r.c).is_empty());
    let after = r.sshd.hub_status(Account::Key);
    assert_eq!(
        (after["running"].clone(), after["pid"].clone()),
        (json!(true), before["pid"].clone())
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while r.remote_cat() {
        assert!(Instant::now() < deadline, "the forward is still open");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn redeploying_installs_the_missing_hub_and_connects() {
    let Some(release) = Release::start() else {
        return;
    };
    let Some((mut r, _)) = deploy_rig(&release) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    let cookie = sign_in(&r.c);
    let view = r.wait_state("m", MachineState::Offline, CONNECT_WITHIN);
    assert_eq!(view.reason, Some(Reason::HubMissing));
    let mut socket = watch(&r.c);
    let resp = browser(
        &r.c,
        &cookie,
        "POST",
        "/api/machines/m/redeploy",
        Some("{}"),
    );
    assert_eq!(resp.status, 202, "{}", resp.body);
    let job = resp.json()["job"].as_str().unwrap().to_string();
    assert_eq!(resp.json(), json!({ "job": job }));
    let events = until_end(&mut socket, &job);
    assert!(running_steps(&events).contains(&"install"), "{events:?}");
    assert_eq!(
        events.last().unwrap()["data"],
        json!({ "job": job, "status": "done", "machine": "m" })
    );
    assert!(events.iter().all(|e| e["type"] != "machine.added"));
    assert_eq!(r.view("m").state, MachineState::Connected);
    assert_eq!(rows(&r.c), 1);
    assert_eq!(r.sshd.hub_status(Account::Key)["running"], true);
}

/// Makes the container stop answering, as a machine dropping off the network does. Elsewhere
/// the container's network goes down; on Linux that is refused at once ("No route to host"),
/// so there the core runs an `ssh` that, from [`Quiet::now`] on, does what ssh does when
/// nothing answers: it waits out its `ConnectTimeout` (10 s) and says the connection timed out.
/// `ssh -G` (reading the config) connects nowhere and runs as it is.
struct Quiet {
    flag: Option<PathBuf>,
}

impl Quiet {
    /// Before the core's next restart.
    fn new(r: &mut Rig) -> Quiet {
        if hub_platform::host_os() != hub_platform::HostOs::Linux {
            return Quiet { flag: None };
        }
        let path = std::env::var_os("PATH");
        let find = |name| hub_platform::find_executable(name, path.as_deref()).unwrap();
        let flag = r.c.dir.path().join("quiet");
        let script = r.c.dir.path().join("quiet-ssh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\ncase \" $* \" in *\" -G \"*) ;; *) if [ -e '{}' ]; then sleep 10; \
                 echo 'ssh: connect to host 127.0.0.1 port 22: Connection timed out' >&2; \
                 exit 255; fi ;; esac\nexec '{}' \"$@\"\n",
                flag.display(),
                find("ssh").display()
            ),
        )
        .unwrap();
        let chmod = std::process::Command::new("chmod")
            .arg("755")
            .arg(&script)
            .status()
            .unwrap();
        assert!(chmod.success());
        r.c.hooks_mut().ssh_programs = Some((script, find("ssh-keygen")));
        Quiet { flag: Some(flag) }
    }

    fn now(&self, r: &Rig) {
        match &self.flag {
            Some(flag) => std::fs::write(flag, "").unwrap(),
            None => r.sshd.disconnect_network(),
        }
    }
}

#[test]
fn a_data_folder_that_was_there_is_kept_when_a_job_fails_after_installing() {
    let Some(release) = Release::start() else {
        return;
    };
    let Some(mut r) = rig(true) else {
        return;
    };
    // Uninstalled without --purge: the data stays, the machine has no hub.
    sh_ok(
        &r.sshd,
        Account::Key,
        "~/.alweice-hub/bin/alweice-hub uninstall && touch ~/.alweice-hub/kept \
         && test ! -e ~/.alweice-hub/bin/alweice-hub",
    );
    r.c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id, dedupe_key,
                                   os, created_at)
             VALUES ('m', 'listed', ?1, 'alweice-listed', 'dup-for-test', 'dup-for-test',
                     'linux', 1)",
            [format!("u@127.0.0.1:{}", free_port())],
        )
        .unwrap();
    r.c.hooks_mut().add_hub_id = Some("dup-for-test".into());
    r.c.hooks_mut().install_base = Some(release.base.clone());
    let cookie = ready(&mut r, "");
    let probed = probe(&r.c, &cookie, &r.sshd.target(Account::Key));
    let mut socket = watch(&r.c);
    let job = start(
        &r.c,
        &cookie,
        probed["probe"].as_str().unwrap(),
        "box",
        None,
    );
    let events = until_end(&mut socket, &job);
    assert!(running_steps(&events).contains(&"install"), "{events:?}");
    assert_failed(&events, "DUPLICATE");
    // The hub the job installed is gone again; the data it found is not.
    sh_ok(
        &r.sshd,
        Account::Key,
        "test -e ~/.alweice-hub/kept && test ! -e ~/.alweice-hub/bin/alweice-hub",
    );
    assert!(!remote_hub_runs(&r.sshd));
}

/// PRD-59, over real SSH: a hub that is no official release is added offline, connects once the
/// user chose its program, and needs no choice when its program is the official one.
#[test]
fn a_hub_that_is_no_official_release_is_added_offline() {
    let Some(mut r) = rig(true) else {
        return;
    };
    let cookie = ready(&mut r, "");
    r.c.updater
        .set_release(self_update::Release::Hashes(vec!["0".repeat(64)]));
    let id = add_ok(&r, &cookie, &r.sshd.target(Account::Key), "box", None);
    let view = r.view(&id);
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::Unofficial))
    );
    let exe = sh_ok(
        &r.sshd,
        Account::Key,
        "sha256sum ~/.alweice-hub/bin/alweice-hub",
    );
    let exe = exe.split(' ').next().unwrap().to_string();
    assert_eq!(view.held_build.as_deref(), Some(exe.as_str()));

    let resp = browser(
        &r.c,
        &cookie,
        "POST",
        &format!("/api/machines/{id}/trust-build"),
        Some(&json!({ "build": exe }).to_string()),
    );
    assert_eq!(resp.status, 202, "{}", resp.body);
    let connected = |r: &Rig| {
        let view = r.wait_state(&id, MachineState::Connected, CONNECT_WITHIN);
        view.warnings.iter().any(|w| w["kind"] == "unofficial")
    };
    assert!(connected(&r));
    // The choice is kept.
    r.c.restart();
    assert!(connected(&r));

    // Another account's program on the same port at another address is not the hub.
    let port = r.sshd.hub_status(Account::Key)["port"].as_u64().unwrap();
    let other = format!("/usr/sbin/sshd -o ListenAddress=$(hostname -i | cut -d' ' -f1):{port}");
    sh_ok(&r.sshd, Account::Root, &other);
    r.c.updater
        .set_release(self_update::Release::Hashes(vec![exe]));
    r.disconnect(&id, Reason::Disconnected);
    r.connect(&id);
    assert!(!connected(&r));
}
