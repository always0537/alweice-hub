use std::fs;

use hub_base::testing::Resp;

use super::*;
use crate::testing::alone::Alone;
use crate::variables::tests::{agent, assert_has, store};

async fn ask(alone: &Alone, method: &str, path: &str, body: Value) -> Resp {
    let answer = alone.ask(method, path, body.to_string()).await;
    assert_eq!(answer.all("cache-control"), ["no-store"]);
    answer
}

async fn done(alone: &Alone, method: &str, path: &str, body: Value) -> Value {
    let answer = ask(alone, method, path, body).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    answer.json()
}

async fn get(alone: &Alone) -> Value {
    done(alone, "GET", LIST_PATH, Value::Null).await
}

async fn value(alone: &Alone, name: &str, agent: Option<&str>) -> Resp {
    let body = json!({"name": name, "agent": agent});
    ask(alone, "POST", VALUE_PATH, body).await
}

async fn set(alone: &Alone, name: &str, agent: Option<&str>, value: &str) -> Value {
    let body = json!({"set": [{"name": name, "agent": agent, "value": value}]});
    done(alone, "PUT", LIST_PATH, body).await
}

async fn remove(alone: &Alone, name: &str, agent: Option<&str>) {
    let body = json!({"name": name, "agent": agent});
    let mut answer = done(alone, "POST", REMOVE_PATH, body).await;
    let failed = answer.as_object_mut().unwrap().remove("failed");
    assert_eq!(failed, Some(json!([])));
    assert_eq!(answer, get(alone).await);
}

fn seq(alone: &Alone) -> u64 {
    alone.state.sessions.seq()
}

#[tokio::test]
async fn the_list_has_every_variable_and_no_value() {
    let alone = Alone::start().await;
    assert_eq!(get(&alone).await, json!({"variables": [], "agents": []}));
    let add = |kind: &str, name: &str| alone.add_agent(kind, None, name).id;
    let zeta = add("codex", "zeta");
    let beta = add("agy", "Beta");
    let alpha = add("claude", "alpha");
    alone.add_agent_of_an_unknown_kind("middle");
    store(&alone, "b/c", None, "secret-1");
    store(&alone, "B", Some(&zeta), "secret-2");
    store(&alone, "B", Some(&alpha), "secret-3");
    store(&alone, "a", None, "secret-4");
    store(&alone, "a", Some(&beta), "secret-5");
    let listed = get(&alone).await;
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

#[tokio::test]
async fn a_value_is_given_as_it_is() {
    let alone = Alone::start().await;
    let id = alone.add_agent("claude", None, "work").id;
    let odd = " \"a\"\\\r\n\t中文 🦀 ";
    store(&alone, "a/b", None, odd);
    store(&alone, "a/b", Some(&id), "");
    store(&alone, "SHARED", None, "x");
    for (agent, want) in [(None, odd), (Some(&*id), "")] {
        let answer = value(&alone, "a/b", agent).await;
        assert_eq!(
            (answer.status, answer.json()),
            (200, json!({ "value": want }))
        );
    }
    for (name, agent) in [
        ("A/B", None),
        ("SHARED", Some(&*id)),
        ("SHARED", Some("nobody")),
    ] {
        let answer = value(&alone, name, agent).await;
        assert_eq!(
            (answer.status, answer.code()),
            (404, "NOT_FOUND".to_string())
        );
        let message = &answer.json()["error"]["message"];
        assert_eq!(message, "This variable has no such value.");
    }
}

#[tokio::test]
async fn every_change_is_told_and_none_when_nothing_is_set() {
    let alone = Alone::start().await;
    let (_, path) = agent(&alone, "claude", "work");
    set(&alone, "X", None, "x").await;
    let start = seq(&alone);
    let answer = done(&alone, "PUT", LIST_PATH, json!({"set": []})).await;
    assert_eq!(answer, get(&alone).await);
    assert_eq!(seq(&alone), start);
    set(&alone, "X", None, "y").await;
    assert_eq!(seq(&alone), start + 1);

    fs::write(&path, "{").unwrap();
    let answer = set(&alone, "X", None, "z").await;
    let why = "settings.json could not be read as JSON";
    assert_eq!(answer["agents"][0]["error"], why);
    assert_eq!(value(&alone, "X", None).await.json()["value"], "z");
    assert_eq!(fs::read(&path).unwrap(), b"{");
    assert_eq!(seq(&alone), start + 2);
    fs::remove_file(&path).unwrap();
    let answer = set(&alone, "X", None, "z").await;
    assert_eq!(answer["agents"][0]["error"], Value::Null);
    assert_eq!(get(&alone).await["agents"][0]["error"], Value::Null);
}

#[tokio::test]
async fn a_variable_is_deleted_everywhere() {
    let alone = Alone::start().await;
    let (claude, settings) = agent(&alone, "claude", "claude");
    let (codex, config) = agent(&alone, "codex", "codex");
    let (_, without) = agent(&alone, "claude", "without");
    let (_, gone) = agent(&alone, "codex", "gone");
    let agy = alone.add_agent("agy", None, "agy").id;
    alone.add_agent("claude", None, "default");
    fs::write(&settings, r#"{"env": {"MINE": "1"}}"#).unwrap();
    set(&alone, "X", None, "shared").await;
    set(&alone, "X", Some(&codex), "own").await;
    set(&alone, "X", Some(&agy), "of agy").await;
    set(&alone, "KEPT", Some(&claude), "kept").await;
    let want = [("KEPT", "kept"), ("MINE", "1"), ("X", "shared")];
    assert_has(&settings, &want);
    fs::write(&without, "{}").unwrap();
    fs::remove_file(&gone).unwrap();

    let start = seq(&alone);
    remove(&alone, "X", None).await;
    assert_has(&settings, &want[..2]);
    assert_has(&config, &[]);
    assert_eq!(fs::read(&without).unwrap(), b"{}");
    assert!(!gone.exists() && !alone.home().join(".claude").exists());
    let listed = json!([{"name": "KEPT", "shared": false, "own": [claude]}]);
    assert_eq!(get(&alone).await["variables"], listed);
    for agent in [None, Some(&*codex), Some(&*agy)] {
        assert_eq!(value(&alone, "X", agent).await.status, 404);
    }
    assert_eq!(seq(&alone), start + 1);

    remove(&alone, "X", None).await;
    remove(&alone, "KEPT", Some(&codex)).await;
    remove(&alone, "KEPT", Some("nobody")).await;
    assert_eq!(seq(&alone), start + 1);
    assert_has(&settings, &want[..2]);
}

#[tokio::test]
async fn an_agents_own_value_is_deleted() {
    let alone = Alone::start().await;
    let (claude, settings) = agent(&alone, "claude", "claude");
    let (codex, config) = agent(&alone, "codex", "codex");
    let agy = alone.add_agent("agy", None, "agy").id;
    set(&alone, "X", None, "shared").await;
    set(&alone, "X", Some(&claude), "own").await;
    set(&alone, "X", Some(&agy), "own").await;
    set(&alone, "Y", Some(&claude), "own").await;
    set(&alone, "Y", Some(&codex), "own").await;
    remove(&alone, "X", Some(&claude)).await;
    assert_has(&settings, &[("X", "shared"), ("Y", "own")]);
    remove(&alone, "Y", Some(&claude)).await;
    assert_has(&settings, &[("X", "shared")]);
    assert_has(&config, &[("X", "shared"), ("Y", "own")]);
    remove(&alone, "X", Some(&agy)).await;
    assert_eq!(value(&alone, "X", Some(&agy)).await.status, 404);
    assert_eq!(
        get(&alone).await["variables"],
        json!([
            {"name": "X", "shared": true, "own": []},
            {"name": "Y", "shared": false, "own": [codex]},
        ])
    );
}

#[tokio::test]
async fn the_file_of_a_removed_agent_stays_as_it_is() {
    let alone = Alone::start().await;
    let (gone, gone_path) = agent(&alone, "claude", "gone");
    let (_, stays) = agent(&alone, "claude", "stays");
    set(&alone, "X", None, "x").await;
    set(&alone, "Y", Some(&gone), "y").await;
    alone.state.sessions.remove_agent(&gone).await.unwrap();
    let listed = json!([{"name": "X", "shared": true, "own": []}]);
    assert_eq!(get(&alone).await["variables"], listed);
    set(&alone, "X", None, "changed").await;
    assert_has(&stays, &[("X", "changed")]);
    remove(&alone, "X", None).await;
    assert_has(&stays, &[]);
    assert_has(&gone_path, &[("X", "x"), ("Y", "y")]);
}
