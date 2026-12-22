use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncRead;

use super::*;
use crate::clock::ManualClock;
use crate::files::manage::place::{EntryKind, walk_no_follow};
use crate::files::trash::Volumes;
use crate::log::Log;
use crate::server::Db;
use crate::store;

const START: i64 = 1_800_000_000;

/// Drives by folder: a path is on drive `other` when it is under a folder given to
/// [`FakeVolumes::other`], and on `main` otherwise.
struct FakeVolumes {
    main: PathBuf,
    others: Mutex<Vec<PathBuf>>,
}

impl FakeVolumes {
    fn other(&self, root: &Path) {
        self.others.lock().unwrap().push(root.to_path_buf());
    }
}

impl Volumes for FakeVolumes {
    fn volume_of(&self, path: &Path) -> io::Result<hub_platform::Volume> {
        let others = self.others.lock().unwrap();
        Ok(match others.iter().find(|root| path.starts_with(root)) {
            Some(root) => hub_platform::Volume {
                id: "other".into(),
                root: root.clone(),
            },
            None => hub_platform::Volume {
                id: "main".into(),
                root: self.main.clone(),
            },
        })
    }
}

/// What the test opener does on one open, by its number (from 1).
#[derive(Clone, Copy)]
enum Opening {
    Fail(io::ErrorKind),
    /// Gives the first bytes of the file, then never more.
    Stall,
    /// Waits this long first.
    Wait(Duration),
}

#[derive(Default)]
struct TestOpener {
    opened: Mutex<Vec<PathBuf>>,
    plan: Mutex<HashMap<usize, Opening>>,
    /// For each open, whether the file opened before it was still there.
    earlier_left: Mutex<Vec<bool>>,
    stalled: AtomicBool,
}

impl TestOpener {
    fn opens(&self) -> usize {
        self.opened.lock().unwrap().len()
    }
}

/// Gives `data` once, then waits for ever.
struct Stall {
    data: Option<Vec<u8>>,
    reached: Arc<TestOpener>,
}

impl AsyncRead for Stall {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match self.data.take() {
            Some(data) => {
                buf.put_slice(&data);
                std::task::Poll::Ready(Ok(()))
            }
            None => {
                self.reached.stalled.store(true, Ordering::SeqCst);
                std::task::Poll::Pending
            }
        }
    }
}

struct Opens(Arc<TestOpener>);

#[async_trait::async_trait]
impl Opener for Opens {
    async fn open(&self, path: &Path) -> io::Result<Box<dyn AsyncRead + Unpin + Send>> {
        let n = {
            let mut opened = self.0.opened.lock().unwrap();
            if let Some(last) = opened.last() {
                self.0
                    .earlier_left
                    .lock()
                    .unwrap()
                    .push(fs::symlink_metadata(last).is_ok());
            }
            opened.push(path.to_path_buf());
            opened.len()
        };
        let plan = self.0.plan.lock().unwrap().get(&n).copied();
        match plan {
            Some(Opening::Fail(kind)) => Err(io::Error::from(kind)),
            Some(Opening::Stall) => {
                let mut data = fs::read(path)?;
                data.truncate(4);
                Ok(Box::new(Stall {
                    data: Some(data),
                    reached: self.0.clone(),
                }))
            }
            Some(Opening::Wait(d)) => {
                tokio::time::sleep(d).await;
                FileOpener.open(path).await
            }
            None => FileOpener.open(path).await,
        }
    }
}

type Published = Arc<Mutex<Vec<(tokio::time::Instant, Value)>>>;

struct Setup {
    tmp: tempfile::TempDir,
    volumes: Arc<FakeVolumes>,
    opener: Arc<TestOpener>,
    published: Published,
    jobs: Arc<Jobs>,
    /// The folders made root, as they were when a job told that it ended.
    roots_at_end: Arc<Mutex<Vec<String>>>,
}

fn setup() -> Setup {
    setup_with(|_| {})
}

/// `before` may set the hook that runs after the check.
fn setup_with(before: impl FnOnce(&mut Jobs)) -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let (data, home) = (tmp.path().join("data"), tmp.path().join("home"));
    fs::create_dir_all(&data).unwrap();
    fs::create_dir_all(&home).unwrap();
    let clock = Arc::new(ManualClock::new(START));
    let volumes = Arc::new(FakeVolumes {
        main: tmp.path().to_path_buf(),
        others: Mutex::new(Vec::new()),
    });
    let published: Published = Arc::default();
    let seen = published.clone();
    let roots_at_end: Arc<Mutex<Vec<String>>> = Arc::default();
    let (at_end, db_dir) = (roots_at_end.clone(), data.clone());
    let publish: Publish = Arc::new(move |kind: &str, data: Value| {
        if kind == JOB_EVENT {
            if ["done", "cancelled"].contains(&data["job"]["state"].as_str().unwrap()) {
                *at_end.lock().unwrap() = roots_in(&db_dir);
            }
            seen.lock()
                .unwrap()
                .push((tokio::time::Instant::now(), data["job"].clone()));
        }
    });
    let db = Db::new(store::open(&data).unwrap());
    let trash = Trash::new(
        db.clone(),
        clock.clone(),
        data.clone(),
        Some(home.clone()),
        volumes.clone(),
        publish.clone(),
        Log::new(&data),
    );
    let protected = Protected::new(hub_platform::host_os(), &data, Some(&home), &[]);
    let protected: MakeProtected = Arc::new(move || {
        let p = protected.clone();
        Box::pin(async move { Ok(p) })
    });
    let opener = Arc::new(TestOpener::default());
    let mut jobs = Jobs::build(
        trash,
        protected,
        volumes.clone(),
        publish,
        clock,
        roots::Deps {
            db,
            home: Some(home),
            log: Log::new(&data),
        },
        Arc::new(Opens(opener.clone())),
    );
    before(&mut jobs);
    Setup {
        tmp,
        volumes,
        opener,
        published,
        jobs: Arc::new(jobs),
        roots_at_end,
    }
}

/// The folders made root in the database of `data`, the most recent first.
fn roots_in(data: &Path) -> Vec<String> {
    let conn = store::open(data).unwrap();
    let mut stmt = conn
        .prepare("SELECT path FROM file_roots ORDER BY used DESC")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

impl Setup {
    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.tmp.path().to_path_buf(), |p, part| p.join(part))
    }

    fn data(&self) -> PathBuf {
        self.path("data")
    }

    /// Writes `text` at `rel`, making the folders above it.
    fn write(&self, rel: &str, text: &[u8]) {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn mkdir(&self, rel: &str) {
        fs::create_dir_all(self.path(rel)).unwrap();
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        fs::read(self.path(rel)).unwrap()
    }

    fn exists(&self, rel: &str) -> bool {
        fs::symlink_metadata(self.path(rel)).is_ok()
    }

    fn start(&self, op: Op, sources: &[&str], dest: &str) -> Job {
        self.jobs.start(
            op,
            sources.iter().map(|s| self.path(s)).collect(),
            self.path(dest),
            false,
        )
    }

    /// The states the job's events went through, each once in a row.
    fn states(&self, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, job) in self.published.lock().unwrap().iter() {
            if job["id"] == id {
                let state = job["state"].as_str().unwrap().to_string();
                if out.last() != Some(&state) {
                    out.push(state);
                }
            }
        }
        out
    }

    fn replaced_rows(&self) -> i64 {
        store::open(&self.data())
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM trash_items WHERE reason = 'replaced'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }
}

/// Waits up to ten seconds for the job to be in a state `want` takes.
async fn wait_for(s: &Setup, id: &str, want: impl Fn(JobState) -> bool) -> Job {
    for _ in 0..1000 {
        let job = s.jobs.get(id).unwrap();
        if want(job.state) {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("job {id} is still {:?}", s.jobs.get(id).unwrap().state);
}

async fn finished(s: &Setup, id: &str) -> Job {
    wait_for(s, id, JobState::finished).await
}

fn codes(job: &Job) -> Vec<(String, &'static str)> {
    job.results
        .iter()
        .map(|(rel, e)| (rel.clone(), e.code_str()))
        .collect()
}

/// Every item under `root` by its path under it: a folder's content is `None`.
fn tree(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    walk_no_follow(root)
        .map(Result::unwrap)
        .filter(|e| !e.rel.is_empty())
        .map(|e| {
            let content = (e.kind != EntryKind::Dir).then(|| fs::read(&e.path).unwrap());
            (e.rel, content)
        })
        .collect()
}

fn part_files(root: &Path) -> Vec<String> {
    walk_no_follow(root)
        .map(Result::unwrap)
        .filter(|e| e.rel.contains(".alweice-part-"))
        .map(|e| e.rel)
        .collect()
}

/// `src/a/` (a folder in a folder, an empty folder, a binary file, a hidden file) and
/// `src/b.md`; an empty `dest/`.
fn sample(s: &Setup) -> (u64, u64) {
    let binary: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
    s.write("src/a/sub/deep.txt", b"deep");
    s.mkdir("src/a/empty");
    s.write("src/a/bin.dat", &binary);
    s.write("src/a/.hidden", b"h");
    s.write("src/b.md", b"# b");
    s.mkdir("dest");
    (4, (4 + binary.len() + 1 + 3) as u64)
}

#[tokio::test]
async fn copies_without_conflicts() {
    let s = setup();
    let (files, bytes) = sample(&s);
    let job = s.start(Op::Copy, &["src/a", "src/b.md"], "dest");
    assert_eq!(job.state, JobState::Checking);
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Done);
    assert_eq!(s.states(&job.id), ["checking", "running", "done"]);
    assert_eq!(tree(&s.path("dest/a")), tree(&s.path("src/a")));
    assert_eq!(s.read("dest/b.md"), b"# b");
    assert!(s.exists("src/a/bin.dat") && s.exists("src/b.md"));
    assert_eq!((job.total, job.total_bytes), (files, bytes));
    assert_eq!((job.done, job.bytes), (files, bytes));
    assert_eq!(job.ok, files);
    assert_eq!(job.to_json()["ok"], files);
    assert!(job.results.is_empty());
    assert!(job.current.is_none());
    assert!(part_files(&s.path("dest")).is_empty());
}

#[tokio::test]
async fn a_move_on_one_drive_renames() {
    let s = setup();
    let (files, _) = sample(&s);
    let expected = tree(&s.path("src/a"));
    let job = s.start(Op::Move, &["src/a", "src/b.md"], "dest");
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Done);
    assert_eq!(s.opener.opens(), 0);
    assert!(!s.exists("src/a") && !s.exists("src/b.md"));
    assert_eq!(tree(&s.path("dest/a")), expected);
    assert_eq!(s.read("dest/b.md"), b"# b");
    assert_eq!((job.done, job.bytes), (files, job.total_bytes));
    assert_eq!(job.ok, files);
}

#[tokio::test]
async fn a_move_to_another_drive_copies_then_deletes() {
    let s = setup();
    let (files, bytes) = sample(&s);
    s.volumes.other(&s.path("dest"));
    let expected = tree(&s.path("src/a"));
    let job = s.start(Op::Move, &["src/a", "src/b.md"], "dest");
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Done);
    assert_eq!(s.opener.opens(), 4);
    assert_eq!(
        *s.opener.earlier_left.lock().unwrap(),
        [false, false, false]
    );
    assert!(!s.exists("src/a") && !s.exists("src/b.md"));
    assert_eq!(tree(&s.path("dest/a")), expected);
    assert_eq!(s.read("dest/b.md"), b"# b");
    assert_eq!((job.done, job.bytes), (files, bytes));
    assert_eq!(job.ok, files);
    assert!(job.results.is_empty());
}

#[tokio::test]
async fn a_full_disk_fails_one_file_and_the_rest_go_on() {
    let s = setup();
    for name in ["f1", "f2", "f3"] {
        s.write(&format!("src/{name}"), name.as_bytes());
    }
    s.mkdir("dest");
    s.volumes.other(&s.path("dest"));
    s.opener
        .plan
        .lock()
        .unwrap()
        .insert(2, Opening::Fail(io::ErrorKind::StorageFull));
    let job = s.start(Op::Move, &["src/f1", "src/f2", "src/f3"], "dest");
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Done);
    assert_eq!(codes(&job), [("f2".to_string(), "DISK_FULL")]);
    assert_eq!(job.ok, 2);
    assert_eq!(s.read("dest/f1"), b"f1");
    assert!(!s.exists("src/f1"));
    assert!(s.exists("src/f2") && !s.exists("dest/f2"));
    assert_eq!(s.read("dest/f3"), b"f3");
    assert!(!s.exists("src/f3"));
}

/// `dest/a/` with `x.txt` and `keep.txt`, `dest/b.md`; `src/a/` with `x.txt` and `new.txt`,
/// `src/b.md`.
fn clashing(s: &Setup) {
    s.write("dest/a/x.txt", b"old x");
    s.write("dest/a/keep.txt", b"keep");
    s.write("dest/b.md", b"old b");
    s.write("src/a/x.txt", b"new x");
    s.write("src/a/new.txt", b"new");
    s.write("src/b.md", b"new b");
}

fn answers(pairs: &[(&str, Answer)]) -> HashMap<String, Answer> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

#[tokio::test]
async fn asks_then_merges_replaces_and_keeps_both() {
    let s = setup();
    clashing(&s);
    let job = s.start(Op::Copy, &["src/a", "src/b.md"], "dest");
    let job = wait_for(&s, &job.id, |st| st == JobState::Asking).await;
    let rels: Vec<&str> = job.conflicts.iter().map(|c| c.rel.as_str()).collect();
    assert_eq!(rels, ["a/x.txt", "b.md"]);
    let answered = s
        .jobs
        .answer(
            &job.id,
            answers(&[("a/x.txt", Answer::Replace), ("b.md", Answer::Keep)]),
        )
        .unwrap();
    assert_eq!(answered.state, JobState::Running);
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Done);
    assert!(job.results.is_empty(), "{:?}", job.results);
    assert_eq!(job.ok, 3);
    assert_eq!(s.read("dest/a/x.txt"), b"new x");
    assert_eq!(s.replaced_rows(), 1);
    assert_eq!(s.read("dest/a/new.txt"), b"new");
    assert_eq!(s.read("dest/a/keep.txt"), b"keep");
    assert_eq!(s.read("dest/b (1).md"), b"new b");
    assert_eq!(s.read("dest/b.md"), b"old b");
    assert_eq!(s.states(&job.id), ["checking", "asking", "running", "done"]);
}

#[tokio::test]
async fn a_skip_and_a_missing_answer_leave_both_alone() {
    let s = setup();
    clashing(&s);
    let job = s.start(Op::Copy, &["src/a", "src/b.md"], "dest");
    wait_for(&s, &job.id, |st| st == JobState::Asking).await;
    s.jobs
        .answer(&job.id, answers(&[("a/x.txt", Answer::Skip)]))
        .unwrap();
    let job = finished(&s, &job.id).await;
    assert!(job.results.is_empty());
    assert_eq!(s.read("dest/a/x.txt"), b"old x");
    assert_eq!(s.read("dest/b.md"), b"old b");
    assert!(!s.exists("dest/b (1).md"));
    assert_eq!(s.read("dest/a/new.txt"), b"new");
    assert_eq!(s.replaced_rows(), 0);
    // Progress counts the skipped items; `ok` only the one put at the destination.
    assert_eq!((job.done, job.ok), (3, 1));
}

#[tokio::test]
async fn a_folder_meeting_a_file_is_one_conflict() {
    for answer in [Answer::Replace, Answer::Keep] {
        let s = setup();
        s.write("dest/a", b"a file");
        s.write("src/a/in.txt", b"in");
        s.write("src/a/more/deep.txt", b"deep");
        let job = s.start(Op::Copy, &["src/a"], "dest");
        let job = wait_for(&s, &job.id, |st| st == JobState::Asking).await;
        assert_eq!(
            job.to_json()["conflicts"],
            serde_json::json!([{"rel": "a", "existing": "file", "incoming": "dir"}])
        );
        s.jobs.answer(&job.id, answers(&[("a", answer)])).unwrap();
        let job = finished(&s, &job.id).await;
        assert!(job.results.is_empty());
        match answer {
            Answer::Replace => {
                assert_eq!(s.read("dest/a/in.txt"), b"in");
                assert_eq!(s.read("dest/a/more/deep.txt"), b"deep");
                assert_eq!(s.replaced_rows(), 1);
            }
            _ => {
                assert_eq!(s.read("dest/a"), b"a file");
                assert_eq!(s.read("dest/a (1)/in.txt"), b"in");
                assert_eq!(s.replaced_rows(), 0);
            }
        }
    }
}

#[tokio::test]
async fn a_copy_into_its_own_folder_makes_copies() {
    let s = setup();
    s.write("proj/report.md", b"r");
    s.write("proj/img/p.png", b"p");
    let job = s.start(Op::Copy, &["proj/report.md", "proj/img"], "proj");
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Done);
    assert!(job.results.is_empty());
    assert!(!s.states(&job.id).contains(&"asking".to_string()));
    assert_eq!(s.read("proj/report (1).md"), b"r");
    assert_eq!(s.read("proj/img (1)/p.png"), b"p");
    assert_eq!((job.done, job.total), (2, 2));
    let again = s.start(Op::Copy, &["proj/report.md", "proj/img"], "proj");
    let again = finished(&s, &again.id).await;
    assert!(again.results.is_empty());
    assert_eq!(s.read("proj/report (2).md"), b"r");
    assert_eq!(s.read("proj/img (2)/p.png"), b"p");
}

#[tokio::test]
async fn a_name_taken_after_the_check_is_skipped() {
    for (op, other_drive) in [(Op::Copy, false), (Op::Move, true)] {
        let dest = Arc::new(Mutex::new(PathBuf::new()));
        let at = dest.clone();
        let s = setup_with(|jobs| {
            *jobs.after_checking.lock().unwrap() = Some(Box::new(move || {
                fs::write(&*at.lock().unwrap(), b"theirs").unwrap();
            }));
        });
        *dest.lock().unwrap() = s.path("dest/b.md");
        s.write("src/b.md", b"mine");
        s.write("src/c.md", b"c");
        s.mkdir("dest");
        if other_drive {
            s.volumes.other(&s.path("dest"));
        }
        let job = s.start(op, &["src/b.md", "src/c.md"], "dest");
        let job = finished(&s, &job.id).await;
        assert_eq!(job.state, JobState::Done);
        assert_eq!(codes(&job), [("b.md".to_string(), "SKIPPED_NEW_CONFLICT")]);
        assert_eq!(job.ok, 1);
        assert_eq!(s.read("dest/b.md"), b"theirs");
        assert_eq!(s.read("dest/c.md"), b"c");
        assert!(s.exists("src/b.md"));
    }
}

#[tokio::test]
async fn a_folder_copied_counts_its_files_as_put() {
    let s = setup();
    s.write("src/a/one.txt", b"1");
    s.write("src/a/sub/two.txt", b"2");
    s.mkdir("dest");
    let job = s.start(Op::Copy, &["src/a"], "dest");
    let job = finished(&s, &job.id).await;
    assert!(job.results.is_empty(), "{:?}", job.results);
    assert_eq!((job.done, job.ok), (2, 2));
}

#[tokio::test]
async fn a_folder_that_fails_to_move_on_one_drive_puts_nothing() {
    let dest = Arc::new(Mutex::new(PathBuf::new()));
    let at = dest.clone();
    let s = setup_with(|jobs| {
        *jobs.after_checking.lock().unwrap() = Some(Box::new(move || {
            fs::write(&*at.lock().unwrap(), b"theirs").unwrap();
        }));
    });
    *dest.lock().unwrap() = s.path("dest/a");
    for n in 0..10 {
        s.write(&format!("src/a/f{n}"), b"f");
    }
    s.mkdir("dest");
    let job = s.start(Op::Move, &["src/a"], "dest");
    let job = finished(&s, &job.id).await;
    assert_eq!(codes(&job), [("a".to_string(), "SKIPPED_NEW_CONFLICT")]);
    assert_eq!((job.done, job.ok), (10, 0));
    assert_eq!(tree(&s.path("src/a")).len(), 10);
}

#[tokio::test]
async fn files_that_fail_in_a_copied_folder_are_not_counted_as_put() {
    let s = setup();
    for n in 1..=5 {
        s.write(&format!("src/a/f{n}"), b"f");
    }
    s.mkdir("dest");
    for n in [2, 4] {
        s.opener
            .plan
            .lock()
            .unwrap()
            .insert(n, Opening::Fail(io::ErrorKind::StorageFull));
    }
    let job = s.start(Op::Copy, &["src/a"], "dest");
    let job = finished(&s, &job.id).await;
    assert_eq!(
        codes(&job),
        [
            ("a/f2".to_string(), "DISK_FULL"),
            ("a/f4".to_string(), "DISK_FULL")
        ]
    );
    assert_eq!((job.ok, job.total), (3, 5));
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_moved_to_another_drive_but_not_deleted_is_not_counted_as_put() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup();
    s.write("src/f1", b"1");
    s.write("stuck/f2", b"2");
    s.write("src/f3", b"3");
    s.mkdir("dest");
    s.volumes.other(&s.path("dest"));
    let stuck = s.path("stuck");
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o555)).unwrap();
    let probe = stuck.join("probe");
    if fs::write(&probe, b"p").is_ok() {
        let _ = fs::remove_file(&probe);
        fs::set_permissions(&stuck, fs::Permissions::from_mode(0o755)).unwrap();
        println!("skipped: this user writes into read-only folders (root)");
        return;
    }
    let job = s.start(Op::Move, &["src/f1", "stuck/f2", "src/f3"], "dest");
    let job = finished(&s, &job.id).await;
    fs::set_permissions(&stuck, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(codes(&job), [("f2".to_string(), "PERMISSION_DENIED")]);
    assert_eq!(s.read("dest/f2"), b"2");
    assert!(s.exists("stuck/f2"));
    assert_eq!((job.done, job.ok), (3, 2));
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_is_copied_and_moved_as_a_link() {
    for op in [Op::Copy, Op::Move] {
        let s = setup();
        s.write("outside/big.txt", b"big");
        s.write("src/a/in.txt", b"in");
        std::os::unix::fs::symlink(s.path("outside"), s.path("src/a/link")).unwrap();
        s.mkdir("dest");
        let job = s.start(op, &["src/a"], "dest");
        let job = finished(&s, &job.id).await;
        assert!(job.results.is_empty(), "{:?}", job.results);
        let link = s.path("dest/a/link");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), s.path("outside"));
        assert_eq!(s.read("dest/a/in.txt"), b"in");
        let under: Vec<String> = walk_no_follow(&s.path("dest"))
            .map(|e| e.unwrap().rel)
            .collect();
        assert_eq!(under, ["", "a", "a/in.txt", "a/link"]);
        assert_eq!(tree(&s.path("outside")).len(), 1);
        assert_eq!(s.exists("src/a"), op == Op::Copy);
    }
}

#[tokio::test]
async fn a_cancel_keeps_what_is_done_and_leaves_no_half_file() {
    for (op, other_drive) in [(Op::Copy, false), (Op::Move, true)] {
        let s = setup();
        s.write("src/f1", b"one");
        s.write("src/f2", &[7u8; 100_000]);
        s.write("src/f3", b"three");
        s.mkdir("dest");
        if other_drive {
            s.volumes.other(&s.path("dest"));
        }
        s.opener.plan.lock().unwrap().insert(2, Opening::Stall);
        let job = s.start(op, &["src/f1", "src/f2", "src/f3"], "dest");
        for _ in 0..1000 {
            if s.opener.stalled.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(s.opener.stalled.load(Ordering::SeqCst));
        s.jobs.cancel(&job.id).unwrap();
        let job = finished(&s, &job.id).await;
        assert_eq!(job.state, JobState::Cancelled);
        assert!(job.current.is_none());
        assert_eq!(s.read("dest/f1"), b"one");
        assert!(!s.exists("dest/f2") && !s.exists("dest/f3"));
        assert!(part_files(&s.path("dest")).is_empty());
        assert_eq!(job.bytes, 3);
        assert_eq!(job.ok, 1);
        assert!(s.exists("src/f2") && s.exists("src/f3"));
        assert_eq!(s.exists("src/f1"), op == Op::Copy);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_file_fails_alone() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup();
    s.write("src/a/secret", b"s");
    s.write("src/a/open.txt", b"o");
    s.mkdir("dest");
    let secret = s.path("src/a/secret");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&secret).is_ok() {
        println!("skipped: this user reads files whatever their mode (root)");
        return;
    }
    let job = s.start(Op::Copy, &["src/a"], "dest");
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Done);
    assert_eq!(codes(&job), [("a/secret".to_string(), "PERMISSION_DENIED")]);
    assert_eq!(s.read("dest/a/open.txt"), b"o");
    assert!(!s.exists("dest/a/secret"));
}

#[tokio::test]
async fn the_list_keeps_the_last_50_finished() {
    let s = setup();
    s.write("src/f", b"f");
    let mut ids = Vec::new();
    for _ in 0..52 {
        // Into its own folder: a new copy each time, no conflict.
        let job = s.start(Op::Copy, &["src/f"], "src");
        assert_eq!(finished(&s, &job.id).await.state, JobState::Done);
        ids.push(job.id);
    }
    let listed: Vec<String> = s.jobs.list().into_iter().map(|j| j.id).collect();
    assert_eq!(listed, ids[2..]);
}

#[tokio::test(start_paused = true)]
async fn progress_goes_out_at_most_once_a_second() {
    let s = setup();
    for n in 0..8 {
        s.write(&format!("src/f{n}"), b"f");
        s.opener
            .plan
            .lock()
            .unwrap()
            .insert(n + 1, Opening::Wait(Duration::from_millis(400)));
    }
    s.mkdir("dest");
    let sources: Vec<String> = (0..8).map(|n| format!("src/f{n}")).collect();
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    let job = s.start(Op::Copy, &sources, "dest");
    let job = finished(&s, &job.id).await;
    assert_eq!(job.done, 8);
    let running: Vec<tokio::time::Instant> = s
        .published
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, j)| j["id"] == job.id.as_str() && j["state"] == "running")
        .map(|(at, _)| *at)
        .collect();
    assert!(running.len() >= 3, "{} running events", running.len());
    for pair in running.windows(2) {
        assert!(pair[1] - pair[0] >= Duration::from_secs(1));
    }
    assert_eq!(s.states(&job.id), ["checking", "running", "done"]);
}

#[tokio::test]
async fn nothing_is_merged_into_hubs_own_folder() {
    for op in [Op::Copy, Op::Move] {
        let s = setup();
        // A folder named like the data folder, pasted into the data folder's parent.
        s.write("old/data/x.txt", b"x");
        let job = s.start(op, &["old/data"], "");
        let job = finished(&s, &job.id).await;
        assert_eq!(job.state, JobState::Done);
        assert_eq!(codes(&job), [("data".to_string(), "PATH_LOCKED")]);
        assert!(job.conflicts.is_empty());
        assert!(!s.exists("data/x.txt"));
        assert!(s.exists("old/data/x.txt"));
    }
}

#[tokio::test]
async fn a_replace_never_trashes_the_folder_a_source_is_in() {
    for op in [Op::Copy, Op::Move] {
        let s = setup();
        s.write("dest/b/b", b"inner");
        let job = s.start(op, &["dest/b/b"], "dest");
        let job = wait_for(&s, &job.id, |st| st == JobState::Asking).await;
        s.jobs
            .answer(&job.id, answers(&[("b", Answer::Replace)]))
            .unwrap();
        let job = finished(&s, &job.id).await;
        assert_eq!(codes(&job), [("b".to_string(), "FAILED")]);
        assert_eq!(s.read("dest/b/b"), b"inner");
        assert_eq!(s.replaced_rows(), 0);
    }
}

impl Setup {
    /// Puts `rels` in the list of folders made root, the first one the most recent.
    fn list_roots(&self, rels: &[&str]) {
        let conn = store::open(&self.data()).unwrap();
        for (used, rel) in rels.iter().rev().enumerate() {
            let path = self.path(rel);
            conn.execute(
                "INSERT INTO file_roots (folder_key, path, used) VALUES (?1, ?2, ?3)",
                rusqlite::params![
                    hub_platform::dir_key(&path),
                    path.to_string_lossy(),
                    used as i64 + 1
                ],
            )
            .unwrap();
        }
    }

    /// Runs a job to its end, answering `given` if it asks.
    async fn run(&self, op: Op, sources: &[&str], dest: &str, given: &[(&str, Answer)]) -> Job {
        let job = self.start(op, sources, dest);
        if !given.is_empty() {
            wait_for(self, &job.id, |state| state == JobState::Asking).await;
            self.jobs.answer(&job.id, answers(given)).unwrap();
        }
        finished(self, &job.id).await
    }

    fn assert_roots(&self, rels: &[&str]) {
        let expected: Vec<String> = rels
            .iter()
            .map(|r| self.path(r).to_string_lossy().into_owned())
            .collect();
        assert_eq!(*self.roots_at_end.lock().unwrap(), expected);
    }
}

/// A setup with an empty folder `d`, on a drive of its own or not.
fn setup_drives(other_drive: bool) -> Setup {
    let s = setup();
    s.mkdir("d");
    if other_drive {
        s.volumes.other(&s.path("d"));
    }
    s
}

async fn move_with_roots(other_drive: bool) {
    let s = setup_drives(other_drive);
    s.write("x/p/sub/f", b"f");
    s.mkdir("y");
    s.list_roots(&["x/p/sub", "y", "x/p"]);
    let job = s.run(Op::Move, &["x/p"], "d", &[]).await;
    assert_eq!(job.state, JobState::Done);
    assert_eq!(s.opener.opens(), usize::from(other_drive));
    s.assert_roots(&["d/p/sub", "y", "d/p"]);
}

#[tokio::test]
async fn a_move_takes_the_roots_along() {
    move_with_roots(false).await;
}

#[tokio::test]
async fn a_move_to_another_drive_takes_the_roots_along() {
    move_with_roots(true).await;
}

#[tokio::test]
async fn a_kept_both_name_is_the_real_one() {
    for other_drive in [false, true] {
        let s = setup_drives(other_drive);
        s.write("x/p/sub/f", b"f");
        s.write("d/p", b"a file");
        s.list_roots(&["x/p", "x/p/sub"]);
        s.run(Op::Move, &["x/p"], "d", &[("p", Answer::Keep)]).await;
        s.assert_roots(&["d/p (1)", "d/p (1)/sub"]);
    }
}

#[tokio::test]
async fn each_root_is_told_by_what_moved() {
    for other_drive in [false, true] {
        let s = setup_drives(other_drive);
        s.write("x/p/a/f", b"a");
        s.write("x/p/b/f", b"mine");
        s.write("d/p/b/f", b"theirs");
        s.list_roots(&["x/p/a", "x/p/b", "x/p"]);
        s.run(Op::Move, &["x/p"], "d", &[("p/b/f", Answer::Skip)])
            .await;
        s.assert_roots(&["d/p/a", "x/p/b", "x/p"]);

        let s = setup_drives(other_drive);
        s.write("x/p/a/f", b"a");
        s.write("d/p", b"a file");
        s.list_roots(&["x/p/a", "x/p"]);
        s.run(Op::Move, &["x/p"], "d", &[("p", Answer::Skip)]).await;
        s.assert_roots(&["x/p/a", "x/p"]);
    }

    let s = setup_drives(true);
    s.write("x/p/a/f", b"a");
    s.write("x/p/b/f", b"long enough");
    s.list_roots(&["x/p/a", "x/p/b", "x/p"]);
    s.opener.plan.lock().unwrap().insert(2, Opening::Stall);
    let job = s.start(Op::Move, &["x/p"], "d");
    for _ in 0..1000 {
        if s.opener.stalled.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    s.jobs.cancel(&job.id).unwrap();
    let job = finished(&s, &job.id).await;
    assert_eq!(job.state, JobState::Cancelled);
    s.assert_roots(&["d/p/a", "x/p/b", "x/p"]);
}

#[tokio::test]
async fn a_folder_renamed_inside_a_merge() {
    for other_drive in [false, true] {
        for (taken, new) in [(false, "d/p/sub (1)"), (true, "d/p/sub (2)")] {
            let s = setup_drives(other_drive);
            s.write("x/p/sub/deep/f", b"f");
            s.write("d/p/sub", b"a file");
            if taken {
                s.mkdir("d/p/sub (1)/deep");
            }
            s.list_roots(&["x/p/sub", "x/p/sub/deep"]);
            s.run(Op::Move, &["x/p"], "d", &[("p/sub", Answer::Keep)])
                .await;
            s.assert_roots(&[new, &format!("{new}/deep")]);
        }
    }
}

#[tokio::test]
async fn not_the_folder_that_was_there() {
    for other_drive in [false, true] {
        let there = Arc::new(Mutex::new(PathBuf::new()));
        let at = there.clone();
        let s = setup_with(|jobs| {
            *jobs.after_checking.lock().unwrap() = Some(Box::new(move || {
                let at = at.lock().unwrap();
                fs::remove_file(&*at).unwrap();
                fs::create_dir_all(at.join("deep")).unwrap();
            }));
        });
        *there.lock().unwrap() = s.path("d/p/sub");
        s.write("x/p/sub/deep/f", b"f");
        s.write("d/p/sub", b"a file");
        if other_drive {
            s.volumes.other(&s.path("d"));
        }
        s.list_roots(&["x/p/sub", "x/p/sub/deep"]);
        s.run(Op::Move, &["x/p"], "d", &[("p/sub", Answer::Keep)])
            .await;
        assert!(s.exists("d/p/sub/deep"));
        s.assert_roots(&["d/p/sub (1)", "d/p/sub (1)/deep"]);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_to_a_folder_renamed_inside_a_merge() {
    for other_drive in [false, true] {
        let s = setup_drives(other_drive);
        s.mkdir("outside");
        s.mkdir("x/p");
        std::os::unix::fs::symlink(s.path("outside"), s.path("x/p/link")).unwrap();
        s.mkdir("d/p/link");
        s.list_roots(&["x/p/link"]);
        s.run(Op::Move, &["x/p"], "d", &[("p/link", Answer::Keep)])
            .await;
        s.assert_roots(&["d/p/link (1)"]);
    }
}

#[tokio::test]
async fn a_copy_leaves_the_roots() {
    let s = setup();
    s.write("x/p/sub/f", b"f");
    // Not on the disk any more, while the destination has one: a move would take it along.
    s.mkdir("d/p/gone");
    s.list_roots(&["x/p/gone", "x/p/sub", "x/p"]);
    s.run(Op::Copy, &["x/p"], "d", &[]).await;
    assert!(s.exists("d/p/sub/f"));
    s.assert_roots(&["x/p/gone", "x/p/sub", "x/p"]);
}
