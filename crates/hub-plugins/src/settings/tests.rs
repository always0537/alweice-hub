use super::*;
use crate::alone::{Alone, url_of};
use crate::pending;
use crate::service::LIMIT;
use crate::store;
use crate::testing::{SKILL, own};

const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const SKILLS: [(&str, &str); 1] = [("skills/a/SKILL.md", SKILL)];

fn rows(c: &Connection) -> Vec<String> {
    let mut rows: Vec<String> = all(c)
        .unwrap()
        .into_iter()
        .map(|row| format!("{} {} {}", row.agent, row.plugin, row.is_on))
        .collect();
    rows.sort();
    rows
}

fn setting(agent: &str, plugin: &str, is_on: bool) -> Setting {
    Setting {
        agent: agent.into(),
        plugin: plugin.into(),
        is_on,
    }
}

#[test]
fn what_is_set() {
    let dir = tempfile::tempdir().unwrap();
    let conn = store::open(dir.path()).unwrap();
    for id in ["a", "b"] {
        let sql = "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
                   VALUES (?1, 'claude', ?1, ?1, ?1, ?1)";
        conn.execute(sql, [id]).unwrap();
    }
    assert_eq!(find(&conn, "a", "jira").unwrap(), None);

    set(&conn, "a", "jira", true).unwrap();
    set(&conn, "b", "jira", false).unwrap();
    set(&conn, "b", "wiki", true).unwrap();
    set(&conn, "a", "JIRA", false).unwrap();
    set(&conn, "none", "jira", true).unwrap();
    assert_eq!(rows(&conn), ["a jira false", "b jira false", "b wiki true"]);
    assert_eq!(find(&conn, "a", "Jira").unwrap(), Some(false));
    let known = all(&conn).unwrap();
    assert_eq!(is_on(&known, "b", "WIKI"), Some(true));
    assert_eq!(is_on(&known, "a", "wiki"), None);

    assert!(!add(&conn, &setting("a", "Jira", true)).unwrap());
    let left = Pending {
        agent: "a".into(),
        plugin: "wiki".into(),
        is_on: false,
        own: None,
        had_ours: false,
        error: Some("no".into()),
    };
    pending::add(&conn, &left).unwrap();
    assert!(!add(&conn, &setting("a", "wiki", true)).unwrap());
    assert!(!add(&conn, &setting("none", "wiki", true)).unwrap());
    pending::done(&conn, "a", "wiki").unwrap();
    assert!(add(&conn, &setting("a", "wiki", true)).unwrap());
    assert_eq!(
        rows(&conn),
        ["a jira false", "a wiki true", "b jira false", "b wiki true"]
    );

    forget(&conn, "JIRA").unwrap();
    conn.execute("DELETE FROM agents WHERE id = 'b'", [])
        .unwrap();
    assert_eq!(rows(&conn), ["a wiki true"]);
}

#[tokio::test]
async fn the_first_start_keeps_everything_as_it_is() {
    let (mut alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    alone.put_in_store(&id, "jira", &SKILLS);
    alone.put("claude", "jira", true);
    alone.put("codex", "jira", false);
    assert!(alone.set().await.is_empty());
    alone.restart().await;
    alone.quiet().await;
    let set = ["agy jira off", "claude jira on", "codex jira off"];
    assert_eq!(alone.set().await, set);
    assert_eq!(alone.changes_in_agents(), [""; 0]);
    assert!(alone.jobs().is_empty());
    assert_eq!(alone.hubs_copies("claude"), ["jira on"]);
    assert_eq!(alone.hubs_copies("codex"), ["jira off"]);
    assert!(alone.hubs_copies("agy").is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_is_not_written_down() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    alone.put_in_store(&id, "jira", &SKILLS);
    alone.put_in_store(&id, "wiki", &SKILLS);
    let held = alone.fake.hold("claude", "install_copy");
    alone.put("claude", "wiki", true);
    alone.leave_failed("wiki", "claude", false, None).await;
    alone.fake.fail("codex", "list", "codex cannot be read");
    alone.put("codex", "jira", true);
    alone.fake.put("agy", own("Jira", None, "1.0.0", true));
    alone.plugins.check().await.unwrap();
    alone.held_at("claude", "install_copy").await;
    assert_eq!(alone.set().await, ["agy wiki off"]);
    held.add_permits(9);
    alone.quiet().await;
    assert_eq!(alone.set().await, ["agy wiki off", "claude jira off"]);
    assert_eq!(alone.hubs_copies("claude"), ["jira off", "wiki on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_change_that_worked_is_kept() {
    let (mut alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    alone.fake.fail("codex", "turn_on", "codex said no");
    assert!(alone.take(&id, "jira").await.is_some());
    assert_eq!(alone.set().await, ["agy jira on", "claude jira on"]);

    assert_eq!(alone.switch("jira", "claude", false).await, None);
    assert_eq!(alone.set().await, ["agy jira on", "claude jira off"]);
    alone.fake.fail("claude", "turn_on", "claude said no");
    assert!(alone.switch("jira", "claude", true).await.is_some());
    assert_eq!(alone.set().await, ["agy jira on", "claude jira off"]);
    assert_eq!(alone.switch("jira", "agy", false).await, None);
    assert_eq!(alone.set().await, ["agy jira off", "claude jira off"]);

    alone.leave_failed("jira", "claude", true, None).await;
    alone.fake.fail("claude", "set_on", "claude said no");
    assert!(alone.settle("claude").await.is_some());
    assert_eq!(alone.set().await, ["agy jira off", "claude jira off"]);
    alone.fake.mend("claude", "set_on");
    assert_eq!(alone.settle("claude").await, None);
    assert_eq!(alone.set().await, ["agy jira off", "claude jira on"]);

    let theirs = |on| own("wiki", Some("qa"), "1.0.0", on);
    alone.fake.put("claude", theirs(false));
    alone.fake.put("codex", theirs(true));
    alone.fake.fail("codex", "install_copy", "codex said no");
    let moved = alone.move_of(&id, "wiki", &["claude", "codex"]).await;
    assert!(moved.is_some());
    let set = [
        "agy jira off",
        "agy wiki on",
        "claude jira on",
        "claude wiki off",
    ];
    assert_eq!(alone.set().await, set);

    alone.fake.mend("claude", "turn_on");
    alone.restart().await;
    alone.quiet().await;
    let set = alone.set().await;
    assert!(set.contains(&"claude jira on".to_string()), "{set:?}");
    alone.fake.hold("claude", "turn_off");
    let asked = alone.plugins.switch("jira".into(), "claude".into(), false);
    let job = alone.begin(asked).await;
    alone.held_at("claude", "turn_off").await;
    alone.time_passes(LIMIT).await;
    let failed = alone.end_of(&job).await.unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    assert_eq!(alone.set().await, set);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_update_goes_by_the_setting() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    for on in [false, true] {
        for kind in KINDS {
            assert_eq!(alone.switch("jira", kind, on).await, None);
        }
        let set = alone.set().await;
        let wanted = |kind: &str| match (kind, on) {
            (_, true) => vec!["jira on"],
            ("agy", false) => vec![],
            (_, false) => vec!["jira off"],
        };
        let upset = || {
            for kind in ["claude", "codex"] {
                alone.change_in_agent(kind, "jira", Some(!on));
            }
            alone.change_in_agent("agy", "jira", (!on).then_some(true));
        };

        upset();
        let skill = format!("{SKILL}{on}");
        let files = [("jira/skills/a/SKILL.md", &*skill)];
        alone.git.commit(&url_of("qa"), &files);
        alone.refresh_and_rest(&id).await;
        assert_eq!(alone.update().await, None);
        for kind in KINDS {
            assert_eq!(alone.hubs_copies(kind), wanted(kind), "{kind} {on}");
        }
        assert_eq!(alone.set().await, set);

        upset();
        for kind in KINDS {
            assert_eq!(alone.settle(kind).await, None);
            assert_eq!(alone.hubs_copies(kind), wanted(kind), "{kind} {on}");
        }
        assert_eq!(alone.set().await, set);
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn settings_go_with_the_plugin() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    alone.put_setting("codex", "Jira", false).await;
    alone.put_setting("codex", "wiki", false).await;
    let why = "codex said no";
    alone.fake.fail_times("codex", "turn_on", why, 1);
    assert!(alone.take(&id, "jira").await.is_some());
    let set = ["agy jira on", "claude jira on", "codex wiki off"];
    assert_eq!(alone.set().await, set);
    let theirs = own("wiki", Some("qa"), "1.0.0", true);
    alone.fake.put("claude", theirs);
    alone.fake.fail_times("codex", "install_copy", why, 2);
    assert!(alone.move_of(&id, "wiki", &["claude"]).await.is_some());
    let of_claude = ["claude jira on", "claude wiki on"];
    let of_agy = ["agy jira on", "agy wiki on"];
    assert_eq!(alone.set().await, [of_agy, of_claude].concat());

    let gone = "DELETE FROM agents WHERE id = 'agy'";
    alone.db(|c| c.execute(gone, [])).await;
    assert_eq!(alone.set().await, of_claude);

    assert_eq!(alone.switch("jira", "claude", false).await, None);
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(alone.set().await, ["claude wiki on"]);
    assert_eq!(alone.take(&id, "jira").await, None);
    let set = ["claude jira on", "claude wiki on", "codex jira on"];
    assert_eq!(alone.set().await, set);
    alone.plugins.shutdown().await;
}
