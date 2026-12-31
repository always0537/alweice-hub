use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::future::BoxFuture;
use hub_agent_base::registry::Record;
use hub_agent_base::session::Variables;
use hub_agent_base::{AgentError, Kinds};
use hub_base::paths::PathRules;
use hub_base::testing::{PASSWORD, PartCore, browser, sign_in};
use rusqlite::Connection;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::api::check;
use super::db::NewValue;
use super::file::{Change, Place};
use super::*;
use crate::testing::alone::Alone;
use crate::{Deps, Hooks, SessionsState};

pub(super) fn agent(alone: &Alone, kind: &str, name: &str) -> (String, PathBuf) {
    let dir = alone.folder(name);
    let file = match kind {
        "claude" => "settings.json",
        _ => "config.toml",
    };
    (alone.add_agent(kind, Some(&dir), name).id, dir.join(file))
}

pub(super) fn store(alone: &Alone, name: &str, agent: Option<&str>, value: &str) {
    let sql = "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, ?3)
               ON CONFLICT (name, ifnull(agent_id, '')) DO UPDATE SET value = excluded.value";
    alone.conn().execute(sql, (name, agent, value)).unwrap();
}

fn variables_in(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    if path.ends_with("settings.json") {
        let settings: Value = serde_json::from_str(&text).unwrap();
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

pub(super) fn assert_has(path: &Path, want: &[(&str, &str)]) {
    let want = want.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    assert_eq!(variables_in(path), want.collect(), "{}", path.display());
}

fn put(conn: &Connection, name: &str, agent: Option<&str>, value: &str) {
    conn.execute(
        "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, ?3)",
        (name, agent, value),
    )
    .unwrap();
}

fn variables(of: &[(&str, &str)]) -> Variables {
    let of = of.iter().map(|(n, v)| (n.to_string(), v.to_string()));
    Variables(of.collect())
}

#[test]
fn an_agent_has_its_own_value_else_the_shared_one() {
    let dir = tempfile::tempdir().unwrap();
    let conn = crate::store::open(dir.path()).unwrap();
    let (work, off) = ("a1", "a2");
    conn.execute_batch(
        "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
         VALUES ('a1', 'claude', NULL, '', 'work', 'work'), ('a2', 'claude', '/x', '/x', 'off', 'off')",
    )
    .unwrap();
    let of = |agent: &str| Values::read(&conn).unwrap().of(agent);
    assert!(of(work) == Variables::default());

    put(&conn, "SHARED", None, "s");
    put(&conn, "OWN", Some(work), "o");
    put(&conn, "BOTH", None, "s");
    put(&conn, "BOTH", Some(work), "o");
    put(&conn, "both", None, "lower");
    put(&conn, "EMPTY", None, "s");
    put(&conn, "EMPTY", Some(off), "");
    let want = [
        ("BOTH", "o"),
        ("EMPTY", "s"),
        ("OWN", "o"),
        ("SHARED", "s"),
        ("both", "lower"),
    ];
    assert!(of(work) == variables(&want));
    let want = [
        ("BOTH", "s"),
        ("EMPTY", ""),
        ("SHARED", "s"),
        ("both", "lower"),
    ];
    assert!(of(off) == variables(&want));
}

fn core() -> PartCore<SessionsState, Hooks> {
    PartCore::start(
        PathRules::new(crate::rules()),
        crate::testing::migrations(),
        Hooks::default(),
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move {
                let deps = Deps {
                    kinds: Kinds::new(hub_agent::adapters::ALL),
                    ..Deps::for_test(&env).await
                };
                crate::assemble(&env, deps, hooks).await
            })
        },
    )
}

fn place(c: &PartCore<SessionsState, Hooks>, name: &str) -> (PathBuf, Place) {
    let dir = c.home().join(name);
    fs::create_dir(&dir).unwrap();
    let record = Record {
        id: name.into(),
        kind: "claude".into(),
        dir: Some(dir.to_string_lossy().into_owned()),
        name: name.into(),
    };
    let place = Place::of(&record, &c.home(), &c.state().kinds).unwrap();
    (dir.join("settings.json"), place)
}

fn set_x() -> Change {
    Change {
        set: [("X".to_string(), "new".to_string())].into(),
        ..Change::default()
    }
}

#[test]
fn a_file_someone_else_changes_meanwhile_is_read_again() {
    let c = core();
    let (path, place) = place(&c, "work");
    fs::write(&path, "{}").unwrap();
    let run = |most: usize| {
        let times = Arc::new(AtomicUsize::new(0));
        let (path, seen) = (path.clone(), times.clone());
        let meddle = move || {
            let n = seen.fetch_add(1, Ordering::SeqCst) + 1;
            if n <= most {
                // Another length each time: the times of two writes can be the same.
                fs::write(&path, format!("{{\"theirs\": \"{}\"}}", "x".repeat(n))).unwrap();
            }
        };
        let change = place.clone().change(c.state().clone(), set_x(), meddle);
        let result = c.rt.block_on(change);
        (result, times.load(Ordering::SeqCst))
    };
    assert_eq!(run(1), (Ok(()), 2));
    let settings: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(settings, json!({"theirs": "x", "env": {"X": "new"}}));

    fs::write(&path, "{}").unwrap();
    let always = (Err("settings.json keeps changing".to_string()), 3);
    assert_eq!(run(usize::MAX), always);
    assert_eq!(fs::read(&path).unwrap(), b"{\"theirs\": \"xxx\"}");
}

type Work = BoxFuture<'static, Result<(), String>>;

#[tokio::test(start_paused = true)]
async fn an_agent_whose_disk_hangs_keeps_nobody_waiting() {
    let keeper = Keeper::default();
    let sync = async |works: Vec<(&str, Work)>| {
        let works = works.into_iter().map(|(id, work)| (id.to_string(), work));
        let start = tokio::time::Instant::now();
        let results = keeper.each(works.collect()).await;
        keeper.note(results);
        (start.elapsed(), keeper.error_of("a"), keeper.error_of("b"))
    };
    let too_long = Some("it took too long".to_string());
    let (free, hung) = oneshot::channel::<()>();
    let hangs = Box::pin(async {
        let _ = hung.await;
        Ok(())
    });
    let (done, other) = oneshot::channel();
    let quick = Box::pin(async {
        done.send(tokio::time::Instant::now()).unwrap();
        Ok(())
    });
    let start = tokio::time::Instant::now();
    let got = sync(vec![("a", hangs), ("b", quick)]).await;
    assert_eq!(got, (Duration::from_secs(5), too_long.clone(), None));
    assert_eq!(other.await.unwrap(), start);

    let begun = Arc::new(AtomicUsize::new(0));
    let work = || -> Work {
        let begun = begun.clone();
        Box::pin(async move {
            begun.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    };
    let got = sync(vec![("a", work()), ("b", work())]).await;
    assert_eq!(got, (Duration::ZERO, too_long, None));
    assert_eq!(begun.load(Ordering::SeqCst), 1);

    free.send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(1)).await;
    let got = sync(vec![("a", work()), ("b", work())]).await;
    assert_eq!(got, (Duration::ZERO, None, None));
    assert_eq!(begun.load(Ordering::SeqCst), 3);
}

#[test]
fn how_long_a_name_and_its_value_can_be() {
    let code = |name: &str, value: String| {
        let new = NewValue {
            name: name.into(),
            agent: None,
            value,
        };
        check(&new).err().map(|e| e.code)
    };
    assert_eq!(code("X", "中".repeat(31_999)), None);
    assert_eq!(code("X", "中".repeat(32_000)), Some("BAD_VALUE"));
    assert_eq!(code("XX", "🦀".repeat(15_999)), None);
    assert_eq!(code("XXX", "🦀".repeat(15_999)), Some("BAD_VALUE"));
    assert_eq!(code(&"X".repeat(32_000), String::new()), None);
}

#[test]
fn nothing_is_deleted_while_an_agents_disk_hangs() {
    let c = core();
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    let paths = ["free", "hung"].map(|name| {
        let (path, _) = place(&c, name);
        let dir = path.parent().unwrap().to_str().unwrap().to_string();
        c.db()
            .execute(
                "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
                 VALUES (?1, 'claude', ?2, ?2, ?1, ?1)",
                (name, dir),
            )
            .unwrap();
        path
    });
    let send = |method: &str, path: &str, body: Value| {
        let r = browser(&c, &cookie, method, path, Some(&body.to_string()));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    };
    let set = json!({"set": [{"name": "X", "agent": null, "value": "x"}]});
    send("PUT", "/api/variables", set);
    let has_x = |path: &PathBuf| fs::read_to_string(path).unwrap().contains("\"X\"");
    assert!(paths.iter().all(has_x));

    let (free, waits) = oneshot::channel::<()>();
    let (begun_tx, begun) = oneshot::channel();
    let keeper = c.state().variables.clone();
    let hung = c.rt.spawn(async move {
        let work = async move {
            begun_tx.send(()).unwrap();
            let _ = waits.await;
            Ok(())
        };
        keeper.each(vec![("hung".to_string(), work)]).await
    });
    c.rt.block_on(begun).unwrap();
    let remove = || {
        let body = json!({"name": "X", "agent": null});
        send("POST", "/api/variables/remove", body)
    };
    let answer = remove();
    let why = "it took too long";
    assert_eq!(answer["failed"], json!([{"agent": "hung", "message": why}]));
    assert_eq!(answer["variables"][0]["name"], "X");
    assert_eq!(answer["agents"][1]["error"], why);
    assert!(paths.iter().all(has_x));

    free.send(()).unwrap();
    c.rt.block_on(hung).unwrap();
    let answer = remove();
    assert_eq!(
        (&answer["failed"], &answer["variables"]),
        (&json!([]), &json!([]))
    );
    assert!(!paths.iter().any(has_x));
}

#[test]
fn what_a_name_and_a_value_cannot_have() {
    let code = |name: &str, value: &str| {
        let new = NewValue {
            name: name.into(),
            agent: None,
            value: value.into(),
        };
        check(&new).err().map(|e| e.code)
    };
    for name in ["", "A=B", "A\nB", "A\rB", "A\0B"] {
        assert_eq!(code(name, "x"), Some("BAD_NAME"), "{name:?}");
    }
    assert_eq!(code("A", "x\0"), Some("BAD_VALUE"));
    assert_eq!(code("A", "x = y\n"), None);
}

#[test]
fn one_unknown_agent_and_none_is_set() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = crate::store::open(dir.path()).unwrap();
    conn.execute_batch(
        "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
         VALUES ('a1', 'claude', NULL, '', 'work', 'work'), ('a2', 'gone', NULL, '', 'old', 'old')",
    )
    .unwrap();
    let kinds = Kinds::new(hub_agent::adapters::ALL);
    let mut set = |agent: &str| {
        let new = [("FINE", None), ("OWN", Some(agent))].map(|(name, agent)| NewValue {
            name: name.into(),
            agent: agent.map(str::to_string),
            value: "x".into(),
        });
        let set = db::set(&mut conn, &kinds, &new);
        (set, Values::read(&conn).unwrap().names().len())
    };
    for agent in ["nobody", "a2"] {
        assert_eq!(set(agent), (Err(AgentError::NotFound), 0), "{agent}");
    }
    assert_eq!(set("a1"), (Ok(()), 2));
}
