use super::*;
use crate::store;

fn recorded(conn: &mut Connection, paths: &[&str]) {
    for path in paths {
        record(conn, Path::new(path)).unwrap();
    }
}

#[test]
fn keeps_ten_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = store::open(dir.path()).unwrap();
    assert!(entries(&conn).unwrap().is_empty());
    recorded(&mut conn, &["/a", "/b", "/a"]);
    assert_eq!(entries(&conn).unwrap(), ["/a", "/b"]);

    // Another spelling with the same key: only the text of the path changes.
    conn.execute("UPDATE file_roots SET path = '/old' WHERE path = '/b'", [])
        .unwrap();
    recorded(&mut conn, &["/b"]);
    assert_eq!(entries(&conn).unwrap(), ["/b", "/a"]);

    let many: Vec<String> = (1..=11).map(|n| format!("/n{n}")).collect();
    recorded(
        &mut conn,
        &many.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let newest: Vec<String> = many.iter().skip(1).rev().cloned().collect();
    assert_eq!(entries(&conn).unwrap(), newest);
}
