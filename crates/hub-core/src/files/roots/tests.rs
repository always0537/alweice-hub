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

struct Setup {
    tmp: tempfile::TempDir,
    deps: Deps,
}

/// A home folder `home` beside the data folder.
fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let deps = Deps {
        db: Db::new(store::open(&data).unwrap()),
        home: Some(tmp.path().join("home")),
        log: Log::new(&data),
    };
    Setup { tmp, deps }
}

impl Setup {
    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.tmp.path().to_path_buf(), |p, part| p.join(part))
    }

    fn mkdir(&self, rel: &str) {
        fs::create_dir_all(self.path(rel)).unwrap();
    }

    /// Starts the list over with `rels`, the first one the most recent.
    async fn list(&self, rels: &[&str]) {
        let paths: Vec<PathBuf> = rels.iter().rev().map(|r| self.path(r)).collect();
        self.deps
            .db
            .call(move |conn| {
                conn.execute("DELETE FROM file_roots", [])?;
                paths.iter().try_for_each(|p| record(conn, p))
            })
            .await
            .unwrap();
    }

    async fn moved(&self, moves: &[(&str, &str)]) {
        let moves = moves
            .iter()
            .map(|(from, to)| (self.path(from), self.path(to)))
            .collect();
        moved(&self.deps, moves).await;
    }

    async fn assert_list(&self, rels: &[&str]) {
        let expected: Vec<String> = rels
            .iter()
            .map(|r| self.path(r).to_string_lossy().into_owned())
            .collect();
        let found = self.deps.db.call(|conn| entries(conn)).await.unwrap();
        assert_eq!(found, expected);
    }
}

#[tokio::test]
async fn moved_looks_at_each_folder() {
    let s = setup();
    for rel in ["x/p/stayed", "d/p/stayed", "d/p/went"] {
        s.mkdir(rel);
    }
    fs::write(s.path("d/p/file"), b"x").unwrap();
    s.list(&["x/p/stayed", "x/p/went", "x/p/nowhere", "x/p/file", "x/p"])
        .await;
    s.moved(&[("x/p", "d/p")]).await;
    s.assert_list(&["x/p/stayed", "d/p/went", "x/p/nowhere", "x/p/file", "x/p"])
        .await;

    s.mkdir("home/in");
    s.list(&["old/in", "old", "d"]).await;
    s.moved(&[("old", "home")]).await;
    s.assert_list(&["home/in", "d"]).await;
}

#[tokio::test]
async fn the_longest_from_wins() {
    let s = setup();
    for rel in ["d/p/sub/deep", "d/p/sub (1)/deep", "d/p/other"] {
        s.mkdir(rel);
    }
    let moves = [("x/p", "d/p"), ("x/p/sub", "d/p/sub (1)")];
    for moves in [moves, [moves[1], moves[0]]] {
        s.list(&["x/p/sub/deep", "x/p/other"]).await;
        s.moved(&moves).await;
        s.assert_list(&["d/p/sub (1)/deep", "d/p/other"]).await;
    }

    fs::remove_dir(s.path("d/p/sub (1)/deep")).unwrap();
    s.list(&["x/p/sub/deep", "x/p/other"]).await;
    s.moved(&moves).await;
    s.assert_list(&["x/p/sub/deep", "d/p/other"]).await;
}

#[tokio::test]
async fn a_row_changed_meanwhile_is_left() {
    let s = setup();
    s.list(&["a", "b"]).await;
    let (a, b, to) = (s.path("a"), s.path("b"), s.path("to"));
    let read = s.deps.db.call(|conn| rows(conn)).await.unwrap();
    s.deps
        .db
        .call(move |conn| {
            record(conn, &b)?;
            let changes: Vec<(Row, PathBuf)> = read
                .into_iter()
                .map(|row| {
                    let to = if Path::new(&row.path) == a { &to } else { &a };
                    (row, to.clone())
                })
                .collect();
            replace(conn, &changes, None)
        })
        .await
        .unwrap();
    s.assert_list(&["b", "to"]).await;
}
