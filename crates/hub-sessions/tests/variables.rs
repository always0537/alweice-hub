//! The agents' variables (PRD-68): that their settings files are kept in step with the database.
//! Every agent here has its folder in the core's temporary home. What is told of another machine is
//! tested in hub-core.

#![cfg(feature = "testing")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::machines::browser;
use common::{Socket, TestCore, next, sign_in, try_connect, wait_until};
use serde_json::{Value, json};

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

fn error(c: &TestCore, id: &str) -> Option<String> {
    c.state().variables_error(id)
}

fn events(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Cookie", &sign_in(c))]).unwrap();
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
    assert_eq!(error(&c, &agy_id), None);
}

#[test]
fn a_folder_that_is_not_there_is_not_made() {
    let (c, cookie) = core();
    let default = add(&c, &cookie, "codex", None, "default");
    let (picked, picked_path) = agent(&c, &cookie, "claude", "picked");
    fs::remove_dir(picked_path.parent().unwrap()).unwrap();
    store(&c, "X", None, "x");
    wait_until("the error", || error(&c, &picked).is_some());
    assert_eq!(error(&c, &picked).unwrap(), MISSING);
    assert_eq!(error(&c, &default), None);
    let dir = c.home().join(".codex");
    assert!(!dir.exists() && !picked_path.parent().unwrap().exists());

    fs::create_dir(&dir).unwrap();
    wait_for(&dir.join("config.toml"), &[("X", "x")]);
    fs::create_dir(picked_path.parent().unwrap()).unwrap();
    wait_for(&picked_path, &[("X", "x")]);
    wait_until("no error", || error(&c, &picked).is_none());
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
        wait_until(why, || error(&c, id).is_some());
        assert_eq!(error(&c, id).as_deref(), Some(*why));
        assert_eq!(&fs::read(path).ok(), bytes, "{why}");
    }
    assert_eq!(error(&c, &good), None);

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
        wait_until(why, || error(&c, id).is_none());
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
    assert!(error(&c, &id).is_some());
    swap(&path, "{}");
    told(&mut socket);
    assert_eq!(error(&c, &id), None);
    // Nothing was told in between.
    assert_eq!(c.state().sessions.seq(), seq + 2);
    let r = browser(&c, &cookie, "GET", "/api/agents", None);
    assert_eq!(r.status, 200, "{}", r.body);
}
