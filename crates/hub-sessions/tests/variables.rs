//! The agents' variables (PRD-68): that their settings files are kept in step with the database, and
//! `/api/variables*` over real HTTP.
//! Every agent here has its folder in the core's temporary home. What is told of another machine is
//! tested in hub-core.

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
const MISSING: &str = "its folder is missing";

/// A core that syncs all the time, with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let mut c = common::start();
    c.hooks_mut().variables_every = Some(Duration::from_millis(50));
    c.set_password(common::live::PASSWORD);
    c.restart();
    let cookie = sign_in(&c);
    (c, cookie)
}

/// Registers an agent; its id.
fn add(c: &TestCore, cookie: &str, kind: &str, dir: Option<&Path>, name: &str) -> String {
    let body = json!({"kind": kind, "dir": dir.map(Path::to_string_lossy), "name": name});
    let r = browser(c, cookie, "POST", "/api/agents", Some(&body.to_string()));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

/// A new folder in the home folder, spelled as the system does: a temporary folder can have a
/// short name in its path (`C:\Users\RUNNER~1`).
fn folder(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    let real = fs::canonicalize(&dir).unwrap();
    hub_platform::normalize_dir(&real.to_string_lossy(), &c.home()).unwrap()
}

/// An agent in a folder of its own, `name` for both: its id and its settings file.
fn agent(c: &TestCore, cookie: &str, kind: &str, name: &str) -> (String, PathBuf) {
    let dir = folder(c, name);
    let id = add(c, cookie, kind, Some(&dir), name);
    let file = match kind {
        "claude" => "settings.json",
        _ => "config.toml",
    };
    (id, dir.join(file))
}

/// Puts a value in the database, as a core that stopped halfway leaves it.
fn store(c: &TestCore, name: &str, agent: Option<&str>, value: &str) {
    c.db()
        .execute(
            "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (name, ifnull(agent_id, '')) DO UPDATE SET value = excluded.value",
            (name, agent, value),
        )
        .unwrap();
}

/// Puts `text` in the file at `path` in one step, so that no sync sees half of it.
fn swap(path: &Path, text: &str) {
    let new = path.with_extension("new");
    fs::write(&new, text).unwrap();
    // Windows refuses while a sync has the file open.
    wait_until("the file to be free", || fs::rename(&new, path).is_ok());
}

/// The variables in a settings file; empty when it is not there.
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

/// Why the agent's file could not be brought in step, as the web app is told.
fn error(c: &TestCore, cookie: &str, id: &str) -> Option<String> {
    let agents = get(c, cookie)["agents"].as_array().unwrap().clone();
    let agent = agents.iter().find(|agent| agent["id"] == id).unwrap();
    agent["error"].as_str().map(str::to_string)
}

/// Asks for one value.
fn value(c: &TestCore, cookie: &str, name: &str, agent: Option<&str>) -> Resp {
    let body = json!({"name": name, "agent": agent}).to_string();
    browser(c, cookie, "POST", VALUE, Some(&body))
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

/// The events from now on.
fn events(c: &TestCore) -> Socket {
    let since = format!("since={}", c.state().sessions.seq());
    let mut socket = try_connect(c, &since, &[("Cookie", &sign_in(c))]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// The next event of the variables; it says nothing but that something changed.
fn told(socket: &mut Socket) {
    loop {
        let event = next(socket);
        if event["type"] == "variables.changed" {
            assert_eq!(event["data"], json!({}));
            assert_eq!(event["session"], Value::Null);
            return;
        }
    }
}

/// A link at `at` to `target`; `false` (said why) where Windows does not let this user make one.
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

/// Whether nothing is read-only for this user.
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
fn without_variables_no_file_is_touched() {
    let (c, cookie) = core();
    let dir = folder(&c, "claude");
    let path = dir.join("settings.json");
    // Not as the Hub would write it.
    let text = "{ \"env\":{\"MINE\" :\"1\"} }";
    fs::write(&path, text).unwrap();
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    let mut socket = events(&c);
    add(&c, &cookie, "claude", Some(&dir), "claude");
    let (_, config) = agent(&c, &cookie, "codex", "codex");
    // Told of the new agents: a sync is over.
    told(&mut socket);
    // One with a variable: at least one more is, and that one wrote.
    let (other, other_path) = agent(&c, &cookie, "claude", "other");
    store(&c, "X", Some(&other), "x");
    wait_for(&other_path, &[("X", "x")]);
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
    assert!(!config.exists());
}

#[test]
fn a_file_is_brought_back_in_step() {
    let mut c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    let (_, settings) = agent(&c, &cookie, "claude", "claude");
    let (_, config) = agent(&c, &cookie, "codex", "codex");
    let json = r#"{"model": "m", "env": {"MINE": "1", "X": "old"}}"#;
    let toml = "model = \"m\"\n\n[shell_environment_policy.set]\nMINE = \"1\"\nX = \"old\"\n";
    let change = |settings: &Path, config: &Path| {
        swap(settings, json);
        swap(config, toml);
    };
    let want = [("MINE", "1"), ("X", "new")];
    let in_step = |c: &TestCore| {
        wait_for(&settings, &want);
        wait_for(&config, &want);
        let text = fs::read_to_string(&settings).unwrap();
        assert_eq!(text, json.replace("old", "new"));
        let text = fs::read_to_string(&config).unwrap();
        assert_eq!(text, toml.replace("old", "new"));
        c.port
    };

    // While the core did not run. The next sync after its start is a minute away.
    c.stop();
    change(&settings, &config);
    store(&c, "X", None, "new");
    c.restart();
    in_step(&c);

    // While it runs.
    c.hooks_mut().variables_every = Some(Duration::from_millis(50));
    c.restart();
    change(&settings, &config);
    in_step(&c);
    swap(&settings, r#"{"env": {"MINE": "1"}}"#);
    fs::remove_file(&config).unwrap();
    wait_for(&settings, &want);
    wait_for(&config, &want[1..]);
}

#[test]
fn each_agent_gets_its_own_values() {
    let (c, cookie) = core();
    let (_, first) = agent(&c, &cookie, "claude", "first");
    let (second, second_path) = agent(&c, &cookie, "claude", "second");
    let (_, config) = agent(&c, &cookie, "codex", "codex");
    let agy = c.home().join(".gemini");
    fs::create_dir(&agy).unwrap();
    let agy_id = add(&c, &cookie, "agy", None, "agy");
    store(&c, "X", Some(&second), "own");
    store(&c, "X", Some(&agy_id), "of agy");
    store(&c, "X", None, "shared");
    for (path, value) in [
        (&first, "shared"),
        (&second_path, "own"),
        (&config, "shared"),
    ] {
        wait_for(path, &[("X", value)]);
    }
    store(&c, "X", None, "changed");
    wait_for(&first, &[("X", "changed")]);
    wait_for(&config, &[("X", "changed")]);
    assert!(has(&second_path, &[("X", "own")]));
    assert_eq!(common::files_under(&agy), Vec::<PathBuf>::new());
    assert_eq!(error(&c, &cookie, &agy_id), None);
}

#[test]
fn a_folder_that_is_not_there_is_not_made() {
    let (c, cookie) = core();
    let default = add(&c, &cookie, "codex", None, "default");
    let (picked, picked_path) = agent(&c, &cookie, "claude", "picked");
    fs::remove_dir(picked_path.parent().unwrap()).unwrap();
    store(&c, "X", None, "x");
    wait_until("the error", || error(&c, &cookie, &picked).is_some());
    assert_eq!(error(&c, &cookie, &picked).unwrap(), MISSING);
    assert_eq!(error(&c, &cookie, &default), None);
    let dir = c.home().join(".codex");
    assert!(!dir.exists() && !picked_path.parent().unwrap().exists());

    fs::create_dir(&dir).unwrap();
    wait_for(&dir.join("config.toml"), &[("X", "x")]);
    fs::create_dir(picked_path.parent().unwrap()).unwrap();
    wait_for(&picked_path, &[("X", "x")]);
    wait_until("no error", || error(&c, &cookie, &picked).is_none());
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

#[test]
fn the_byte_order_mark_and_the_link_stay() {
    let (c, cookie) = core();
    let (_, marked) = agent(&c, &cookie, "codex", "marked");
    fs::write(&marked, "\u{feff}model = \"m\"\n").unwrap();
    let real = folder(&c, "elsewhere").join("real.json");
    fs::write(&real, "{}").unwrap();
    let (_, linked) = agent(&c, &cookie, "claude", "linked");
    let has_link = link(&real, &linked);
    store(&c, "X", None, "x");
    wait_for(&marked, &[("X", "x")]);
    let text = fs::read_to_string(&marked).unwrap();
    assert!(text.starts_with("\u{feff}model = \"m\"\n"), "{text:?}");
    assert_eq!(text.matches('\u{feff}').count(), 1);
    if has_link {
        wait_for(&linked, &[("X", "x")]);
        assert!(fs::symlink_metadata(&linked).unwrap().is_symlink());
        assert!(fs::read_to_string(&real).unwrap().contains("\"X\""));
    }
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

#[test]
fn a_sync_tells_of_what_it_changed_only() {
    let (c, cookie) = core();
    let mut socket = events(&c);
    let (id, path) = agent(&c, &cookie, "claude", "work");
    told(&mut socket);
    store(&c, "X", None, "x");
    told(&mut socket);
    wait_for(&path, &[("X", "x")]);
    // Syncs that change the file, and none of what the web app shows.
    for _ in 0..3 {
        swap(&path, "{}");
        wait_for(&path, &[("X", "x")]);
    }
    let seq = c.state().sessions.seq();
    swap(&path, "{");
    told(&mut socket);
    assert!(error(&c, &cookie, &id).is_some());
    swap(&path, "{}");
    told(&mut socket);
    assert_eq!(error(&c, &cookie, &id), None);
    // Nothing was told in between.
    assert_eq!(c.state().sessions.seq(), seq + 2);
}

#[test]
fn the_list_has_every_variable_and_no_value() {
    let (c, cookie) = core();
    assert_eq!(get(&c, &cookie), json!({"variables": [], "agents": []}));
    let zeta = add(&c, &cookie, "codex", None, "zeta");
    let beta = add(&c, &cookie, "agy", None, "Beta");
    let alpha = add(&c, &cookie, "claude", None, "alpha");
    c.db()
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('gone1', 'gone', NULL, '', 'middle', 'middle')",
            [],
        )
        .unwrap();
    store(&c, "b/c", None, "secret-1");
    store(&c, "B", Some(&zeta), "secret-2");
    store(&c, "B", Some(&alpha), "secret-3");
    store(&c, "a", None, "secret-4");
    store(&c, "a", Some(&beta), "secret-5");
    let listed = get(&c, &cookie);
    assert_eq!(
        listed,
        json!({
            "variables": [
                {"name": "B", "shared": false, "own": [alpha, zeta]},
                {"name": "a", "shared": true, "own": [beta]},
                {"name": "b/c", "shared": true, "own": []},
            ],
            "agents": [
                {"id": alpha, "name": "alpha", "terminal": true, "error": null},
                {"id": beta, "name": "Beta", "terminal": false, "error": null},
                {"id": zeta, "name": "zeta", "terminal": true, "error": null},
            ],
        })
    );
    assert!(!listed.to_string().contains("secret"));
}

#[test]
fn a_value_is_given_as_it_is() {
    let (c, cookie) = core();
    let id = add(&c, &cookie, "claude", None, "work");
    let odd = " \"a\"\\\r\n\t中文 🦀 ";
    store(&c, "a/b", None, odd);
    store(&c, "a/b", Some(&id), "");
    store(&c, "SHARED", None, "x");
    for (agent, want) in [(None, odd), (Some(&*id), "")] {
        let r = value(&c, &cookie, "a/b", agent);
        assert_eq!((r.status, r.json()), (200, json!({ "value": want })));
        assert_eq!(r.all("cache-control"), ["no-store"]);
    }
    for (name, agent) in [
        ("A/B", None),
        ("SHARED", Some(&*id)),
        ("SHARED", Some("nobody")),
    ] {
        let r = value(&c, &cookie, name, agent);
        assert_error(&r, 404, "NOT_FOUND");
        let message = &r.json()["error"]["message"];
        assert_eq!(message, "This variable has no such value.");
    }
}

/// Every route, with a request that is fine.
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
    // As another machine's Hub asks for its browser.
    for r in send(&[bearer, ("X-Alweice-Via", "browser")]) {
        assert_eq!(r.status, 200, "{}", r.body);
    }
}

#[test]
fn a_bad_request_for_a_value() {
    let (c, cookie) = core();
    store(&c, "X", None, "x");
    for body in [
        json!({"name": "X"}),
        json!({"name": "X", "agent": 1}),
        json!({"agent": null}),
        json!({"name": null, "agent": null}),
        json!(["X"]),
    ] {
        let r = browser(&c, &cookie, "POST", VALUE, Some(&body.to_string()));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    let r = browser(&c, &cookie, "POST", VALUE, Some("not json"));
    assert_error(&r, 400, "BAD_REQUEST");
}

fn put(c: &TestCore, cookie: &str, set: &Value) -> Resp {
    let body = json!({ "set": set }).to_string();
    browser(c, cookie, "PUT", VARIABLES, Some(&body))
}

/// Sets one value, which must work.
fn set(c: &TestCore, cookie: &str, name: &str, agent: Option<&str>, value: &str) -> Value {
    let set = json!([{"name": name, "agent": agent, "value": value}]);
    let r = put(c, cookie, &set);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.all("cache-control"), ["no-store"]);
    r.json()
}

/// A core whose next sync by itself is a minute away.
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
    // The same request again gives the same.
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

#[test]
fn one_bad_value_and_none_is_set() {
    let (c, cookie) = quiet_core();
    let (_, path) = agent(&c, &cookie, "claude", "work");
    c.db()
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('gone1', 'gone', NULL, '', 'old', 'old')",
            [],
        )
        .unwrap();
    let mut socket = events(&c);
    let name = "a name can't be empty or have \"=\" or a line break in it";
    let value = "a name and its value can be 32,000 characters at most, without NUL";
    let fine = json!({"name": "FINE", "agent": null, "value": "fine"});
    let crabs = "🦀".repeat(15_999);
    let nobody = "Agent not found.";
    for (bad, status, code, message) in [
        (json!(["", null, "secret"]), 400, "BAD_NAME", name),
        (json!(["A=B", null, "secret"]), 400, "BAD_NAME", name),
        (json!(["A\nB", null, "secret"]), 400, "BAD_NAME", name),
        (json!(["A\rB", null, "secret"]), 400, "BAD_NAME", name),
        (json!(["A\0B", null, "secret"]), 400, "BAD_NAME", name),
        (json!(["A", null, "secret\0"]), 400, "BAD_VALUE", value),
        (json!(["XXX", null, crabs]), 400, "BAD_VALUE", value),
        (json!(["A", "nobody", "secret"]), 404, "NOT_FOUND", nobody),
        (json!(["A", "gone1", "secret"]), 404, "NOT_FOUND", nobody),
    ] {
        let bad = json!({"name": bad[0], "agent": bad[1], "value": bad[2]});
        let r = put(&c, &cookie, &json!([fine, bad]));
        assert_error(&r, status, code);
        assert_eq!(r.json()["error"]["message"], message);
        assert_eq!(get(&c, &cookie)["variables"], json!([]));
    }
    assert!(!path.exists());

    set(&c, &cookie, "XX", None, &crabs);
    assert!(has(&path, &[("XX", &crabs)]));
    told(&mut socket);
}

#[test]
fn a_bad_request_to_set() {
    let (c, cookie) = quiet_core();
    for set in [
        json!([{"name": "X", "value": "x"}]),
        json!([{"name": "X", "agent": 1, "value": "x"}]),
        json!([{"name": "X", "agent": null}]),
        json!([{"name": "X", "agent": null, "value": 1}]),
        json!([{"agent": null, "value": "x"}]),
        json!([null]),
        json!({"name": "X", "agent": null, "value": "x"}),
        json!(null),
    ] {
        assert_error(&put(&c, &cookie, &set), 400, "BAD_REQUEST");
    }
    for body in ["{}", "[]", "not json"] {
        let r = browser(&c, &cookie, "PUT", VARIABLES, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    // None of the body is sent: the core turns it away before reading.
    let len = (64 * 1024 + 1).to_string();
    let headers = [("Cookie", &*cookie), JSON, ("Content-Length", &*len)];
    let r = c.req("PUT", VARIABLES, &headers, None);
    assert_error(&r, 413, "PAYLOAD_TOO_LARGE");
    assert_eq!(get(&c, &cookie)["variables"], json!([]));
}

#[test]
fn every_change_is_told_and_none_when_nothing_is_set() {
    let (c, cookie) = quiet_core();
    let (id, path) = agent(&c, &cookie, "claude", "work");
    set(&c, &cookie, "X", None, "x");
    let mut socket = events(&c);
    let seq = c.state().sessions.seq();
    let r = put(&c, &cookie, &json!([]));
    assert_eq!((r.status, r.json()), (200, get(&c, &cookie)));
    assert_eq!(c.state().sessions.seq(), seq);
    // The list is the same, but a window that shows the old value must hide it.
    set(&c, &cookie, "X", None, "y");
    told(&mut socket);

    fs::write(&path, "{").unwrap();
    let answer = set(&c, &cookie, "X", None, "z");
    let why = "settings.json could not be read as JSON";
    assert_eq!(answer["agents"][0]["error"], why);
    assert_eq!(value(&c, &cookie, "X", None).json()["value"], "z");
    assert_eq!(fs::read(&path).unwrap(), b"{");
    told(&mut socket);
    // Once for each request, also when an error came with it.
    assert_eq!(c.state().sessions.seq(), seq + 2);
    fs::remove_file(&path).unwrap();
    let answer = set(&c, &cookie, "X", None, "z");
    assert_eq!(answer["agents"][0]["error"], Value::Null);
    assert_eq!(error(&c, &cookie, &id), None);
}

#[test]
fn a_new_agent_gets_the_shared_values() {
    let (c, cookie) = core();
    set(&c, &cookie, "X", None, "x");
    let (_, path) = agent(&c, &cookie, "claude", "new");
    wait_for(&path, &[("X", "x")]);
}

/// Deletes the whole variable (`None`) or an agent's own value.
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
fn a_variable_is_deleted_everywhere() {
    let (c, cookie) = quiet_core();
    let (claude, settings) = agent(&c, &cookie, "claude", "claude");
    let (codex, config) = agent(&c, &cookie, "codex", "codex");
    let (_, without) = agent(&c, &cookie, "claude", "without");
    let (_, gone) = agent(&c, &cookie, "codex", "gone");
    let agy = add(&c, &cookie, "agy", None, "agy");
    // Its folder is not there.
    add(&c, &cookie, "claude", None, "default");
    fs::write(&settings, r#"{"env": {"MINE": "1"}}"#).unwrap();
    set(&c, &cookie, "X", None, "shared");
    set(&c, &cookie, "X", Some(&codex), "own");
    set(&c, &cookie, "X", Some(&agy), "of agy");
    set(&c, &cookie, "KEPT", Some(&claude), "kept");
    let want = [("KEPT", "kept"), ("MINE", "1"), ("X", "shared")];
    assert!(has(&settings, &want));
    fs::write(&without, "{}").unwrap();
    fs::remove_file(&gone).unwrap();

    let mut socket = events(&c);
    let seq = c.state().sessions.seq();
    assert_eq!(remove(&c, &cookie, "X", None), json!([]));
    assert!(has(&settings, &want[..2]));
    assert!(has(&config, &[]));
    assert_eq!(fs::read(&without).unwrap(), b"{}");
    assert!(!gone.exists() && !c.home().join(".claude").exists());
    let listed = json!([{"name": "KEPT", "shared": false, "own": [claude]}]);
    assert_eq!(get(&c, &cookie)["variables"], listed);
    for agent in [None, Some(&*codex), Some(&*agy)] {
        assert_eq!(value(&c, &cookie, "X", agent).status, 404);
    }
    assert_eq!(c.state().sessions.seq(), seq + 1);

    // Again: nothing is there to delete, and nothing to tell.
    assert_eq!(remove(&c, &cookie, "X", None), json!([]));
    assert_eq!(remove(&c, &cookie, "KEPT", Some(&codex)), json!([]));
    assert_eq!(remove(&c, &cookie, "KEPT", Some("nobody")), json!([]));
    assert_eq!(c.state().sessions.seq(), seq + 1);
    assert!(has(&settings, &want[..2]));
    told(&mut socket);
}

#[test]
fn an_agents_own_value_is_deleted() {
    let (c, cookie) = quiet_core();
    let (claude, settings) = agent(&c, &cookie, "claude", "claude");
    let (codex, config) = agent(&c, &cookie, "codex", "codex");
    let agy = add(&c, &cookie, "agy", None, "agy");
    set(&c, &cookie, "X", None, "shared");
    set(&c, &cookie, "X", Some(&claude), "own");
    set(&c, &cookie, "X", Some(&agy), "own");
    set(&c, &cookie, "Y", Some(&claude), "own");
    set(&c, &cookie, "Y", Some(&codex), "own");
    // The shared value takes its place.
    assert_eq!(remove(&c, &cookie, "X", Some(&claude)), json!([]));
    assert!(has(&settings, &[("X", "shared"), ("Y", "own")]));
    // There is none.
    assert_eq!(remove(&c, &cookie, "Y", Some(&claude)), json!([]));
    assert!(has(&settings, &[("X", "shared")]));
    assert!(has(&config, &[("X", "shared"), ("Y", "own")]));
    // It is in no file.
    assert_eq!(remove(&c, &cookie, "X", Some(&agy)), json!([]));
    assert_eq!(value(&c, &cookie, "X", Some(&agy)).status, 404);
    assert_eq!(
        get(&c, &cookie)["variables"],
        json!([
            {"name": "X", "shared": true, "own": []},
            {"name": "Y", "shared": false, "own": [codex]},
        ])
    );
}

#[test]
fn a_variable_stays_whole_when_a_file_cannot_be_changed() {
    let (c, cookie) = quiet_core();
    let (_, good) = agent(&c, &cookie, "claude", "a-good");
    let (bad, bad_path) = agent(&c, &cookie, "codex", "b-bad");
    let (missing, missing_path) = agent(&c, &cookie, "claude", "c-missing");
    set(&c, &cookie, "X", None, "x");
    fs::write(&bad_path, "a = ").unwrap();
    fs::remove_dir_all(missing_path.parent().unwrap()).unwrap();
    let mut socket = events(&c);
    let seq = c.state().sessions.seq();
    let why = "config.toml could not be read as TOML";
    let failed = json!([
        {"agent": bad, "message": why},
        {"agent": missing, "message": MISSING},
    ]);
    for _ in 0..2 {
        assert_eq!(remove(&c, &cookie, "X", None), failed);
        assert_eq!(value(&c, &cookie, "X", None).json()["value"], "x");
        assert!(has(&good, &[("X", "x")]));
        assert_eq!(fs::read(&bad_path).unwrap(), b"a = ");
        assert!(!missing_path.parent().unwrap().exists());
    }
    // Told of the errors, and only once: the second time nothing was new.
    assert_eq!(c.state().sessions.seq(), seq + 1);
    told(&mut socket);

    fs::write(&bad_path, "a = 1\n").unwrap();
    fs::create_dir(missing_path.parent().unwrap()).unwrap();
    assert_eq!(remove(&c, &cookie, "X", None), json!([]));
    assert_eq!(get(&c, &cookie)["variables"], json!([]));
    assert_eq!(error(&c, &cookie, &bad), None);
    assert_eq!(error(&c, &cookie, &missing), None);
    assert!(has(&good, &[]));
    assert_eq!(fs::read(&bad_path).unwrap(), b"a = 1\n");
}

#[test]
fn a_bad_request_deletes_nothing() {
    let (c, cookie) = quiet_core();
    let (id, path) = agent(&c, &cookie, "claude", "work");
    set(&c, &cookie, "X", None, "shared");
    set(&c, &cookie, "X", Some(&id), "own");
    let before = get(&c, &cookie);
    for body in [
        json!({"name": "X"}).to_string(),
        json!({"name": "X", "agent": 1}).to_string(),
        json!({"name": "X", "agent": [id]}).to_string(),
        json!({"agent": null}).to_string(),
        json!(["X", null]).to_string(),
        "not json".to_string(),
    ] {
        let r = browser(&c, &cookie, "POST", REMOVE, Some(&body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    assert_eq!(get(&c, &cookie), before);
    assert!(has(&path, &[("X", "own")]));
}

/// The worst this part could do: a token the user put in a file by hand is not the Hub's to change
/// or delete, though the Hub has a variable of that name for another agent.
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
    // Nor when the Hub has no variable of that name.
    assert_eq!(remove(&c, &cookie, "TOKEN", None), json!([]));
    untouched();
}

#[test]
fn the_file_of_a_removed_agent_stays_as_it_is() {
    let (c, cookie) = quiet_core();
    let (gone, gone_path) = agent(&c, &cookie, "claude", "gone");
    let (_, stays) = agent(&c, &cookie, "claude", "stays");
    set(&c, &cookie, "X", None, "x");
    set(&c, &cookie, "Y", Some(&gone), "y");
    let r = browser(
        &c,
        &cookie,
        "DELETE",
        &format!("/api/agents/{gone}"),
        Some("{}"),
    );
    assert!(r.status < 300, "{} {}", r.status, r.body);
    let listed = json!([{"name": "X", "shared": true, "own": []}]);
    assert_eq!(get(&c, &cookie)["variables"], listed);
    set(&c, &cookie, "X", None, "changed");
    assert!(has(&stays, &[("X", "changed")]));
    assert_eq!(remove(&c, &cookie, "X", None), json!([]));
    assert!(has(&stays, &[]));
    assert!(has(&gone_path, &[("X", "x"), ("Y", "y")]));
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
    // Broken right after the value, which an error could quote.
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
