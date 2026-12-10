use super::*;
use crate::store;

fn main_known(branch: &str) -> Known {
    Known {
        kind: FolderKind::Main,
        repo: Some(RepoView {
            key: "k".into(),
            name: "r".into(),
            root: "/r".into(),
        }),
        subpath: Some("web".into()),
        branch: Some(branch.into()),
        head: None,
    }
}

#[test]
fn folders_table_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let conn = store::open(tmp.path()).unwrap();
    db::save(&conn, "a", &main_known("main")).unwrap();
    let plain = Known {
        kind: FolderKind::Plain,
        ..Known::unknown()
    };
    db::save(&conn, "b", &plain).unwrap();
    // The same key again: replaced, not added.
    db::save(&conn, "a", &main_known("other")).unwrap();
    assert_eq!(
        db::load_all(&conn).unwrap(),
        vec![
            ("a".to_string(), main_known("other")),
            ("b".to_string(), plain)
        ]
    );
    db::delete(&conn, "a").unwrap();
    assert_eq!(db::load_all(&conn).unwrap().len(), 1);
    // A kind this version does not know is unknown.
    conn.execute("UPDATE folders SET kind = 'odd'", []).unwrap();
    assert_eq!(db::load_all(&conn).unwrap()[0].1.kind, FolderKind::Unknown);
}
