use super::*;
use crate::store;

/// An agent called as its kind.
fn agent(conn: &Connection, kind: &str) {
    let sql = "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
               VALUES (?1, ?1, ?1, ?1, ?1, ?1)";
    conn.execute(sql, [kind]).unwrap();
}

/// Everything set, as `kind project plugin on`.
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

    // The same plugin in another case.
    set(&conn, "a", "p", "Jira", Some(false)).unwrap();
    assert_eq!(
        all(&conn),
        ["a p Jira 0", "a p jenkins 0", "a q jira 0", "b p jira 0"]
    );
    set(&conn, "a", "p", "JENKINS", None).unwrap();
    set(&conn, "a", "p", "none", None).unwrap();
    assert_eq!(all(&conn), ["a p Jira 0", "a q jira 0", "b p jira 0"]);
    // No agent of that kind.
    set(&conn, "none", "p", "jira", Some(true)).unwrap();
    assert_eq!(all(&conn).len(), 3);

    set(&conn, "b", "p", "jenkins", Some(true)).unwrap();
    forget(&conn, "JIRA").unwrap();
    assert_eq!(all(&conn), ["b p jenkins 1"]);

    assert_eq!(kind_of(&conn, "a").unwrap(), Some("a".to_string()));
    assert_eq!(kind_of(&conn, "none").unwrap(), None);
}
