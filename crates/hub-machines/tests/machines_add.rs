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
use hub_ssh::testing::{Account, Sshd};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{self, Message};

const JOB_WITHIN: Duration = Duration::from_secs(360);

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

fn add_body(probe: &str, name: &str, password: Option<&str>) -> String {
    let mut body = json!({ "probe": probe, "name": name });
    if let Some(password) = password {
        body["password"] = json!(password);
    }
    body.to_string()
}

fn start(c: &TestCore, cookie: &str, probe: &str, name: &str, password: Option<&str>) -> String {
    let body = add_body(probe, name, password);
    let r = browser(c, cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(r.status, 202, "{}", r.body);
    let job = r.json()["job"].as_str().unwrap().to_string();
    assert_eq!(r.json(), json!({ "job": job }));
    job
}

fn watch(c: &TestCore) -> Socket {
    let mut socket =
        try_connect(c, "since=999999999999", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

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

fn until_end(socket: &mut Socket, job: &str) -> Vec<Value> {
    read_job(socket, job, JOB_WITHIN, ended)
}

fn until_step(socket: &mut Socket, job: &str, step: &str) -> Vec<Value> {
    let events = read_job(socket, job, JOB_WITHIN, |e| {
        ended(e) || e["data"]["step"] == step
    });
    let last = events.last().unwrap();
    assert_eq!(last["data"]["step"], step, "{events:?}");
    events
}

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

fn host_key_lines(c: &TestCore) -> Vec<String> {
    std::fs::read_to_string(c.data_dir().join("ssh").join("known_hosts"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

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

    let body = add_body(probe_id, "box", None);
    let resp = browser(&r.c, &cookie, "POST", "/api/machines", Some(&body));
    assert_eq!(resp.code(), "PROBE_EXPIRED");
    nowhere_on_disk(&r.c, wrong);
    assert_eq!(own_ssh_files(), before);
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

const VERSION: &str = env!("CARGO_PKG_VERSION");
const LINUX_ASSETS: [&str; 2] = [
    "alweice-hub-x86_64-unknown-linux-musl",
    "alweice-hub-aarch64-unknown-linux-musl",
];

struct Release {
    server: FakeRelease,
    base: String,
    _scripts: tempfile::TempDir,
}

impl Release {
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

    fn hang(&self) {
        for name in LINUX_ASSETS {
            self.server.hang(VERSION, name);
        }
    }
}

fn deploy_rig(release: &Release) -> Option<(Rig, String)> {
    let mut r = rig(false)?;
    r.c.hooks_mut().install_base = Some(release.base.clone());
    let cookie = ready(&mut r, "");
    Some((r, cookie))
}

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
fn running_steps(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter(|e| e["type"] == "machine.add" && e["data"]["status"] == "running")
        .map(|e| e["data"]["step"].as_str().unwrap())
        .collect()
}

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

fn cancel(c: &TestCore, cookie: &str, job: &str) {
    let path = format!("/api/machines/jobs/{job}");
    let r = browser(c, cookie, "DELETE", &path, None);
    assert_eq!(r.status, 204, "{}", r.body);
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

#[test]
fn a_data_folder_that_was_there_is_kept_when_a_job_fails_after_installing() {
    let Some(release) = Release::start() else {
        return;
    };
    let Some(mut r) = rig(true) else {
        return;
    };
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
    sh_ok(
        &r.sshd,
        Account::Key,
        "test -e ~/.alweice-hub/kept && test ! -e ~/.alweice-hub/bin/alweice-hub",
    );
    assert!(!remote_hub_runs(&r.sshd));
}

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
    r.c.restart();
    assert!(connected(&r));

    let port = r.sshd.hub_status(Account::Key)["port"].as_u64().unwrap();
    let other = format!("/usr/sbin/sshd -o ListenAddress=$(hostname -i | cut -d' ' -f1):{port}");
    sh_ok(&r.sshd, Account::Root, &other);
    r.c.updater
        .set_release(self_update::Release::Hashes(vec![exe]));
    r.disconnect(&id, Reason::Disconnected);
    r.connect(&id);
    assert!(!connected(&r));
}
