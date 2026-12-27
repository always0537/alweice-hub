use super::*;
use crate::store;

fn agent(conn: &Connection, id: &str) {
    let sql = "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
               VALUES (?1, 'claude', ?1, ?1, ?1, ?1)";
    conn.execute(sql, [id]).unwrap();
}

fn update(agent: &str, plugin: &str, is_on: bool) -> Pending {
    Pending {
        agent: agent.into(),
        plugin: plugin.into(),
        is_on,
        own: None,
        had_ours: true,
        error: None,
    }
}

#[test]
fn rows() {
    let dir = tempfile::tempdir().unwrap();
    let conn = store::open(dir.path()).unwrap();
    agent(&conn, "a");
    agent(&conn, "b");
    assert_eq!(all(&conn).unwrap(), []);

    let first = update("b", "jira", false);
    let by_name = Pending {
        own: Some(String::new()),
        had_ours: false,
        ..update("a", "jira", true)
    };
    let moved = Pending {
        own: Some("elsewhere".into()),
        ..update("a", "anc", true)
    };
    let written = [first.clone(), by_name.clone(), moved.clone()];
    for row in &written {
        add(&conn, row).unwrap();
    }
    assert_eq!(all(&conn).unwrap(), written);

    // The same plugin in another case: what is there stays.
    add(&conn, &update("b", "JIRA", true)).unwrap();
    // An agent that is gone.
    add(&conn, &update("none", "jira", true)).unwrap();
    assert_eq!(all(&conn).unwrap(), written);
    assert_eq!(find(&conn, "b", "Jira").unwrap(), Some(first));
    assert_eq!(find(&conn, "b", "anc").unwrap(), None);

    assert!(set_on(&conn, "b", "JIRA", true).unwrap());
    assert!(!set_on(&conn, "b", "anc", true).unwrap());
    set_error(&conn, "b", "JIRA", "no").unwrap();
    let changed = Pending {
        error: Some("no".into()),
        ..update("b", "jira", true)
    };
    assert_eq!(
        all(&conn).unwrap(),
        [changed, by_name.clone(), moved.clone()]
    );

    // An update that is to become a move, and a move that is one already.
    let to_move = |agent: &str, is_on: bool, had_ours: bool| Pending {
        own: Some(String::new()),
        had_ours,
        ..update(agent, "jira", is_on)
    };
    add_move(&conn, &to_move("a", false, false)).unwrap();
    assert_eq!(all(&conn).unwrap()[1], by_name);
    // With the Hub's copy there it is as it was to be, without it as the user's own is.
    add_move(&conn, &to_move("b", false, true)).unwrap();
    let kept = to_move("b", true, true);
    assert_eq!(find(&conn, "b", "jira").unwrap(), Some(kept));
    conn.execute(
        "UPDATE plugin_pending SET own = NULL WHERE agent_id = 'b'",
        [],
    )
    .unwrap();
    add_move(&conn, &to_move("b", false, false)).unwrap();
    let changed = to_move("b", false, false);
    assert_eq!(find(&conn, "b", "jira").unwrap(), Some(changed.clone()));

    // New in the store: only a move stays.
    let new = Pending {
        had_ours: false,
        ..update("a", "wiki", true)
    };
    add(&conn, &update("a", "wiki", false)).unwrap();
    add_new(&conn, &new).unwrap();
    assert_eq!(find(&conn, "a", "wiki").unwrap(), Some(new));
    forget_new(&conn, "a", "WIKI").unwrap();
    assert_eq!(find(&conn, "a", "wiki").unwrap(), None);
    add_new(&conn, &update("a", "jira", true)).unwrap();
    forget_new(&conn, "a", "jira").unwrap();
    assert_eq!(find(&conn, "a", "jira").unwrap(), Some(by_name.clone()));

    // Only what is still to be installed is off after a removal.
    let new = Pending {
        had_ours: false,
        ..update("a", "wiki", true)
    };
    let had = update("b", "wiki", true);
    for row in [&new, &had] {
        add(&conn, row).unwrap();
    }
    for (agent, plugin) in [("a", "WIKI"), ("b", "wiki"), ("a", "jira")] {
        turn_off_new(&conn, agent, plugin).unwrap();
    }
    let is_on = |agent: &str, plugin: &str| find(&conn, agent, plugin).unwrap().unwrap().is_on;
    assert!(!is_on("a", "wiki"));
    assert!(is_on("b", "wiki"));
    assert_eq!(find(&conn, "a", "jira").unwrap(), Some(by_name.clone()));
    forget(&conn, "wiki").unwrap();

    done(&conn, "a", "JIRA").unwrap();
    assert_eq!(all(&conn).unwrap(), [changed, moved.clone()]);
    conn.execute("DELETE FROM agents WHERE id = 'b'", [])
        .unwrap();
    assert_eq!(all(&conn).unwrap(), [moved]);
    forget(&conn, "ANC").unwrap();
    assert_eq!(all(&conn).unwrap(), []);
}
