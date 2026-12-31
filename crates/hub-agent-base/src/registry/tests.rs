use super::*;

const SCHEMA: &str = include_str!("../../../hub-base/migrations/0002_agents.sql");

#[test]
fn a_unique_index_stops_what_the_checks_missed() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    let path = PathBuf::from("home").join(".claude");
    let row = |name: &str, dir_key: &str| Prepared {
        id: ulid::Ulid::new().to_string(),
        kind: "claude",
        dir: None,
        dir_key: dir_key.to_string(),
        dir_path: path.clone(),
        name: name.to_string(),
        name_key: name_key(name),
    };
    insert(&mut conn, &row("work", "")).unwrap();
    let tx = conn.transaction().unwrap();
    assert_eq!(
        write(&tx, &row("other", "")),
        Err(AgentError::DuplicateDir(
            path.display().to_string(),
            "work".into()
        ))
    );
    assert_eq!(
        write(&tx, &row("Work", "x")),
        Err(AgentError::DuplicateName("Work".into()))
    );
}
