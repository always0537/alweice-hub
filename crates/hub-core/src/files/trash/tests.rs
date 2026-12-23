use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

use super::*;
use crate::clock::ManualClock;
use crate::store;

const START: i64 = 1_800_000_000;

/// Drives by folder: a path is on the drive of the longest registered folder it is under, and
/// on `main` otherwise.
struct FakeVolumes {
    main: PathBuf,
    others: Mutex<Vec<(PathBuf, String)>>,
}

impl FakeVolumes {
    fn new(main: &Path) -> Arc<FakeVolumes> {
        Arc::new(FakeVolumes {
            main: main.to_path_buf(),
            others: Mutex::new(Vec::new()),
        })
    }

    /// `root` and all under it is drive `id`, whose root is `root`.
    fn add(&self, root: &Path, id: &str) {
        self.others
            .lock()
            .unwrap()
            .push((root.to_path_buf(), id.to_string()));
    }
}

impl Volumes for FakeVolumes {
    fn volume_of(&self, path: &Path) -> io::Result<hub_platform::Volume> {
        let others = self.others.lock().unwrap();
        let best = others
            .iter()
            .filter(|(root, _)| path.starts_with(root))
            .max_by_key(|(root, _)| root.components().count());
        Ok(match best {
            Some((root, id)) => hub_platform::Volume {
                id: id.clone(),
                root: root.clone(),
            },
            None => hub_platform::Volume {
                id: "main".into(),
                root: self.main.clone(),
            },
        })
    }
}

type Published = Arc<Mutex<Vec<(String, Value)>>>;

struct Setup {
    tmp: tempfile::TempDir,
    clock: Arc<ManualClock>,
    volumes: Arc<FakeVolumes>,
    published: Published,
    trash: Arc<Trash>,
}

impl Setup {
    fn data(&self) -> PathBuf {
        self.tmp.path().join("data")
    }

    fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }

    fn conn(&self) -> rusqlite::Connection {
        store::open(&self.data()).unwrap()
    }

    fn row(&self, id: &str) -> Option<Row> {
        row(&self.conn(), id)
    }

    fn roots(&self) -> Vec<String> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT root FROM trash_roots ORDER BY root")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn rows(&self) -> i64 {
        self.conn()
            .query_row("SELECT COUNT(*) FROM trash_items", [], |r| r.get(0))
            .unwrap()
    }

    fn events(&self) -> usize {
        self.published.lock().unwrap().len()
    }
}

#[derive(Debug, PartialEq)]
struct Row {
    root: String,
    original: String,
    name: String,
    kind: String,
    size: Option<i64>,
    at: i64,
    reason: String,
}

fn row(conn: &rusqlite::Connection, id: &str) -> Option<Row> {
    conn.query_row(
        "SELECT root, original, name, kind, size, at, reason FROM trash_items WHERE id = ?1",
        [id],
        |r| {
            Ok(Row {
                root: r.get(0)?,
                original: r.get(1)?,
                name: r.get(2)?,
                kind: r.get(3)?,
                size: r.get(4)?,
                at: r.get(5)?,
                reason: r.get(6)?,
            })
        },
    )
    .ok()
}

fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let home = tmp.path().join("home");
    fs::create_dir_all(&data).unwrap();
    fs::create_dir_all(&home).unwrap();
    setup_in(tmp, &data, &home)
}

fn setup_in(tmp: tempfile::TempDir, data: &Path, home: &Path) -> Setup {
    let clock = Arc::new(ManualClock::new(START));
    let volumes = FakeVolumes::new(tmp.path());
    let published: Published = Arc::default();
    let seen = published.clone();
    let db = Db::new(store::open(data).unwrap());
    let trash = Trash::new(
        db,
        clock.clone(),
        data.to_path_buf(),
        Some(home.to_path_buf()),
        volumes.clone(),
        Arc::new(move |kind: &str, data: Value| {
            seen.lock().unwrap().push((kind.to_string(), data));
        }),
        Log::new(data),
    );
    Setup {
        tmp,
        clock,
        volumes,
        published,
        trash,
    }
}

/// Waits up to five seconds for `check`.
async fn eventually(mut check: impl FnMut() -> bool) {
    for _ in 0..500 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened");
}

#[tokio::test]
async fn the_data_folders_drive_uses_the_data_folder() {
    let s = setup();
    let item = s.home().join("a.txt");
    fs::write(&item, b"hello").unwrap();
    let id = s.trash.put(&item, Reason::Deleted).await.unwrap();
    let root = s.data().join("trash");
    assert_eq!(fs::read(root.join("files").join(&id)).unwrap(), b"hello");
    assert_eq!(s.roots(), vec![root.to_string_lossy().into_owned()]);
    assert_eq!(s.row(&id).unwrap().root, root.to_string_lossy());
}

#[tokio::test]
async fn the_home_drive_uses_a_hidden_folder_in_home() {
    let s = setup();
    s.volumes.add(&s.data(), "data-drive");
    let item = s.home().join("a.txt");
    fs::write(&item, b"hello").unwrap();
    let id = s.trash.put(&item, Reason::Deleted).await.unwrap();
    let root = s
        .home()
        .join(format!(".alweice-trash-{}", hub_tag(&s.data())));
    assert!(root.join("files").join(&id).is_file());
    assert_eq!(s.roots(), vec![root.to_string_lossy().into_owned()]);
    assert_eq!(
        hub_platform::testing::trash_dir_problem(&root).unwrap(),
        None
    );
}

#[tokio::test]
async fn another_drive_uses_a_folder_at_its_root() {
    let s = setup();
    let other = s.tmp.path().join("other");
    fs::create_dir_all(other.join("docs")).unwrap();
    s.volumes.add(&other, "other-drive");
    let first = other.join("docs").join("a.txt");
    let second = other.join("b.txt");
    fs::write(&first, b"1").unwrap();
    fs::write(&second, b"2").unwrap();
    let a = s.trash.put(&first, Reason::Deleted).await.unwrap();
    let b = s.trash.put(&second, Reason::Deleted).await.unwrap();
    let root = other.join(format!(".alweice-trash-{}", hub_tag(&s.data())));
    assert!(root.join("files").join(&a).is_file());
    assert!(root.join("files").join(&b).is_file());
    assert_eq!(s.roots(), vec![root.to_string_lossy().into_owned()]);

    // A file on the data folder's drive goes to that drive's trash, a second row.
    let home_item = s.home().join("c.txt");
    fs::write(&home_item, b"3").unwrap();
    s.trash.put(&home_item, Reason::Deleted).await.unwrap();
    let mut want = vec![
        root.to_string_lossy().into_owned(),
        s.data().join("trash").to_string_lossy().into_owned(),
    ];
    want.sort();
    assert_eq!(s.roots(), want);
}

#[tokio::test]
async fn only_a_trash_folder_this_hub_made_is_left_as_it_is() {
    let s = setup();
    s.volumes.add(&s.data(), "data-drive");
    let root = s
        .home()
        .join(format!(".alweice-trash-{}", hub_tag(&s.data())));
    let not_private = || {
        hub_platform::testing::trash_dir_problem(&root)
            .unwrap()
            .is_some()
    };
    // A folder at the name that this Hub did not make is set up as a trash folder.
    fs::create_dir(&root).unwrap();
    assert!(not_private());
    let a = s.home().join("a.txt");
    fs::write(&a, b"a").unwrap();
    s.trash.put(&a, Reason::Deleted).await.unwrap();
    assert!(!not_private());

    // Once it is this Hub's, it is not set up again: on Windows that would pass its ACL on to
    // the items in it. Changed by hand here so a second setup would show.
    fs::remove_dir_all(&root).unwrap();
    fs::create_dir(&root).unwrap();
    let b = s.home().join("b.txt");
    fs::write(&b, b"b").unwrap();
    let id = s.trash.put(&b, Reason::Deleted).await.unwrap();
    assert!(root.join("files").join(&id).is_file());
    assert!(not_private());
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_at_the_trash_folders_name_is_no_trash() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup();
    s.volumes.add(&s.data(), "data-drive");
    let root = s
        .home()
        .join(format!(".alweice-trash-{}", hub_tag(&s.data())));
    let theirs = s.tmp.path().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::set_permissions(&theirs, fs::Permissions::from_mode(0o777)).unwrap();
    std::os::unix::fs::symlink(&theirs, &root).unwrap();
    let a = s.home().join("a.txt");
    fs::write(&a, b"a").unwrap();
    let err = s.trash.put(&a, Reason::Deleted).await.unwrap_err();
    assert_eq!(err.code, ItemCode::NoTrash);
    assert!(a.is_file());
    assert!(s.roots().is_empty());

    // Swapped in after this Hub made the folder: refused all the same.
    fs::remove_file(&root).unwrap();
    s.trash.put(&a, Reason::Deleted).await.unwrap();
    fs::rename(&root, s.tmp.path().join("moved")).unwrap();
    std::os::unix::fs::symlink(&theirs, &root).unwrap();
    let b = s.home().join("b.txt");
    fs::write(&b, b"b").unwrap();
    let err = s.trash.put(&b, Reason::Deleted).await.unwrap_err();
    assert_eq!(err.code, ItemCode::NoTrash);
    assert_eq!(fs::read_dir(&theirs).unwrap().count(), 0);
}

#[test]
fn two_hubs_have_different_tags() {
    let a = hub_tag(Path::new("/home/wc/.alweice-hub"));
    let b = hub_tag(Path::new("/home/wc/.alweice-hub2"));
    assert_eq!(a.len(), 8);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
}

#[tokio::test]
async fn a_file_is_moved_in_and_indexed() {
    let s = setup();
    let item = s.home().join("report.md");
    fs::write(&item, b"the report").unwrap();
    let id = s.trash.put(&item, Reason::Deleted).await.unwrap();
    assert!(fs::symlink_metadata(&item).is_err());
    let moved = s.data().join("trash").join("files").join(&id);
    assert_eq!(fs::read(&moved).unwrap(), b"the report");
    let row = s.row(&id).unwrap();
    assert_eq!(row.original, item.to_string_lossy());
    assert_eq!(row.name, "report.md");
    assert_eq!(row.kind, "file");
    assert_eq!(row.at, START * 1000);
    assert_eq!(row.reason, "deleted");
    assert!(row.size.is_none() || row.size == Some(10));
    let parsed = ulid::Ulid::from_string(&id).unwrap();
    assert_eq!(parsed.timestamp_ms(), (START * 1000) as u64);
}

#[tokio::test]
async fn a_folder_is_moved_in_whole() {
    let s = setup();
    let dir = s.home().join("proj");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("a.txt"), b"a").unwrap();
    fs::write(dir.join("sub").join("b.txt"), b"b").unwrap();
    let id = s.trash.put(&dir, Reason::Deleted).await.unwrap();
    assert!(!dir.exists());
    let moved = s.data().join("trash").join("files").join(&id);
    assert_eq!(fs::read(moved.join("a.txt")).unwrap(), b"a");
    assert_eq!(fs::read(moved.join("sub").join("b.txt")).unwrap(), b"b");
    assert_eq!(s.row(&id).unwrap().kind, "dir");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_to_a_folder_is_moved_itself() {
    let s = setup();
    let target = s.home().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep.txt"), b"keep").unwrap();
    let link = s.home().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let id = s.trash.put(&link, Reason::Deleted).await.unwrap();
    assert!(fs::symlink_metadata(&link).is_err());
    let moved = s.data().join("trash").join("files").join(&id);
    assert!(
        fs::symlink_metadata(&moved)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"keep");
    assert_eq!(s.row(&id).unwrap().kind, "file");
}

#[tokio::test]
async fn no_trash_when_the_folder_cannot_be_made() {
    let s = setup();
    // `other` is on a drive whose root is a file: nothing can be made under it.
    let other = s.tmp.path().join("other");
    fs::create_dir(&other).unwrap();
    let blocker = s.tmp.path().join("blocker");
    fs::write(&blocker, b"").unwrap();
    s.volumes.add(&other, "other-drive");
    struct RootIsAFile(Arc<FakeVolumes>, PathBuf);
    impl Volumes for RootIsAFile {
        fn volume_of(&self, path: &Path) -> io::Result<hub_platform::Volume> {
            let mut v = self.0.volume_of(path)?;
            if v.id == "other-drive" {
                v.root = self.1.clone();
            }
            Ok(v)
        }
    }
    let trash = Trash::new(
        Db::new(store::open(&s.data()).unwrap()),
        s.clock.clone(),
        s.data(),
        Some(s.home()),
        Arc::new(RootIsAFile(s.volumes.clone(), blocker.clone())),
        Arc::new(|_: &str, _: Value| {}),
        Log::new(&s.data()),
    );
    let item = other.join("a.txt");
    fs::write(&item, b"a").unwrap();
    let err = trash.put(&item, Reason::Deleted).await.unwrap_err();
    assert_eq!(err.code, ItemCode::NoTrash);
    assert_eq!(fs::read(&item).unwrap(), b"a");
    assert_eq!(s.rows(), 0);
    assert!(s.roots().is_empty());
}

/// Every path under `dir`, so a test can see that nothing was made.
fn tree(dir: &Path) -> Vec<String> {
    walk_no_follow(dir)
        .map(|e| e.unwrap().rel)
        .collect::<Vec<_>>()
}

#[tokio::test]
async fn a_trash_folder_already_there_can_hold() {
    let s = setup();
    let first = s.home().join("a.txt");
    fs::write(&first, b"a").unwrap();
    s.trash.put(&first, Reason::Deleted).await.unwrap();
    let (roots, files) = (s.roots(), tree(s.tmp.path()));
    assert!(s.trash.can_hold(&s.home().join("b.txt")));
    assert_eq!(s.roots(), roots);
    assert_eq!(tree(s.tmp.path()), files);
}

#[tokio::test]
async fn a_trash_folder_that_could_be_made_can_hold() {
    let s = setup();
    let other = s.tmp.path().join("other");
    fs::create_dir(&other).unwrap();
    s.volumes.add(&other, "other-drive");
    let files = tree(s.tmp.path());
    assert!(s.trash.can_hold(&s.home().join("a.txt")));
    assert!(s.trash.can_hold(&other.join("a.txt")));
    assert!(s.roots().is_empty());
    assert_eq!(tree(s.tmp.path()), files);
    assert!(!s.data().join("trash").exists());
}

#[tokio::test]
async fn a_drive_root_or_a_missing_drive_cannot_hold() {
    let s = setup();
    let drive_root = s.tmp.path().ancestors().last().unwrap();
    assert!(!s.trash.can_hold(drive_root));
    let other = s.tmp.path().join("other");
    s.volumes.add(&other, "other-drive");
    assert!(!s.trash.can_hold(&other.join("a.txt")));
    // Something that is not a folder at the trash folder's name.
    let blocked = s.tmp.path().join("blocked");
    fs::create_dir(&blocked).unwrap();
    s.volumes.add(&blocked, "blocked-drive");
    fs::write(
        blocked.join(format!(".alweice-trash-{}", hub_tag(&s.data()))),
        b"",
    )
    .unwrap();
    assert!(!s.trash.can_hold(&blocked.join("a.txt")));
    assert!(s.roots().is_empty());
    assert!(!other.exists());
}

/// `<home>/data` with `a/x.txt`, `a/y.txt` and `b/z.txt`.
fn data_tree(s: &Setup) -> PathBuf {
    let top = s.home().join("data");
    fs::create_dir_all(top.join("a")).unwrap();
    fs::create_dir_all(top.join("b")).unwrap();
    for (rel, text) in [("a/x.txt", "x"), ("a/y.txt", "yy"), ("b/z.txt", "zzz")] {
        fs::write(top.join(rel), text).unwrap();
    }
    top
}

#[tokio::test]
async fn parts_go_into_one_item_named_as_the_top() {
    let s = setup();
    let top = data_tree(&s);
    let id = s.trash.put_part(&top, "a/x.txt", None).await.unwrap();
    let row = s.row(&id).unwrap();
    assert_eq!(
        (row.original, row.name, row.kind, row.reason, row.size),
        (
            top.to_string_lossy().into_owned(),
            "data".to_string(),
            "dir".to_string(),
            "deleted".to_string(),
            None
        )
    );
    let item = s.data().join("trash").join("files").join(&id);
    assert_eq!(fs::read(item.join("a/x.txt")).unwrap(), b"x");
    assert!(!top.join("a/x.txt").exists());
    assert_eq!(s.roots().len(), 1);

    for rel in ["a/y.txt", "b/z.txt"] {
        let again = s.trash.put_part(&top, rel, Some(&id)).await.unwrap();
        assert_eq!(again, id);
    }
    assert_eq!(s.rows(), 1);
    assert_eq!(fs::read(item.join("b/z.txt")).unwrap(), b"zzz");
    assert!(top.join("a").is_dir() && top.join("b").is_dir());
    eventually(|| s.events() > 0).await;
}

#[tokio::test]
async fn a_part_for_an_item_no_longer_there_makes_a_new_one() {
    let s = setup();
    let top = data_tree(&s);
    let first = s.trash.put_part(&top, "a/x.txt", None).await.unwrap();
    s.conn()
        .execute("DELETE FROM trash_items WHERE id = ?1", [&first])
        .unwrap();
    let second = s
        .trash
        .put_part(&top, "a/y.txt", Some(&first))
        .await
        .unwrap();
    assert_ne!(second, first);
    let missing = "01JF0000000000000000000000";
    let third = s
        .trash
        .put_part(&top, "b/z.txt", Some(missing))
        .await
        .unwrap();
    assert_ne!(third, second);
    assert_eq!(s.rows(), 2);
}

#[tokio::test]
async fn a_part_whose_name_is_taken_in_the_item_stays() {
    let s = setup();
    let top = data_tree(&s);
    let id = s.trash.put_part(&top, "a/x.txt", None).await.unwrap();
    fs::write(top.join("a/x.txt"), b"new").unwrap();
    let err = s
        .trash
        .put_part(&top, "a/x.txt", Some(&id))
        .await
        .unwrap_err();
    assert_eq!(err.code, ItemCode::Failed);
    assert_eq!(
        err.message,
        "An item with this name is already in the trash item."
    );
    assert_eq!(fs::read(top.join("a/x.txt")).unwrap(), b"new");
    assert_eq!(s.rows(), 1);
}

#[tokio::test]
async fn a_part_that_fails_leaves_no_new_item() {
    let s = setup();
    let top = data_tree(&s);
    let err = s
        .trash
        .put_part(&top, "a/gone.txt", None)
        .await
        .unwrap_err();
    assert_eq!(err.code, ItemCode::ItemGone);
    assert_eq!(s.rows(), 0);
    let files = s.data().join("trash").join("files");
    assert_eq!(fs::read_dir(files).unwrap().count(), 0);
}

#[tokio::test]
async fn a_part_with_no_trash_stays() {
    let s = setup();
    let other = s.tmp.path().join("other");
    fs::create_dir_all(other.join("data")).unwrap();
    fs::write(other.join("data/x.txt"), b"x").unwrap();
    let blocker = s.tmp.path().join("blocker");
    fs::write(&blocker, b"").unwrap();
    s.volumes.add(&other, "other-drive");
    struct RootIsAFile(Arc<FakeVolumes>, PathBuf);
    impl Volumes for RootIsAFile {
        fn volume_of(&self, path: &Path) -> io::Result<hub_platform::Volume> {
            let mut v = self.0.volume_of(path)?;
            if v.id == "other-drive" {
                v.root = self.1.clone();
            }
            Ok(v)
        }
    }
    let trash = Trash::new(
        Db::new(store::open(&s.data()).unwrap()),
        s.clock.clone(),
        s.data(),
        Some(s.home()),
        Arc::new(RootIsAFile(s.volumes.clone(), blocker)),
        Arc::new(|_: &str, _: Value| {}),
        Log::new(&s.data()),
    );
    let err = trash
        .put_part(&other.join("data"), "x.txt", None)
        .await
        .unwrap_err();
    assert_eq!(err.code, ItemCode::NoTrash);
    assert_eq!(fs::read(other.join("data/x.txt")).unwrap(), b"x");
    assert_eq!(s.rows(), 0);
}

#[tokio::test]
async fn an_item_already_gone_is_item_gone() {
    let s = setup();
    let item = s.home().join("gone.txt");
    let err = s.trash.put(&item, Reason::Deleted).await.unwrap_err();
    assert_eq!(err.code, ItemCode::ItemGone);
    assert_eq!(s.rows(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_move_takes_the_row_back() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup();
    let first = s.home().join("first.txt");
    fs::write(&first, b"1").unwrap();
    s.trash.put(&first, Reason::Deleted).await.unwrap();
    let files = s.data().join("trash").join("files");
    fs::set_permissions(&files, fs::Permissions::from_mode(0o555)).unwrap();
    let item = s.home().join("second.txt");
    fs::write(&item, b"2").unwrap();
    let err = s.trash.put(&item, Reason::Deleted).await;
    fs::set_permissions(&files, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(err.unwrap_err().code, ItemCode::PermissionDenied);
    assert_eq!(fs::read(&item).unwrap(), b"2");
    assert_eq!(s.rows(), 1);
}

#[tokio::test]
async fn protected_items_are_path_locked() {
    let s = setup();
    let inside_data = s.data().join("notes.txt");
    fs::write(&inside_data, b"n").unwrap();
    let err = s
        .trash
        .put(&inside_data, Reason::Deleted)
        .await
        .unwrap_err();
    assert_eq!(err.code, ItemCode::PathLocked);
    assert!(inside_data.is_file());

    let item = s.home().join("a.txt");
    fs::write(&item, b"a").unwrap();
    let id = s.trash.put(&item, Reason::Deleted).await.unwrap();
    // The data folder's trash is in the data folder; a home drive trash is a trash root.
    s.volumes.add(&s.data(), "data-drive");
    let other = s.home().join("b.txt");
    fs::write(&other, b"b").unwrap();
    let other_id = s.trash.put(&other, Reason::Deleted).await.unwrap();
    let in_trash = s
        .home()
        .join(format!(".alweice-trash-{}", hub_tag(&s.data())))
        .join("files")
        .join(&other_id);
    let err = s.trash.put(&in_trash, Reason::Deleted).await.unwrap_err();
    assert_eq!(err.code, ItemCode::PathLocked);
    assert!(in_trash.is_file());
    let in_data_trash = s.data().join("trash").join("files").join(&id);
    let err = s
        .trash
        .put(&in_data_trash, Reason::Deleted)
        .await
        .unwrap_err();
    assert_eq!(err.code, ItemCode::PathLocked);
    assert_eq!(s.rows(), 2);
}

#[tokio::test]
async fn replacing_puts_the_old_item_in_as_replaced() {
    let s = setup();
    let item = s.home().join("old.txt");
    fs::write(&item, b"old").unwrap();
    let replacer: &dyn Replacer = &*s.trash;
    replacer.replace_out(&item).await.unwrap();
    assert!(!item.exists());
    let conn = s.conn();
    let (id, reason): (String, String) = conn
        .query_row("SELECT id, reason FROM trash_items", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(reason, "replaced");
    assert!(s.data().join("trash").join("files").join(id).is_file());
}

#[tokio::test]
async fn the_size_is_counted_in_the_background() {
    let s = setup();
    let dir = s.home().join("three");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("a"), vec![0u8; 1000]).unwrap();
    fs::write(dir.join("b"), vec![0u8; 500]).unwrap();
    fs::write(dir.join("sub").join("c"), vec![0u8; 1500]).unwrap();
    let id = s.trash.put(&dir, Reason::Deleted).await.unwrap();
    eventually(|| s.row(&id).unwrap().size == Some(3000)).await;
    // One event for the put, and one a second later for the size.
    eventually(|| s.events() >= 2).await;
    let published = s.published.lock().unwrap().clone();
    assert!(
        published
            .iter()
            .all(|(kind, data)| kind == "files.trash" && *data == serde_json::json!({}))
    );
    assert_eq!(published.len(), 2, "{published:?}");
}

#[tokio::test(start_paused = true)]
async fn events_are_sent_at_most_once_a_second() {
    let published: Published = Arc::default();
    let seen = published.clone();
    let events = TrashEvents::start(Arc::new(move |kind: &str, data: Value| {
        seen.lock().unwrap().push((kind.to_string(), data));
    }));
    let count = || published.lock().unwrap().len();
    for _ in 0..5 {
        events.changed();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(count(), 1);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(count(), 2);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(count(), 2);
    let published = published.lock().unwrap();
    for (kind, data) in published.iter() {
        assert_eq!(kind, "files.trash");
        assert_eq!(*data, serde_json::json!({}));
    }
}

mod merge_move {
    use std::collections::HashMap;
    use std::ops::ControlFlow;

    use super::*;
    use crate::files::manage::conflicts::Answer;
    use crate::files::trash::merge::{MergeStep, merge_move};

    /// Moves what it replaces to `aside/<n>` and remembers each path.
    struct Aside {
        dir: PathBuf,
        seen: Mutex<Vec<PathBuf>>,
    }

    #[async_trait::async_trait]
    impl Replacer for Aside {
        async fn replace_out(&self, path: &Path) -> Result<(), ItemError> {
            let mut seen = self.seen.lock().unwrap();
            let to = self.dir.join(seen.len().to_string());
            fs::rename(path, to).map_err(|e| ItemError::from_io(&e))?;
            seen.push(path.to_path_buf());
            Ok(())
        }
    }

    struct Rig {
        _tmp: tempfile::TempDir,
        src: PathBuf,
        dest: PathBuf,
        aside: Aside,
    }

    fn rig(src_files: &[(&str, &str)], dest_files: &[(&str, &str)]) -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dest, aside) = (
            tmp.path().join("src"),
            tmp.path().join("dest"),
            tmp.path().join("aside"),
        );
        fs::create_dir(&aside).unwrap();
        for (root, files) in [(&src, src_files), (&dest, dest_files)] {
            for (rel, text) in files {
                let p = root.join(rel);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, text).unwrap();
            }
        }
        Rig {
            _tmp: tmp,
            src,
            dest,
            aside: Aside {
                dir: aside,
                seen: Mutex::new(Vec::new()),
            },
        }
    }

    fn answers(list: &[(&str, Answer)]) -> HashMap<String, Answer> {
        list.iter().map(|(k, a)| (k.to_string(), *a)).collect()
    }

    async fn run(
        r: &Rig,
        answers: &HashMap<String, Answer>,
        steps: &mut Vec<MergeStep>,
        stop_after: usize,
    ) -> crate::files::trash::merge::MergeSummary {
        let mut on_item = |step: &MergeStep| {
            steps.push(step.clone());
            if steps.len() >= stop_after {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        merge_move(&r.src, &r.dest, answers, &r.aside, &mut on_item).await
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[tokio::test]
    async fn a_free_place_takes_the_whole_item_at_once() {
        let r = rig(&[("a.txt", "aa"), ("sub/b.txt", "bbb")], &[]);
        let mut steps = Vec::new();
        let s = run(&r, &HashMap::new(), &mut steps, usize::MAX).await;
        assert!(s.moved_all);
        assert_eq!(s.top_dest, Some(r.dest.clone()));
        assert!(s.errors.is_empty());
        assert_eq!(
            steps,
            vec![MergeStep {
                rel: String::new(),
                files: 2,
                bytes: 5
            }]
        );
        assert_eq!(read(&r.dest.join("sub").join("b.txt")), "bbb");
    }

    #[tokio::test]
    async fn folders_merge_and_the_emptied_source_goes() {
        let r = rig(
            &[("a.txt", "a"), ("sub/b.txt", "b")],
            &[("c.txt", "c"), ("sub/d.txt", "d")],
        );
        let mut steps = Vec::new();
        let s = run(&r, &HashMap::new(), &mut steps, usize::MAX).await;
        assert!(s.moved_all, "{s:?}");
        assert!(s.errors.is_empty());
        assert_eq!(s.top_dest, Some(r.dest.clone()));
        assert!(!r.src.exists());
        for (rel, text) in [
            ("a.txt", "a"),
            ("c.txt", "c"),
            ("sub/b.txt", "b"),
            ("sub/d.txt", "d"),
        ] {
            assert_eq!(read(&r.dest.join(rel)), text);
        }
        let rels: Vec<&str> = steps.iter().map(|s| s.rel.as_str()).collect();
        assert_eq!(rels, ["a.txt", "sub/b.txt"]);
    }

    #[tokio::test]
    async fn a_skipped_branch_stays_in_the_source() {
        let r = rig(&[("x.txt", "new"), ("y.txt", "y")], &[("x.txt", "old")]);
        let mut steps = Vec::new();
        let s = run(
            &r,
            &answers(&[("x.txt", Answer::Skip)]),
            &mut steps,
            usize::MAX,
        )
        .await;
        assert!(!s.moved_all);
        assert!(s.errors.is_empty());
        assert_eq!(read(&r.src.join("x.txt")), "new");
        assert_eq!(read(&r.dest.join("x.txt")), "old");
        assert_eq!(read(&r.dest.join("y.txt")), "y");
    }

    #[tokio::test]
    async fn replace_moves_the_old_one_away_first() {
        let r = rig(&[("x.txt", "new")], &[("x.txt", "old")]);
        let mut steps = Vec::new();
        let s = run(
            &r,
            &answers(&[("x.txt", Answer::Replace)]),
            &mut steps,
            usize::MAX,
        )
        .await;
        assert!(s.moved_all);
        assert_eq!(*r.aside.seen.lock().unwrap(), vec![r.dest.join("x.txt")]);
        assert_eq!(read(&r.dest.join("x.txt")), "new");
        assert_eq!(read(&r.aside.dir.join("0")), "old");
    }

    #[tokio::test]
    async fn keep_gives_the_next_free_name() {
        let r = rig(&[("x.txt", "new")], &[("x.txt", "old")]);
        let mut steps = Vec::new();
        let s = run(
            &r,
            &answers(&[("x.txt", Answer::Keep)]),
            &mut steps,
            usize::MAX,
        )
        .await;
        assert!(s.moved_all);
        assert_eq!(read(&r.dest.join("x.txt")), "old");
        assert_eq!(read(&r.dest.join("x (1).txt")), "new");
        assert_eq!(steps[0].rel, "x.txt");
    }

    #[tokio::test]
    async fn keep_at_the_top_names_the_top() {
        let r = rig(&[("in.txt", "new")], &[("in.txt", "old")]);
        let mut steps = Vec::new();
        let s = run(&r, &answers(&[("", Answer::Keep)]), &mut steps, usize::MAX).await;
        let kept = r.dest.with_file_name("dest (1)");
        assert_eq!(s.top_dest, Some(kept.clone()));
        assert_eq!(read(&kept.join("in.txt")), "new");
    }

    #[tokio::test]
    async fn a_name_taken_unasked_is_skipped_as_a_new_conflict() {
        let r = rig(&[("x.txt", "new"), ("y.txt", "y")], &[("x.txt", "old")]);
        let mut steps = Vec::new();
        let s = run(&r, &HashMap::new(), &mut steps, usize::MAX).await;
        assert!(!s.moved_all);
        assert_eq!(s.errors.len(), 1);
        assert_eq!(s.errors[0].0, "x.txt");
        assert_eq!(s.errors[0].1.code, ItemCode::SkippedNewConflict);
        assert_eq!(read(&r.src.join("x.txt")), "new");
        assert_eq!(read(&r.dest.join("x.txt")), "old");
        assert_eq!(read(&r.dest.join("y.txt")), "y");
    }

    #[tokio::test]
    async fn break_stops_after_the_item_it_heard_of() {
        let r = rig(&[("a", "1"), ("b", "2"), ("c", "3")], &[("other", "o")]);
        let mut steps = Vec::new();
        let s = run(&r, &HashMap::new(), &mut steps, 1).await;
        assert_eq!(steps.len(), 1);
        assert!(!s.moved_all);
        assert!(r.dest.join("a").is_file());
        assert!(r.src.join("b").is_file());
        assert!(r.src.join("c").is_file());
    }
}

mod cleanup {
    use super::*;
    use crate::files::trash::cleanup::{cleanup_once, start_cleanup};

    /// An id at `secs` (unix seconds) of the test clock.
    fn id_at(secs: i64) -> String {
        new_id(secs)
    }

    /// Makes `<data>/trash` a trash folder of this Hub with nothing in its index.
    fn data_trash(s: &Setup) -> PathBuf {
        let files = s.data().join("trash").join("files");
        fs::create_dir_all(&files).unwrap();
        s.conn()
            .execute(
                "INSERT OR IGNORE INTO trash_roots (root) VALUES (?1)",
                [s.data().join("trash").to_string_lossy()],
            )
            .unwrap();
        files
    }

    fn insert_row(s: &Setup, id: &str, at_secs: i64) {
        s.conn()
            .execute(
                "INSERT INTO trash_items (id, root, original, name, kind, size, at, reason)
                 VALUES (?1, ?2, '/x', 'x', 'file', 1, ?3, 'deleted')",
                rusqlite::params![id, s.data().join("trash").to_string_lossy(), at_secs * 1000],
            )
            .unwrap();
    }

    #[tokio::test]
    async fn orphans_go_by_the_time_in_their_id() {
        let s = setup();
        let files = data_trash(&s);
        let now = s.clock.now();
        let old_orphan = id_at(now - 2 * 3600);
        let new_orphan = id_at(now - 10 * 60);
        let indexed = id_at(now - 10 * 86_400);
        insert_row(&s, &indexed, now - 10 * 86_400);
        for name in [&old_orphan, &new_orphan, &indexed] {
            fs::write(files.join(name), b"x").unwrap();
        }
        fs::create_dir(files.join("notes.txt")).unwrap();
        fs::write(files.join(".x.alweice-part-1"), b"x").unwrap();
        // Another Hub's trash folder, not in this Hub's list.
        let theirs = s.home().join(".alweice-trash-00000000").join("files");
        fs::create_dir_all(&theirs).unwrap();
        fs::write(theirs.join(&old_orphan), b"x").unwrap();

        cleanup_once(&s.trash).await.unwrap();
        assert!(!files.join(&old_orphan).exists());
        assert!(files.join(&new_orphan).exists());
        assert!(files.join(&indexed).exists());
        assert!(files.join("notes.txt").exists());
        assert!(files.join(".x.alweice-part-1").exists());
        assert!(theirs.join(&old_orphan).exists());
        assert!(s.row(&indexed).is_some());
    }

    #[tokio::test]
    async fn a_write_elsewhere_is_waited_for() {
        let s = setup();
        let now = s.clock.now();
        let expired = id_at(now - 30 * 86_400 - 1);
        insert_row(&s, &expired, now - 30 * 86_400 - 1);
        let writer = store::write_elsewhere(&s.data());
        let cleaned = cleanup_once(&s.trash).await;
        writer.join().unwrap();
        cleaned.unwrap();
        assert!(s.row(&expired).is_none());
    }

    #[tokio::test]
    async fn expired_items_go_with_their_rows() {
        let s = setup();
        let files = data_trash(&s);
        let now = s.clock.now();
        let expired = id_at(now - 30 * 86_400 - 1);
        let kept = id_at(now - 30 * 86_400);
        insert_row(&s, &expired, now - 30 * 86_400 - 1);
        insert_row(&s, &kept, now - 30 * 86_400);
        fs::create_dir_all(files.join(&expired).join("in")).unwrap();
        fs::write(files.join(&kept), b"x").unwrap();
        cleanup_once(&s.trash).await.unwrap();
        assert!(s.row(&expired).is_none());
        assert!(!files.join(&expired).exists());
        assert!(s.row(&kept).is_some());
        assert!(files.join(&kept).exists());
        eventually(|| s.events() == 1).await;
    }

    #[tokio::test]
    async fn an_item_just_put_in_is_not_an_orphan() {
        let s = setup();
        let item = s.home().join("ancient.txt");
        fs::write(&item, b"x").unwrap();
        let year_ago = std::time::SystemTime::now() - Duration::from_secs(365 * 86_400);
        fs::File::options()
            .write(true)
            .open(&item)
            .unwrap()
            .set_modified(year_ago)
            .unwrap();
        let id = s.trash.put(&item, Reason::Deleted).await.unwrap();
        let moved = s.data().join("trash").join("files").join(&id);
        // The row is lost, as when the database is made again.
        s.conn()
            .execute("DELETE FROM trash_items WHERE id = ?1", [&id])
            .unwrap();
        cleanup_once(&s.trash).await.unwrap();
        assert!(moved.exists());
        s.clock.advance(3601);
        cleanup_once(&s.trash).await.unwrap();
        assert!(!moved.exists());
    }

    /// Lets the cleanup task run until `check` holds, without moving the paused Tokio clock.
    async fn settle(mut check: impl FnMut() -> bool) -> bool {
        for _ in 0..200 {
            if check() {
                return true;
            }
            tokio::task::yield_now().await;
            std::thread::sleep(Duration::from_millis(5));
        }
        check()
    }

    #[tokio::test(start_paused = true)]
    async fn the_cleanup_runs_every_6_hours() {
        let s = setup();
        data_trash(&s);
        start_cleanup(Arc::downgrade(&s.trash));
        let now = s.clock.now();
        let first = id_at(now - 31 * 86_400);
        insert_row(&s, &first, now - 31 * 86_400);
        tokio::time::advance(Duration::from_secs(6 * 3600 - 1)).await;
        assert!(!settle(|| s.row(&first).is_none()).await);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(settle(|| s.row(&first).is_none()).await);

        let second = id_at(now - 31 * 86_400);
        insert_row(&s, &second, now - 31 * 86_400);
        tokio::time::advance(Duration::from_secs(6 * 3600 - 1)).await;
        assert!(!settle(|| s.row(&second).is_none()).await);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(settle(|| s.row(&second).is_none()).await);
    }
}
