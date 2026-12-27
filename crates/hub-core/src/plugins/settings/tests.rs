use super::*;
use crate::plugins::pending;
use crate::store;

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
    // The same plugin in another case.
    set(&conn, "a", "JIRA", false).unwrap();
    // An agent that is gone.
    set(&conn, "none", "jira", true).unwrap();
    assert_eq!(rows(&conn), ["a jira false", "b jira false", "b wiki true"]);
    assert_eq!(find(&conn, "a", "Jira").unwrap(), Some(false));
    let known = all(&conn).unwrap();
    assert_eq!(is_on(&known, "b", "WIKI"), Some(true));
    assert_eq!(is_on(&known, "a", "wiki"), None);

    // What is set stays, and so does what is still to be done.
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
