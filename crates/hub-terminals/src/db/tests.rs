use hub_base::store::open_partial;

use super::*;

fn open(dir: &tempfile::TempDir) -> Connection {
    let migrations = [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat();
    open_partial(dir.path(), &migrations).unwrap()
}

fn terminal(id: &str, cwd: &str) -> Record {
    Record {
        id: id.to_string(),
        name: "PowerShell".to_string(),
        shell: "powershell".to_string(),
        cwd: cwd.to_string(),
        created_at: 7,
        last_typed_at: None,
        pinned_at: None,
        end_reason: None,
    }
}

fn paths(conn: &Connection) -> Vec<String> {
    let folders = last_used(conn).unwrap().folders;
    folders.into_iter().map(|folder| folder.path).collect()
}

#[test]
fn the_list_keeps_what_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    assert_eq!(list(&conn).unwrap(), []);
    let mut first = Record {
        last_typed_at: Some(8),
        ..terminal("1", "/a")
    };
    insert(&mut conn, &first).unwrap();
    insert(&mut conn, &terminal("2", "/b")).unwrap();

    first.name = "dev".to_string();
    first.pinned_at = Some(9);
    first.end_reason = Some(EndReason::Exit);
    save(&conn, &first).unwrap();
    assert_eq!(list(&conn).unwrap(), [first.clone(), terminal("2", "/b")]);

    first.pinned_at = None;
    first.end_reason = None;
    save_started(&mut conn, &first).unwrap();
    remove(&conn, "2").unwrap();
    assert_eq!(list(&conn).unwrap(), [first]);
}

#[test]
fn only_those_that_ran_end_with_the_hub() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    let ended = Record {
        end_reason: Some(EndReason::Exit),
        ..terminal("1", "/a")
    };
    insert(&mut conn, &ended).unwrap();
    insert(&mut conn, &terminal("2", "/a")).unwrap();
    end_all_running(&conn).unwrap();
    let reasons: Vec<_> = list(&conn).unwrap().iter().map(|t| t.end_reason).collect();
    assert_eq!(
        reasons,
        [Some(EndReason::Exit), Some(EndReason::HubStopped)]
    );
}

#[test]
fn the_last_30_folders_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    let nothing = LastUsed {
        shell: None,
        folders: Vec::new(),
    };
    assert_eq!(last_used(&conn).unwrap(), nothing);
    for n in 0..31 {
        insert(&mut conn, &terminal(&n.to_string(), &format!("/{n}"))).unwrap();
    }
    let kept: Vec<String> = (1..31).rev().map(|n| format!("/{n}")).collect();
    assert_eq!(paths(&conn), kept);

    let again = Record {
        shell: "cmd".to_string(),
        ..terminal("5", "/5")
    };
    save_started(&mut conn, &again).unwrap();
    assert_eq!(paths(&conn)[..2], ["/5", "/30"]);
    assert_eq!(paths(&conn).len(), 30);
    let last = last_used(&conn).unwrap();
    assert_eq!(last.shell.as_deref(), Some("cmd"));
    assert_eq!(last.folders[0].used, 32);
}

#[test]
fn a_terminal_that_cannot_be_added_leaves_no_trace() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    insert(&mut conn, &terminal("1", "/a")).unwrap();
    let same_id = Record {
        shell: "cmd".to_string(),
        ..terminal("1", "/b")
    };
    assert!(insert(&mut conn, &same_id).is_err());
    assert_eq!(paths(&conn), ["/a"]);
    let last = last_used(&conn).unwrap();
    assert_eq!(last.shell.as_deref(), Some("powershell"));
}
