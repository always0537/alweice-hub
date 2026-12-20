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
