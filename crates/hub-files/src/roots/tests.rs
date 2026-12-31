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

mod of_the_routes {
    use super::*;
    use crate::manage::rename::rename;
    use crate::rig::{Answer, Rig, body, browser, text};

    async fn add_text(rig: &Rig, path: &str) {
        let asked = body(&json!({ "path": path }));
        let added = add(rig.state(), browser(), HeaderMap::new(), asked).await;
        assert_eq!(Answer::of(added).await.status, 204);
    }

    async fn roots(rig: &Rig) -> Vec<String> {
        let listed = list(rig.state(), browser(), HeaderMap::new()).await;
        let listed = Answer::of(listed).await.json();
        let folders = listed["folders"].as_array().unwrap().iter();
        folders
            .map(|folder| folder["path"].as_str().unwrap().to_string())
            .collect()
    }

    fn texts(rig: &Rig, names: &[&str]) -> Vec<String> {
        let names = names.iter();
        names.map(|name| rig.normalized(&rig.at(name))).collect()
    }

    async fn listing(names: &[&str]) -> Rig {
        let rig = Rig::new();
        for name in names.iter().rev() {
            add_text(&rig, &text(&rig.folder(name))).await;
        }
        assert_eq!(roots(&rig).await, texts(&rig, names));
        rig
    }

    async fn rename_to(rig: &Rig, from: &str, name: &str) {
        let asked = body(&json!({"path": texts(rig, &[from])[0], "name": name}));
        let renamed = rename(rig.state(), browser(), HeaderMap::new(), asked).await;
        assert_eq!(Answer::of(renamed).await.status, 200);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn case_only_differences_are_one_folder() {
        let rig = listing(&["Docs"]).await;
        let upper = texts(&rig, &["Docs"])[0].to_uppercase();
        add_text(&rig, &upper).await;
        assert_eq!(roots(&rig).await, [upper]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn case_tells_folders_apart() {
        listing(&["docs", "Docs"]).await;
    }

    #[tokio::test]
    async fn the_home_folder_is_not_kept() {
        let rig = Rig::new();
        add_text(&rig, "~").await;
        add_text(&rig, &text(&rig.home())).await;
        assert!(roots(&rig).await.is_empty());
        add_text(&rig, &text(&rig.folder("a"))).await;
        assert_eq!(roots(&rig).await, texts(&rig, &["a"]));
    }

    #[tokio::test]
    async fn a_rename_moves_the_list_along() {
        let rig = listing(&["x/p/sub", "y", "x/pp", "x/p"]).await;
        rename_to(&rig, "x/p", "q").await;
        let moved = texts(&rig, &["x/q/sub", "y", "x/pp", "x/q"]);
        assert_eq!(roots(&rig).await, moved);
    }

    #[tokio::test]
    async fn two_that_become_one_folder() {
        for order in [["x/new", "y", "x/old"], ["x/old", "y", "x/new"]] {
            let rig = listing(&order).await;
            fs::remove_dir(rig.at("x/new")).unwrap();
            rename_to(&rig, "x/old", "new").await;
            assert_eq!(roots(&rig).await, texts(&rig, &["x/new", "y"]));
        }
    }

    #[tokio::test]
    async fn a_change_of_case_only() {
        let rig = listing(&["x/Docs/sub", "y", "x/Docs"]).await;
        rename_to(&rig, "x/Docs", "docs").await;
        let moved = texts(&rig, &["x/docs/sub", "y", "x/docs"]);
        assert_eq!(roots(&rig).await, moved);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_change_of_case_leaves_the_other_folder() {
        let rig = listing(&["x/DOCS", "x/Docs"]).await;
        rename_to(&rig, "x/Docs", "docs").await;
        assert_eq!(roots(&rig).await, texts(&rig, &["x/DOCS", "x/docs"]));
    }

    #[tokio::test]
    async fn a_rename_succeeds_without_the_list() {
        let rig = Rig::new();
        let old = rig.folder("old");
        rig.db().execute("DROP TABLE file_roots", []).unwrap();
        let errors = || rig.log().matches(" ERROR ").count();
        let before = errors();
        rename_to(&rig, "old", "new").await;
        assert!(!old.exists() && rig.home().join("new").is_dir());
        assert_eq!(errors(), before + 1);
    }
}
