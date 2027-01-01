use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hub_platform::testing::write_failing_cli;

use super::*;
use crate::store;
use crate::testing::{as_git_spells, git, link, repo, sh, worktree};

const EVERY: Duration = Duration::from_millis(50);

type Told = Arc<Mutex<Vec<(String, FolderView)>>>;

fn session(id: &str) -> Follower {
    Follower::Session(id.to_string())
}

fn terminal(id: &str) -> Follower {
    Follower::Terminal(id.to_string())
}

fn folders(data: &Path, git: Option<PathBuf>) -> (Arc<Folders>, Told) {
    let db = Db::new(store::open(data).unwrap());
    let told = Told::default();
    let into = told.clone();
    let folders = Folders::new(db, git, move |id, view| {
        into.lock().unwrap().push((id.to_string(), view.clone()));
    });
    (folders, told)
}

fn polling(tmp: &Path) -> (Arc<Folders>, Told) {
    let data = tmp.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let (folders, told) = folders(&data, Some(git()));
    folders.set_poll(EVERY);
    folders.spawn();
    (folders, told)
}

fn told_to(told: &Told, id: &str) -> Vec<FolderView> {
    told.lock()
        .unwrap()
        .iter()
        .filter(|(to, _)| to == id)
        .map(|(_, view)| view.clone())
        .collect()
}

fn last(told: &Told, id: &str) -> Option<FolderView> {
    told_to(told, id).pop()
}

async fn wait_for(what: &str, told: &Told, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:?}",
            told.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn rows(data: &Path) -> Vec<(String, Known)> {
    db::load_all(&store::open(data).unwrap()).unwrap()
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// Windows refuses while a git run is in the folder.
fn rename(from: &Path, to: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn repo_and_worktree(tmp: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let (r, wt) = (tmp.join("r"), tmp.join("wt"));
    repo(&r);
    std::fs::create_dir(r.join("web")).unwrap();
    worktree(&r, &wt, "feat-x");
    (r.clone(), r.join("web"), wt)
}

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
    conn.execute("UPDATE folders SET kind = 'odd'", []).unwrap();
    assert_eq!(db::load_all(&conn).unwrap()[0].1.kind, FolderKind::Unknown);
}

#[tokio::test(flavor = "multi_thread")]
async fn track_probes_and_publishes_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, _, wt) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    folders.track(&session("s1"), &r);
    folders.track(&session("s2"), &r);
    folders.track(&session("s3"), &wt);
    wait_for("the first probes", &told, || {
        ["s1", "s2", "s3"]
            .iter()
            .all(|id| last(&told, id).is_some())
    })
    .await;
    for id in ["s1", "s2"] {
        let views = told_to(&told, id);
        assert_eq!(views.len(), 1, "{views:?}");
        assert_eq!(views[0].key, hub_platform::dir_key(&r));
        assert_eq!(views[0].kind, FolderKind::Main);
        assert_eq!(views[0].branch.as_deref(), Some("main"));
    }
    let linked = told_to(&told, "s3");
    assert_eq!(linked.len(), 1, "{linked:?}");
    assert_eq!(linked[0].kind, FolderKind::Worktree);
    assert_eq!(linked[0].branch.as_deref(), Some("feat-x"));
    assert_eq!(folders.get(&r), last(&told, "s1").unwrap());

    let sent = told.lock().unwrap().len();
    tokio::time::sleep(EVERY * 10).await;
    assert_eq!(told.lock().unwrap().len(), sent);

    let other = tmp.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let gone = tmp.path().join("gone");
    for (dir, missing) in [(&other, false), (&gone, true)] {
        assert_eq!(
            folders.get(dir),
            FolderView {
                key: hub_platform::dir_key(dir),
                kind: FolderKind::Unknown,
                repo: None,
                subpath: None,
                branch: None,
                head: None,
                git_error: None,
                missing,
            }
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn head_change_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, _, _) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    folders.track(&session("s1"), &r);
    folders.track(&session("s2"), &r);
    wait_for("the first probe", &told, || {
        last(&told, "s2").is_some_and(|v| v.kind == FolderKind::Main)
    })
    .await;

    sh(&["-C", s(&r), "checkout", "-q", "-b", "other"]);
    wait_for("the new branch", &told, || {
        ["s1", "s2"]
            .iter()
            .all(|id| last(&told, id).is_some_and(|v| v.branch.as_deref() == Some("other")))
    })
    .await;

    sh(&["-C", s(&r), "checkout", "-q", "--detach"]);
    wait_for("detached", &told, || {
        ["s1", "s2"].iter().all(|id| {
            last(&told, id).is_some_and(|v| {
                v.branch.is_none() && v.head.as_ref().is_some_and(|h| h.len() == 7)
            })
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_and_back() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, _, wt) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    folders.track(&session("s3"), &wt);
    wait_for("the first probe", &told, || last(&told, "s3").is_some()).await;
    let before = last(&told, "s3").unwrap();
    assert_eq!(before.kind, FolderKind::Worktree);

    std::fs::remove_dir_all(&wt).unwrap();
    wait_for("missing", &told, || {
        last(&told, "s3").is_some_and(|v| v.missing)
    })
    .await;
    let gone = last(&told, "s3").unwrap();
    assert_eq!(gone.kind, FolderKind::Worktree);
    assert_eq!(gone.repo, before.repo);
    assert_eq!(gone.branch.as_deref(), Some("feat-x"));
    assert_eq!(folders.get(&wt), gone);

    sh(&["-C", s(&r), "worktree", "prune"]);
    worktree(&r, &wt, "again");
    wait_for("back", &told, || {
        last(&told, "s3").is_some_and(|v| !v.missing && v.branch.as_deref() == Some("again"))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_becomes_repo_and_nested_git_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, web, wt) = repo_and_worktree(tmp.path());
    let p = tmp.path().join("p");
    std::fs::create_dir(&p).unwrap();
    let (folders, told) = polling(tmp.path());
    folders.track(&session("p"), &p);
    folders.track(&session("r"), &r);
    folders.track(&session("web"), &web);
    folders.track(&session("wt"), &wt);
    wait_for("the first probes", &told, || {
        ["p", "r", "web", "wt"]
            .iter()
            .all(|id| last(&told, id).is_some())
    })
    .await;
    assert_eq!(last(&told, "p").unwrap().kind, FolderKind::Plain);
    let in_r = last(&told, "web").unwrap();
    assert_eq!(in_r.subpath.as_deref(), Some("web"));
    let r_key = last(&told, "r").unwrap().repo.unwrap().key;
    assert_eq!(in_r.repo.unwrap().key, r_key);

    repo(&p);
    wait_for("p a repo", &told, || {
        last(&told, "p").is_some_and(|v| v.kind == FolderKind::Main)
    })
    .await;

    repo(&web);
    wait_for("web a repo of its own", &told, || {
        last(&told, "web").is_some_and(|v| {
            v.kind == FolderKind::Main
                && v.subpath.is_none()
                && v.repo.is_some_and(|repo| repo.key != r_key)
        })
    })
    .await;

    rename(&r, &tmp.path().join("r-moved"));
    wait_for("the worktree unreadable", &told, || {
        last(&told, "wt").is_some_and(|v| v.git_error.is_some())
    })
    .await;
    let view = last(&told, "wt").unwrap();
    let why = view.git_error.unwrap();
    // The wording differs between git versions.
    assert!(why.starts_with("fatal:"), "{why}");
    assert_eq!(view.kind, FolderKind::Worktree);
    assert_eq!(view.branch.as_deref(), Some("feat-x"));
}

/// `git init` leaves a `.git` with only a `HEAD` for a moment, and git passes over it.
fn half_made_git(dir: &Path) {
    std::fs::create_dir(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn git_init_seen_through_a_probe_in_between() {
    let tmp = tempfile::tempdir().unwrap();
    let (_r, web, _wt) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    folders.track(&session("web"), &web);
    let runs = || folders.probes_run.load(Ordering::SeqCst);
    wait_for("the first probe", &told, || last(&told, "web").is_some()).await;
    assert_eq!(last(&told, "web").unwrap().subpath.as_deref(), Some("web"));

    half_made_git(&web);
    let before = runs();
    wait_for("a probe in between", &told, || runs() > before).await;
    assert_eq!(last(&told, "web").unwrap().subpath.as_deref(), Some("web"));

    repo(&web);
    wait_for("web a repo of its own", &told, || {
        last(&told, "web").is_some_and(|v| v.kind == FolderKind::Main && v.subpath.is_none())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unused_nested_git_is_asked_about_less_often() {
    let tmp = tempfile::tempdir().unwrap();
    let (_r, web, _wt) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    folders.track(&session("web"), &web);
    let runs = || folders.probes_run.load(Ordering::SeqCst);
    wait_for("the first probe", &told, || last(&told, "web").is_some()).await;

    half_made_git(&web);
    let before = runs();
    let first = before + 1;
    wait_for("the probe that finds it", &told, || runs() >= first).await;
    // On a busy Windows machine one probe can take over 5 s.
    for round in 1..=UNUSED_GIT_ROUNDS as usize {
        wait_for("a probe every round for a while", &told, || {
            runs() >= first + round
        })
        .await;
    }
    let quick = runs();
    tokio::time::sleep(EVERY * 4).await;
    assert_eq!(runs(), quick, "asked every round past the first few");
    wait_for("an occasional probe", &told, || runs() > quick).await;
    assert_eq!(last(&told, "web").unwrap().subpath.as_deref(), Some("web"));

    repo(&web);
    wait_for("web a repo of its own", &told, || {
        last(&told, "web").is_some_and(|v| v.kind == FolderKind::Main && v.subpath.is_none())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unreadable_is_retried_every_15_rounds() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    // Without PowerShell: on a busy machine it can take seconds to start.
    let fake = write_failing_cli(
        &bin,
        "git",
        "fatal: detected dubious ownership in repository at C:/x",
        128,
    )
    .unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let p = tmp.path().join("p");
    std::fs::create_dir(&p).unwrap();
    let (folders, told) = folders(&data, Some(fake));
    folders.set_poll(EVERY);
    folders.track(&session("s1"), &p);
    folders.spawn();
    let runs = || folders.probes_run.load(Ordering::SeqCst);
    wait_for("the first probe", &told, || runs() == 1).await;
    let first = Instant::now();
    let views = told_to(&told, "s1");
    assert_eq!(views.len(), 1, "{views:?}");
    assert_eq!(views[0].kind, FolderKind::Unknown);
    assert_eq!(
        views[0].git_error.as_deref(),
        Some("fatal: detected dubious ownership in repository at C:/x")
    );

    tokio::time::sleep(EVERY * 8).await;
    assert_eq!(runs(), 1);
    wait_for("the second probe", &told, || runs() == 2).await;
    assert!(first.elapsed() >= EVERY * 13, "{:?}", first.elapsed());
    assert_eq!(told_to(&told, "s1").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn untrack_forgets_the_last_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, _, wt) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    let data = tmp.path().join("data");
    folders.track(&session("s1"), &r);
    folders.track(&session("s2"), &r);
    folders.track(&session("s3"), &wt);
    let (r_key, wt_key) = (hub_platform::dir_key(&r), hub_platform::dir_key(&wt));
    wait_for("both rows", &told, || {
        let keys: Vec<String> = rows(&data).into_iter().map(|(k, _)| k).collect();
        keys.contains(&r_key) && keys.contains(&wt_key)
    })
    .await;

    folders.untrack(&session("s3"));
    wait_for("the worktree's row gone", &told, || {
        rows(&data).iter().all(|(k, _)| *k != wt_key)
    })
    .await;
    let sent = told_to(&told, "s3").len();
    sh(&["-C", s(&wt), "checkout", "-q", "--detach"]);
    tokio::time::sleep(EVERY * 10).await;
    assert_eq!(told_to(&told, "s3").len(), sent);

    folders.untrack(&session("s1"));
    tokio::time::sleep(EVERY * 4).await;
    assert!(rows(&data).iter().any(|(k, _)| *k == r_key));
}

#[tokio::test(flavor = "multi_thread")]
async fn last_known_is_loaded() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path().join("r");
    repo(&r);
    let gone = tmp.path().join("gone");
    let gone_known = Known {
        kind: FolderKind::Worktree,
        ..main_known("feat")
    };
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    {
        let conn = store::open(&data).unwrap();
        db::save(&conn, &hub_platform::dir_key(&r), &main_known("main")).unwrap();
        db::save(&conn, &hub_platform::dir_key(&gone), &gone_known).unwrap();
    }
    let (folders, _) = folders(&data, Some(git()));
    folders.load().await;
    folders.track(&session("s1"), &r);
    folders.track(&session("s2"), &gone);
    let view = folders.get(&r);
    assert_eq!(view.kind, FolderKind::Main);
    assert_eq!(view.branch.as_deref(), Some("main"));
    assert!(!view.missing);
    let view = folders.get(&gone);
    assert!(view.missing);
    assert_eq!(view.kind, FolderKind::Worktree);
    assert_eq!(view.repo, gone_known.repo);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_folder_tells_its_changes_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path().join("r");
    repo(&r);
    let (folders, told) = polling(tmp.path());
    let data = tmp.path().join("data");
    folders.track(&session("s1"), &r);
    folders.track(&session("s2"), &r);
    wait_for("the first probe", &told, || {
        ["s1", "s2"].iter().all(|id| last(&told, id).is_some())
    })
    .await;
    let runs = || folders.probes_run.load(Ordering::SeqCst);
    let before = runs();

    let blocker = store::open(&data).unwrap();
    blocker.execute_batch("BEGIN EXCLUSIVE").unwrap();
    sh(&["-C", s(&r), "checkout", "-q", "-b", "one"]);
    wait_for("the probe of `one`", &told, || runs() == before + 1).await;
    assert!(
        told_to(&told, "s1")
            .iter()
            .all(|v| v.branch.as_deref() != Some("one"))
    );
    folders.untrack(&session("s2"));
    sh(&["-C", s(&r), "checkout", "-q", "-b", "two"]);
    tokio::time::sleep(EVERY * 10).await;
    assert_eq!(runs(), before + 1);
    blocker.execute_batch("COMMIT").unwrap();

    wait_for("`two`", &told, || {
        last(&told, "s1").is_some_and(|v| v.branch.as_deref() == Some("two"))
    })
    .await;
    let branches = |id: &str| -> Vec<Option<String>> {
        told_to(&told, id).into_iter().map(|v| v.branch).collect()
    };
    assert_eq!(
        branches("s1"),
        [Some("main".into()), Some("one".into()), Some("two".into())]
    );
    assert_eq!(branches("s2"), [Some("main".to_string())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_left_row_is_what_a_new_session_sees() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path().join("r");
    repo(&r);
    let data = tmp.path().join("data");
    {
        let (folders, told) = polling(tmp.path());
        folders.track(&session("s0"), &r);
        let key = hub_platform::dir_key(&r);
        wait_for("the row", &told, || {
            rows(&data).iter().any(|(k, _)| *k == key)
        })
        .await;
    }

    let (folders, told) = folders(&data, Some(git()));
    folders.load().await;
    folders.set_poll(EVERY);
    folders.spawn();
    let seen = folders.get(&r);
    assert_eq!(seen.kind, FolderKind::Main);
    assert_eq!(seen.branch.as_deref(), Some("main"));
    folders.track(&session("s1"), &r);
    let runs = || folders.probes_run.load(Ordering::SeqCst);
    wait_for("the probe", &told, || runs() >= 1).await;
    let known = last(&told, "s1").unwrap_or(seen);
    assert_eq!(known, folders.get(&r));
}

#[tokio::test(flavor = "multi_thread")]
async fn forget_unused_drops_left_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let (used, left) = (tmp.path().join("used"), tmp.path().join("left"));
    for dir in [&used, &left] {
        std::fs::create_dir(dir).unwrap();
    }
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    {
        let conn = store::open(&data).unwrap();
        db::save(&conn, &hub_platform::dir_key(&used), &main_known("main")).unwrap();
        db::save(&conn, &hub_platform::dir_key(&left), &main_known("main")).unwrap();
    }
    let (folders, _) = folders(&data, Some(git()));
    folders.load().await;
    folders.track(&session("s1"), &used);
    folders.forget_unused().await;
    let keys: Vec<String> = rows(&data).into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, [hub_platform::dir_key(&used)]);
    assert_eq!(folders.get(&left).kind, FolderKind::Unknown);
    assert_eq!(folders.get(&used).kind, FolderKind::Main);
}

async fn project(folders: &Folders, cwd: &Path) -> Project {
    for _ in 0..4 {
        match folders.project_of(cwd).await {
            Ok(project) => return project,
            Err(why) => assert_eq!(why, probe::GIT_TIMED_OUT),
        }
    }
    folders.project_of(cwd).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn one_project_for_a_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, web, wt) = repo_and_worktree(tmp.path());
    let deep = wt.join("a").join("b");
    std::fs::create_dir_all(&deep).unwrap();
    let (folders, told) = polling(tmp.path());
    std::fs::create_dir(web.join("sub")).unwrap();
    let (inner, whole) = (tmp.path().join("x/y/inner"), tmp.path().join("whole"));
    assert!(link(&web, &inner));
    assert!(link(&r, &whole));
    let same_name = tmp.path().join("x/web");
    assert!(link(&web, &same_name));
    let under_same_name = same_name.join("sub");
    let (under_inner, under_whole) = (inner.join("sub"), whole.join("web"));
    let all = [
        (&r, &r),
        (&web, &r),
        (&wt, &wt),
        (&deep, &wt),
        (&inner, &inner),
        (&under_inner, &under_inner),
        (&same_name, &same_name),
        (&under_same_name, &under_same_name),
        (&whole, &whole),
        (&under_whole, &whole),
    ];
    let first = project(&folders, &r).await;
    assert_eq!(first.name, "r");
    for (cwd, top) in all {
        let expected = Project {
            top: top.clone(),
            ..first.clone()
        };
        assert_eq!(project(&folders, cwd).await, expected);
    }
    for (at, (cwd, _)) in all.iter().enumerate() {
        folders.track(&session(&at.to_string()), cwd);
    }
    wait_for("the probes", &told, || {
        (0..all.len()).all(|at| {
            last(&told, &at.to_string()).is_some_and(|view| view.kind != FolderKind::Unknown)
        })
    })
    .await;
    for (cwd, top) in all {
        let expected = Project {
            top: top.clone(),
            ..first.clone()
        };
        assert_eq!(folders.project_of(cwd).await.unwrap(), expected);
    }
}

#[test]
fn the_top_is_found_in_any_case_the_system_ignores() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("Web").join("Sub");
    std::fs::create_dir_all(&cwd).unwrap();
    assert_eq!(top_above(&cwd, "Web/Sub"), Some(tmp.path()));
    let ignores_case = hub_platform::dir_key(Path::new("A")) == "a";
    let expected = ignores_case.then_some(tmp.path());
    assert_eq!(top_above(&cwd, "web/sub"), expected);
    assert_eq!(top_above(&cwd, "other/Sub"), None);
    assert_eq!(top_above(Path::new("/"), "a"), None);
    std::fs::remove_dir(&cwd).unwrap();
    assert_eq!(top_above(&cwd, "Web/Sub"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn projects_of_their_own() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, _, _) = repo_and_worktree(tmp.path());
    let inner = tmp.path().join("inner");
    repo(&inner);
    sh(&[
        "-C",
        s(&r),
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "--quiet",
        "add",
        s(&inner),
        "sub",
    ]);
    let (folders, _) = polling(tmp.path());
    let outer = project(&folders, &r).await;
    let sub = project(&folders, &r.join("sub")).await;
    assert_ne!(sub.key, outer.key);
    assert_eq!(sub.name, "sub");
    assert_eq!(sub.top, r.join("sub"));

    let alone = |dir: &Path, name: &str| Project {
        key: hub_platform::dir_key(dir),
        name: name.to_string(),
        top: dir.to_path_buf(),
        root: dir.to_path_buf(),
    };
    let (one, two) = (tmp.path().join("one"), tmp.path().join("two"));
    for dir in [&one, &two] {
        std::fs::create_dir(dir).unwrap();
    }
    assert_eq!(project(&folders, &one).await, alone(&one, "one"));
    assert_eq!(project(&folders, &two).await, alone(&two, "two"));

    let data = tmp.path().join("no-git");
    std::fs::create_dir(&data).unwrap();
    let (folders, _) = self::folders(&data, None);
    assert_eq!(folders.project_of(&r).await, Ok(alone(&r, "r")));
    let root = tmp.path().ancestors().last().unwrap();
    assert_eq!(folders.project_of(root).await, Ok(alone(root, s(root))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_git_cannot_read() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let why = "fatal: detected dubious ownership in repository at C:/x";
    let fake = write_failing_cli(&bin, "git", why, 128).unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let web = tmp.path().join("r").join("web");
    std::fs::create_dir_all(&web).unwrap();
    let (folders, _) = folders(&data, Some(fake));
    assert_eq!(folders.project_of(&web).await, Err(why.to_string()));
    folders.track(&session("s1"), &web);
    assert_eq!(folders.project_of(&web).await, Err(why.to_string()));
    folders.untrack(&session("s1"));

    let known = Project {
        key: "k".into(),
        name: "r".into(),
        top: tmp.path().join("r"),
        root: "/r".into(),
    };
    let key = hub_platform::dir_key(&web);
    folders.lock().loaded.insert(key, main_known("main"));
    assert_eq!(folders.project_of(&web).await, Ok(known.clone()));
    folders.track(&session("s1"), &web);
    assert_eq!(folders.project_of(&web).await, Ok(known));
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_git_only_when_needed() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, web, _) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    let runs = || folders.probes_run.load(Ordering::SeqCst);
    folders.track(&session("s1"), &r);
    wait_for("the first probe", &told, || {
        last(&told, "s1").is_some_and(|view| view.kind == FolderKind::Main)
    })
    .await;
    let before = runs();
    folders.project_of(&r).await.unwrap();
    assert_eq!(runs(), before);
    let _ = folders.project_of(&web).await;
    assert_eq!(runs(), before + 1);
}

fn told_terminals(folders: &Folders) -> Told {
    let told = Told::default();
    let into = told.clone();
    folders.on_terminals(move |id, view| {
        into.lock().unwrap().push((id.to_string(), view.clone()));
    });
    told
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_followed_until_both_have_left() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, _, wt) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    let told_terminals = told_terminals(&folders);
    let data = tmp.path().join("data");
    let has_row = |dir: &Path| {
        let key = hub_platform::dir_key(dir);
        rows(&data).iter().any(|(k, _)| *k == key)
    };
    let (s1, t1) = (session("1"), terminal("1"));
    for (dir, first, last_one, told_last) in
        [(&r, &s1, &t1, &told_terminals), (&wt, &t1, &s1, &told)]
    {
        folders.track(first, dir);
        folders.track(last_one, dir);
        wait_for("the row", told_last, || has_row(dir)).await;

        folders.untrack(first);
        sh(&["-C", s(dir), "checkout", "-q", "--detach"]);
        wait_for("the change", told_last, || {
            last(told_last, "1").is_some_and(|v| v.head.is_some())
        })
        .await;
        assert!(has_row(dir));

        folders.untrack(last_one);
        wait_for("the row gone", told_last, || !has_row(dir)).await;
        assert!(folders.lock().entries.is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn terminals_are_told_apart_from_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, _, _) = repo_and_worktree(tmp.path());
    let (folders, told) = polling(tmp.path());
    let told_terminals = told_terminals(&folders);
    folders.track(&session("s1"), &r);
    folders.track(&terminal("t1"), &r);
    wait_for("the first probe", &told_terminals, || {
        last(&told, "s1").is_some() && last(&told_terminals, "t1").is_some()
    })
    .await;
    folders.track(&terminal("t2"), &r);
    assert_eq!(last(&told_terminals, "t2"), Some(folders.get(&r)));

    sh(&["-C", s(&r), "checkout", "-q", "-b", "other"]);
    let is_other =
        |view: Option<FolderView>| view.is_some_and(|v| v.branch.as_deref() == Some("other"));
    wait_for("the new branch", &told_terminals, || {
        is_other(last(&told, "s1"))
            && is_other(last(&told_terminals, "t1"))
            && is_other(last(&told_terminals, "t2"))
    })
    .await;
    let ids = |told: &Told| -> BTreeSet<String> {
        let told = told.lock().unwrap();
        told.iter().map(|(id, _)| id.clone()).collect()
    };
    assert_eq!(ids(&told), BTreeSet::from(["s1".to_string()]));
    assert_eq!(
        ids(&told_terminals),
        BTreeSet::from(["t1".to_string(), "t2".to_string()])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_makes_no_project() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path().join("r");
    repo(&r);
    let (folders, told) = polling(tmp.path());
    let told_terminals = told_terminals(&folders);
    let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = changes.clone();
    folders.on_projects(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let now = || {
        let names: Vec<String> = folders.projects().into_iter().map(|p| p.name).collect();
        (names, changes.load(Ordering::SeqCst))
    };
    let in_list = || vec!["r".to_string()];

    folders.track(&terminal("t1"), &r);
    wait_for("the first probe", &told_terminals, || {
        last(&told_terminals, "t1").is_some_and(|v| v.kind == FolderKind::Main)
    })
    .await;
    assert_eq!(now(), (vec![], 0));

    folders.track(&session("s1"), &r);
    assert_eq!(now(), (in_list(), 1));
    folders.track(&session("s2"), &r);
    folders.track(&terminal("t2"), &r);
    folders.untrack(&terminal("t2"));
    folders.untrack(&session("s1"));
    assert_eq!(now(), (in_list(), 1));
    folders.untrack(&session("s2"));
    assert_eq!(now(), (vec![], 2));
    folders.untrack(&terminal("t1"));
    assert_eq!(now(), (vec![], 2));
    assert!(last(&told, "s1").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminals_folder_is_not_forgotten() {
    let tmp = tempfile::tempdir().unwrap();
    let used = tmp.path().join("used");
    std::fs::create_dir(&used).unwrap();
    let key = hub_platform::dir_key(&used);
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    db::save(&store::open(&data).unwrap(), &key, &main_known("main")).unwrap();
    let (folders, _) = folders(&data, Some(git()));
    folders.load().await;
    folders.track(&terminal("t1"), &used);
    folders.forget_unused().await;
    assert_eq!(rows(&data), [(key, main_known("main"))]);
    assert_eq!(folders.get(&used).kind, FolderKind::Main);
}

#[tokio::test]
async fn nobody_waits_for_a_folder_that_is_gone_from_the_list() {
    let tmp = tempfile::tempdir().unwrap();
    let (folders, _) = folders(tmp.path(), Some(git()));
    folders.track(&session("1"), tmp.path());
    let untrack = async { folders.untrack(&session("1")) };
    let waiting = async { tokio::join!(folders.followed_root(s(tmp.path())), untrack) };
    let ended = tokio::time::timeout(Duration::from_secs(20), waiting).await;
    assert_eq!(ended.unwrap().0, None);
}

#[tokio::test]
async fn a_root_found_after_a_failed_look_is_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let r = as_git_spells(tmp.path()).join("r");
    repo(&r);
    let (folders, _) = folders(tmp.path(), Some(git()));
    folders.track(&session("1"), &r);
    let failed = Probe::Unreadable("busy".to_string());
    folders.take(&hub_platform::dir_key(&r), 0, failed).await;
    assert_eq!(folders.followed_root(s(&r)).await, None);
    let place = folders.place_of(&r).await.unwrap();
    assert_eq!(folders.followed_root(s(&r)).await, Some(place.root));
}

#[tokio::test]
async fn whoever_is_told_of_the_projects_may_ask_the_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let used = tmp.path().join("used");
    std::fs::create_dir(&used).unwrap();
    let key = hub_platform::dir_key(&used);
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    db::save(&store::open(&data).unwrap(), &key, &main_known("main")).unwrap();
    let (folders, _) = folders(&data, None);
    folders.load().await;
    let told: Arc<Mutex<Vec<Option<usize>>>> = Arc::default();
    let (weak, into) = (Arc::downgrade(&folders), told.clone());
    folders.on_projects(move || {
        let folders = weak.upgrade().unwrap();
        let listed = folders.state.try_lock().ok().map(|s| s.listed.len());
        into.lock().unwrap().push(listed);
    });
    folders.track(&session("s1"), &used);
    folders.untrack(&session("s1"));
    assert_eq!(*told.lock().unwrap(), [Some(1), Some(0)]);
}

#[tokio::test]
async fn the_projects_are_those_with_conversations() {
    let tmp = tempfile::tempdir().unwrap();
    let [data, beta, linked, alpha] =
        ["data", "Beta", "trees/linked", "alpha"].map(|name| tmp.path().join(name));
    for folder in [&data, &beta, &linked, &alpha] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let known = |kind: FolderKind, has_repo: bool| Known {
        kind,
        repo: has_repo.then(|| RepoView {
            key: "k".into(),
            name: "Beta".into(),
            root: s(&beta).into(),
        }),
        ..Known::unknown()
    };
    let conn = store::open(&data).unwrap();
    for (folder, known) in [
        (&beta, known(FolderKind::Main, true)),
        (&linked, known(FolderKind::Worktree, true)),
        (&alpha, known(FolderKind::Plain, false)),
    ] {
        db::save(&conn, &hub_platform::dir_key(folder), &known).unwrap();
    }
    let (folders, _) = folders(&data, None);
    folders.load().await;
    let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = changes.clone();
    folders.on_projects(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let now = || (folders.projects(), changes.load(Ordering::SeqCst));
    let of_beta = Listed {
        key: "k".into(),
        name: "Beta".into(),
        root: beta.clone(),
        is_repo: true,
    };
    let of_alpha = Listed {
        key: hub_platform::dir_key(&alpha),
        name: "alpha".into(),
        root: alpha.clone(),
        is_repo: false,
    };
    assert_eq!(now(), (vec![], 0));
    folders.track(&session("in worktree"), &linked);
    assert_eq!(now(), (vec![of_beta.clone()], 1));
    folders.track(&session("in repo"), &beta);
    folders.track(&session("in plain"), &alpha);
    assert_eq!(now(), (vec![of_alpha, of_beta.clone()], 2));
    folders.untrack(&session("in worktree"));
    folders.untrack(&session("in plain"));
    assert_eq!(now(), (vec![of_beta], 3));
    folders.untrack(&session("in repo"));
    assert_eq!(now(), (vec![], 4));
}

#[test]
fn what_a_folder_looks_like() {
    let known = main_known("main");
    let view = serde_json::to_value(known.view("k")).unwrap();
    let want = serde_json::json!({
        "key": "k",
        "kind": "main",
        "repo": {"key": "k", "name": "r", "root": "/r"},
        "subpath": "web",
        "branch": "main",
        "head": null,
        "gitError": null,
        "missing": false,
    });
    assert_eq!(view, want);
    let plain = Known {
        kind: FolderKind::Plain,
        ..Known::unknown()
    };
    let view = serde_json::to_value(plain.view("p")).unwrap();
    assert_eq!(
        (&view["kind"], &view["repo"]),
        (&"plain".into(), &serde_json::Value::Null)
    );
}
