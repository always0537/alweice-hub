use std::fs;

use hub_platform::testing::write_failing_cli;
use serde_json::json;

use super::*;
use crate::alone::Alone;
use crate::alone::projects::key_of;
use crate::store;

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

fn agent(conn: &Connection, kind: &str) {
    let sql = "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
               VALUES (?1, ?1, ?1, ?1, ?1, ?1)";
    conn.execute(sql, [kind]).unwrap();
}

fn all(conn: &Connection) -> Vec<String> {
    let mut rows = conn
        .prepare(
            "SELECT kind || ' ' || project_key || ' ' || plugin || ' ' || is_on
             FROM project_switches ORDER BY 1",
        )
        .unwrap();
    let rows = rows.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn rows() {
    let dir = tempfile::tempdir().unwrap();
    let conn = store::open(dir.path()).unwrap();
    agent(&conn, "a");
    agent(&conn, "b");
    assert!(of_kind(&conn, "a").unwrap().is_empty());

    set(&conn, "a", "p", "jira", Some(true)).unwrap();
    set(&conn, "a", "p", "jenkins", Some(false)).unwrap();
    set(&conn, "a", "q", "jira", Some(false)).unwrap();
    set(&conn, "b", "p", "jira", Some(false)).unwrap();
    let switches = |all: &[(&str, bool)]| -> BTreeMap<String, bool> {
        all.iter()
            .map(|(name, on)| (name.to_string(), *on))
            .collect()
    };
    assert_eq!(
        of_kind(&conn, "a").unwrap(),
        BTreeMap::from([
            (
                "p".to_string(),
                switches(&[("jenkins", false), ("jira", true)])
            ),
            ("q".to_string(), switches(&[("jira", false)])),
        ])
    );

    set(&conn, "a", "p", "Jira", Some(false)).unwrap();
    assert_eq!(
        all(&conn),
        ["a p Jira 0", "a p jenkins 0", "a q jira 0", "b p jira 0"]
    );
    set(&conn, "a", "p", "JENKINS", None).unwrap();
    set(&conn, "a", "p", "none", None).unwrap();
    assert_eq!(all(&conn), ["a p Jira 0", "a q jira 0", "b p jira 0"]);
    set(&conn, "none", "p", "jira", Some(true)).unwrap();
    assert_eq!(all(&conn).len(), 3);

    set(&conn, "b", "p", "jenkins", Some(true)).unwrap();
    forget(&conn, "JIRA").unwrap();
    assert_eq!(all(&conn), ["b p jenkins 1"]);

    assert_eq!(kind_of(&conn, "a").unwrap(), Some("a".to_string()));
    assert_eq!(kind_of(&conn, "none").unwrap(), None);
}

#[tokio::test]
async fn starts_with_the_projects_plugins() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let (work, other) = (alone.new_dir("work"), alone.new_dir("other"));
    let given = async || alone.projects.for_launch("claude", &work).await.unwrap();
    assert_eq!(given().await, None);
    alone
        .switch_in_project("claude", &key_of(&other), "jira", true)
        .await;
    alone
        .switch_in_project("codex", &key_of(&work), "jira", true)
        .await;
    assert_eq!(given().await, None);

    let expected = |switches: &[(&str, bool)]| {
        let switches = switches.iter().map(|(name, on)| (name.to_string(), *on));
        Some(PluginSwitches {
            market: alone.inner().market.clone(),
            hub: alone.inner().hub_id.clone(),
            folders: alone.folders(),
            switches: switches.collect(),
        })
    };
    alone
        .switch_in_project("claude", &key_of(&work), "jira", false)
        .await;
    assert_eq!(given().await, expected(&[("jira", false)]));
    alone
        .switch_in_project("claude", &key_of(&work), "wiki", true)
        .await;
    let both = expected(&[("jira", false), ("wiki", true)]);
    assert_eq!(given().await, both);
    fs::remove_dir_all(alone.inner().store().join("plugins")).unwrap();
    assert_eq!(given().await, both);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_stops_a_start() {
    let (mut alone, _) = Alone::with_projects(&KINDS).await;
    let why = "fatal: detected dubious ownership of abcdefghijklmnopqrstuvwxyz0123456789";
    let git = write_failing_cli(&alone.new_dir("failing-git"), "git", why, 128).unwrap();
    let db = alone.inner().settings.db.clone();
    alone.projects.folders = Folders::new(db, Some(git), |_, _| {});
    let (known, unknown) = (alone.new_dir("known"), alone.new_dir("unknown"));
    for folder in [&known, &unknown] {
        alone
            .switch_in_project("claude", &key_of(folder), "jira", false)
            .await;
    }
    alone.work_in(&[&known]).await;
    let given = async |cwd: &Path| {
        let given = alone.projects.for_launch("claude", cwd).await?;
        Ok::<_, String>(given.map(|given| json!(given.switches)))
    };
    assert_eq!(given(&unknown).await, Ok(None));
    let log = alone.log();
    let shown = "fatal: detected dubious ownership of [redacted]";
    assert!(log.contains(shown), "{log}");
    assert_eq!(given(&known).await, Ok(Some(json!({ "jira": false }))));

    let gone = "ALTER TABLE project_switches RENAME TO away";
    alone.db(|c| c.execute(gone, [])).await;
    assert!(given(&known).await.is_err());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_is_being_removed_cannot_be_set() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    alone.fake.fail("claude", "remove", "claude said no");
    let work = alone.new_dir("work");
    let on = Some(true);
    assert!(alone.set_at("claude", &work, "jira", on).await.is_ok());
    assert!(alone.uninstall("jira").await.is_some());
    let off = alone.folders().join("off/jira");
    fs::remove_dir_all(&off).unwrap();
    let before = alone.switched_in_projects().await;
    assert_eq!(before, [format!("claude {} jira 1", key_of(&work))]);
    for agent in ["claude", "agy"] {
        for on in [on, Some(false), None] {
            let refused = alone.set_at(agent, &work, "JIRA", on).await;
            assert!(matches!(refused, Err(NotSet::Removing)), "{agent} {on:?}");
        }
        for on in [on, None] {
            assert!(alone.set_at(agent, &work, "wiki", on).await.is_ok());
        }
    }
    assert_eq!(alone.switched_in_projects().await, before);
    assert!(!off.exists());
    alone.plugins.shutdown().await;
}
