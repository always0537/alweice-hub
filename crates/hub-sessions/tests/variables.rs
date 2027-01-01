#![cfg(feature = "testing")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::machines::browser;
use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect, wait_until};
use serde_json::{Value, json};

const VARIABLES: &str = "/api/variables";
const VALUE: &str = "/api/variables/value";
const REMOVE: &str = "/api/variables/remove";

fn core() -> (TestCore, String) {
    let mut c = common::start();
    c.hooks_mut().variables_every = Some(Duration::from_millis(50));
    c.set_password(common::live::PASSWORD);
    c.restart();
    let cookie = sign_in(&c);
    (c, cookie)
}

fn add(c: &TestCore, cookie: &str, kind: &str, dir: Option<&Path>, name: &str) -> String {
    let body = json!({"kind": kind, "dir": dir.map(Path::to_string_lossy), "name": name});
    let r = browser(c, cookie, "POST", "/api/agents", Some(&body.to_string()));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

/// Spelled as the system does: a temporary folder can have a short name in its path
/// (`C:\Users\RUNNER~1`).
fn folder(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    let real = fs::canonicalize(&dir).unwrap();
    hub_platform::normalize_dir(&real.to_string_lossy(), &c.home()).unwrap()
}

fn agent(c: &TestCore, cookie: &str, kind: &str, name: &str) -> (String, PathBuf) {
    let dir = folder(c, name);
    let id = add(c, cookie, kind, Some(&dir), name);
    let file = match kind {
        "claude" => "settings.json",
        _ => "config.toml",
    };
    (id, dir.join(file))
}

fn store(c: &TestCore, name: &str, agent: Option<&str>, value: &str) {
    c.db()
        .execute(
            "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (name, ifnull(agent_id, '')) DO UPDATE SET value = excluded.value",
            (name, agent, value),
        )
        .unwrap();
}

fn variables_in(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    if path.ends_with("settings.json") {
        let text = text.trim_start_matches('\u{feff}');
        let settings: Value = serde_json::from_str(text).unwrap_or_default();
        let env = settings["env"].as_object().cloned().unwrap_or_default();
        let text = |v: Value| v.as_str().unwrap().to_string();
        return env.into_iter().map(|(k, v)| (k, text(v))).collect();
    }
    let table = text.split("[shell_environment_policy.set]").nth(1);
    let lines = table.unwrap_or_default().lines().skip(1);
    lines
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once(" = "))
        .map(|(k, v)| (k.to_string(), v.trim_matches('"').to_string()))
        .collect()
}

fn has(path: &Path, want: &[(&str, &str)]) -> bool {
    let want = want.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    variables_in(path) == want.collect()
}

fn wait_for(path: &Path, want: &[(&str, &str)]) {
    let what = format!("{want:?} in {}", path.display());
    wait_until(&what, || has(path, want));
}

fn get(c: &TestCore, cookie: &str) -> Value {
    let r = browser(c, cookie, "GET", VARIABLES, None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.all("cache-control"), ["no-store"]);
    r.json()
}

fn error(c: &TestCore, cookie: &str, id: &str) -> Option<String> {
    let agents = get(c, cookie)["agents"].as_array().unwrap().clone();
    let agent = agents.iter().find(|agent| agent["id"] == id).unwrap();
    agent["error"].as_str().map(str::to_string)
}

fn value(c: &TestCore, cookie: &str, name: &str, agent: Option<&str>) -> Resp {
    let body = json!({"name": name, "agent": agent}).to_string();
    browser(c, cookie, "POST", VALUE, Some(&body))
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

fn events(c: &TestCore) -> Socket {
    let since = format!("since={}", c.state().sessions.seq());
    let mut socket = try_connect(c, &since, &[("Cookie", &sign_in(c))]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// `false` where Windows does not let this user make a link.
fn link(target: &Path, at: &Path) -> bool {
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            eprintln!("skipped: no right to make links here");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

fn is_root(c: &TestCore) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(c.home()).unwrap().uid() == 0
    }
    #[cfg(windows)]
    {
        let _ = c;
        false
    }
}

fn set_read_only(path: &Path, read_only: bool) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(if read_only { 0o444 } else { 0o644 });
    }
    #[cfg(windows)]
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn what_cannot_be_changed_is_said_of_it_alone() {
    let (c, cookie) = core();
    let mut broken: Vec<(String, PathBuf, Option<Vec<u8>>, &str)> = Vec::new();
    for (kind, name, bytes, why) in [
        (
            "claude",
            "json",
            b"{".to_vec(),
            "settings.json could not be read as JSON",
        ),
        (
            "codex",
            "toml",
            b"a = ".to_vec(),
            "config.toml could not be read as TOML",
        ),
        (
            "claude",
            "large",
            vec![b' '; 1024 * 1024 + 1],
            "settings.json is larger than 1 MiB",
        ),
        (
            "codex",
            "latin",
            b"# caf\xe9".to_vec(),
            "config.toml is not UTF-8 text",
        ),
    ] {
        let (id, path) = agent(&c, &cookie, kind, name);
        fs::write(&path, &bytes).unwrap();
        broken.push((id, path, Some(bytes), why));
    }
    let (id, path) = agent(&c, &cookie, "claude", "folder");
    fs::create_dir(&path).unwrap();
    broken.push((id, path, None, "settings.json is not a file"));
    let read_only = (!is_root(&c)).then(|| {
        let (id, path) = agent(&c, &cookie, "claude", "read-only");
        fs::write(&path, "{}").unwrap();
        set_read_only(&path, true);
        let why = "settings.json: permission denied";
        broken.push((id, path.clone(), Some(b"{}".to_vec()), why));
        path
    });
    let kept = c.data_dir().join("kept.json");
    fs::write(&kept, "{}").unwrap();
    let (id, linked) = agent(&c, &cookie, "claude", "linked");
    let has_link = link(&kept, &linked);
    if has_link {
        let why = "settings.json is in a folder the Hub keeps to itself";
        broken.push((id, linked.clone(), Some(b"{}".to_vec()), why));
    }
    let (good, good_path) = agent(&c, &cookie, "claude", "good");

    store(&c, "X", None, "x");
    wait_for(&good_path, &[("X", "x")]);
    for (id, path, bytes, why) in &broken {
        wait_until(why, || error(&c, &cookie, id).is_some());
        assert_eq!(error(&c, &cookie, id).as_deref(), Some(*why));
        assert_eq!(&fs::read(path).ok(), bytes, "{why}");
    }
    assert_eq!(error(&c, &cookie, &good), None);

    if let Some(path) = read_only {
        set_read_only(&path, false);
    }
    for (_, path, _, _) in &broken {
        if path.is_dir() {
            fs::remove_dir(path).unwrap();
        } else {
            fs::remove_file(path).unwrap();
        }
    }
    for (id, path, _, why) in &broken {
        wait_for(path, &[("X", "x")]);
        wait_until(why, || error(&c, &cookie, id).is_none());
    }
    assert_eq!(fs::read(&kept).unwrap(), b"{}");
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_a_file_made_for_variables() {
    use std::os::unix::fs::PermissionsExt;
    let (c, cookie) = core();
    let (_, made) = agent(&c, &cookie, "claude", "made");
    let (_, there) = agent(&c, &cookie, "codex", "there");
    fs::write(&there, "").unwrap();
    fs::set_permissions(&there, fs::Permissions::from_mode(0o640)).unwrap();
    store(&c, "X", None, "x");
    for (path, mode) in [(&made, 0o600), (&there, 0o640)] {
        wait_for(path, &[("X", "x")]);
        let meta = fs::metadata(path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o7777, mode);
    }
}

fn routes() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("GET", VARIABLES, Value::Null),
        ("POST", VALUE, json!({"name": "X", "agent": null})),
        (
            "PUT",
            VARIABLES,
            json!({"set": [{"name": "Y", "agent": null, "value": "y"}]}),
        ),
        ("POST", REMOVE, json!({"name": "X", "agent": null})),
    ]
}

#[test]
fn every_route_takes_a_signed_in_browser() {
    let (c, cookie) = core();
    store(&c, "X", None, "x");
    let send = |headers: &[(&str, &str)]| -> Vec<Resp> {
        let ask = |(method, path, body): (&str, &str, Value)| {
            let body = body.to_string();
            let body = (method != "GET").then_some(&*body);
            c.req(method, path, &[headers, &[JSON]].concat(), body)
        };
        routes().into_iter().map(ask).collect()
    };
    for r in send(&[]) {
        assert_eq!(r.status, 401);
    }
    let bearer = ("Authorization", &*c.bearer());
    for r in send(&[bearer]) {
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for r in send(&[("Cookie", &cookie)]) {
        assert_error(&r, 423, "LOCKED");
    }
    let stored = get(&c, &sign_in(&c))["variables"].clone();
    assert_eq!(stored, json!([{"name": "X", "shared": true, "own": []}]));
    for r in send(&[bearer, ("X-Alweice-Via", "browser")]) {
        assert_eq!(r.status, 200, "{}", r.body);
    }
}

fn put(c: &TestCore, cookie: &str, set: &Value) -> Resp {
    let body = json!({ "set": set }).to_string();
    browser(c, cookie, "PUT", VARIABLES, Some(&body))
}

fn set(c: &TestCore, cookie: &str, name: &str, agent: Option<&str>, value: &str) -> Value {
    let set = json!([{"name": name, "agent": agent, "value": value}]);
    let r = put(c, cookie, &set);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.all("cache-control"), ["no-store"]);
    r.json()
}

fn quiet_core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

#[test]
fn values_are_set_and_are_in_the_files_at_once() {
    let (c, cookie) = quiet_core();
    let (claude, settings) = agent(&c, &cookie, "claude", "claude");
    let (codex, config) = agent(&c, &cookie, "codex", "codex");
    set(&c, &cookie, "OLD", None, "before");
    let values = json!([
        {"name": "OLD", "agent": null, "value": "after"},
        {"name": "OWN", "agent": codex, "value": "mine"},
        {"name": "BOTH", "agent": null, "value": "shared"},
        {"name": "BOTH", "agent": claude, "value": "first"},
        {"name": "BOTH", "agent": claude, "value": "last"},
    ]);
    for _ in 0..2 {
        let r = put(&c, &cookie, &values);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json(), get(&c, &cookie));
        assert_eq!(
            r.json()["variables"],
            json!([
                {"name": "BOTH", "shared": true, "own": [claude]},
                {"name": "OLD", "shared": true, "own": []},
                {"name": "OWN", "shared": false, "own": [codex]},
            ])
        );
        assert!(has(&settings, &[("BOTH", "last"), ("OLD", "after")]));
        let want = [("BOTH", "shared"), ("OLD", "after"), ("OWN", "mine")];
        assert!(has(&config, &want));
    }
}

fn remove(c: &TestCore, cookie: &str, name: &str, agent: Option<&str>) -> Value {
    let body = json!({"name": name, "agent": agent}).to_string();
    let r = browser(c, cookie, "POST", REMOVE, Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.all("cache-control"), ["no-store"]);
    let mut answer = r.json();
    let failed = answer.as_object_mut().unwrap().remove("failed").unwrap();
    assert_eq!(answer, get(c, cookie));
    failed
}

#[test]
fn a_variable_of_the_users_own_is_left_alone() {
    let (c, cookie) = quiet_core();
    let (_, settings) = agent(&c, &cookie, "claude", "claude");
    let (codex, config) = agent(&c, &cookie, "codex", "codex");
    let theirs = "{ \"env\":{\"TOKEN\" :\"typed by hand\"} }";
    fs::write(&settings, theirs).unwrap();
    let untouched = || assert_eq!(fs::read_to_string(&settings).unwrap(), theirs);

    set(&c, &cookie, "TOKEN", Some(&codex), "hub");
    assert!(has(&config, &[("TOKEN", "hub")]));
    untouched();
    assert_eq!(remove(&c, &cookie, "TOKEN", Some(&codex)), json!([]));
    assert!(has(&config, &[]));
    untouched();
    set(&c, &cookie, "TOKEN", Some(&codex), "hub");
    assert_eq!(remove(&c, &cookie, "TOKEN", None), json!([]));
    assert!(has(&config, &[]));
    untouched();
    assert_eq!(remove(&c, &cookie, "TOKEN", None), json!([]));
    untouched();
}

#[test]
fn a_value_is_nowhere_but_where_it_belongs() {
    const SECRET: &str = "s3cret-Zq81";
    let (c, cookie) = quiet_core();
    let (id, path) = agent(&c, &cookie, "claude", "work");
    let mut told_of = events(&c);
    let mut seen = String::new();
    let answer = set(&c, &cookie, "X", None, SECRET);
    seen += &answer.to_string();
    seen += &set(&c, &cookie, "X", Some(&id), SECRET).to_string();
    assert_eq!(value(&c, &cookie, "X", None).json()["value"], SECRET);
    let broken = format!("{{\"env\": {{\"X\": \"{SECRET}\" oops");
    fs::write(&path, broken).unwrap();
    seen += &set(&c, &cookie, "X", None, SECRET).to_string();
    seen += &remove(&c, &cookie, "X", None).to_string();
    let bad = json!([{"name": "=", "agent": null, "value": SECRET}]);
    seen += &put(&c, &cookie, &bad).body;
    let bad = json!([{"name": SECRET, "agent": 1, "value": SECRET}]);
    seen += &put(&c, &cookie, &bad).body;
    seen += &get(&c, &cookie).to_string();
    assert!(seen.contains("could not be read as JSON"), "{seen}");
    fs::remove_file(&path).unwrap();
    seen += &remove(&c, &cookie, "X", None).to_string();
    c.db().execute("DROP TABLE agent_variables", []).unwrap();
    let r = browser(&c, &cookie, "GET", VARIABLES, None);
    assert_error(&r, 500, "INTERNAL");

    let last = c.state().sessions.publish("the.last", None, json!({}));
    loop {
        let event = next(&mut told_of);
        seen += &event.to_string();
        if event["seq"] == last {
            break;
        }
    }
    assert!(seen.contains("variables.changed"));
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(log.contains("read the agents' variables"), "{log}");
    assert!(!seen.contains(SECRET) && !log.contains(SECRET));
}
