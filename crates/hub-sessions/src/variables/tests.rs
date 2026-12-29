use hub_agent_base::session::Variables;
use rusqlite::Connection;

use super::*;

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
    // Two agents of one kind.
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
