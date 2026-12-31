#![cfg(feature = "testing")]

mod common;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Barrier;

use common::*;
use serde_json::Value;

#[test]
fn what_is_not_committed() {
    let w = world();
    let repo = w.repo("r");
    write(&repo, "改 過.txt", "a\nb\nc\n");
    write(&repo, "sub/gone.txt", "1\n2\n");
    write(&repo, "old name.txt", "1\n2\n3\n4\n5\n");
    write(&repo, ".gitignore", "*.log\n");
    commit_all(&repo);
    write(&repo, "改 過.txt", "a\nB\nc\nd\n");
    fs::remove_file(repo.join("sub/gone.txt")).unwrap();
    run(&repo, &["mv", "old name.txt", "sub/新 name.txt"]);
    write(&repo, "sub/新 name.txt", "1\n2\n3\n4\n5\n6\n");
    write(&repo, "new/deep/one.txt", "1\n2");
    write(&repo, "new/empty.txt", "");
    write(&repo, "x.log", "x");

    let expected = [
        "added new/deep/one.txt +2 -0",
        "added new/empty.txt +0 -0",
        "deleted sub/gone.txt +0 -2",
        "renamed sub/新 name.txt +1 -0 from old name.txt",
        "modified 改 過.txt +2 -1",
    ];
    let seen = w.changes(&repo);
    assert_eq!(files(&seen["uncommitted"]), expected);
    assert_eq!(seen["uncommitted"]["more"], 0);
    assert_eq!(seen["root"], s(&repo));
    assert_eq!(seen["branch"], "main");
    assert_eq!(seen["head"], run(&repo, &["rev-parse", "HEAD"])[..7]);
    assert_eq!(seen["fetchProblem"], Value::Null);

    let sub = repo.join("sub");
    w.follow(&sub);
    assert_eq!(w.changes(&sub), seen);
}

#[test]
fn the_settings_of_the_repo_change_nothing() {
    let w = world();
    let repo = w.repo("r");
    write(&repo, "sub/a.txt", "1\n\n2\n");
    write(&repo, "old.txt", "1\n2\n3\n");
    write(&repo, ".gitattributes", "*.txt diff=mine\n");
    commit_all(&repo);
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    commit_file(&repo, "b.txt", "1\n");
    write(&repo, "sub/a.txt", "1\n\n3\n");
    run(&repo, &["mv", "old.txt", "new.txt"]);
    let sub = repo.join("sub");
    w.follow(&sub);
    let read = || {
        let diff = |group, path, from| w.diff(&repo, group, path, from);
        [
            w.changes(&sub),
            diff("uncommitted", "sub/a.txt", None),
            diff("uncommitted", "new.txt", Some("old.txt")),
            diff("committed", "b.txt", None),
        ]
    };
    let before = read();
    assert_eq!(changed_rows(&before[1]), ["del 2", "add 3"]);

    let (program, ran) = leaves_a_file(w.tmp.path());
    for (name, value) in [
        ("diff.relative", "true"),
        ("color.ui", "always"),
        ("status.renames", "false"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.external", &program),
        ("diff.mine.textconv", &program),
        ("core.fsmonitor", &program),
    ] {
        run(&repo, &["config", name, value]);
    }
    assert_eq!(read(), before);
    assert!(!ran.exists());
    run(&repo, &["diff"]);
    assert!(ran.exists());
}

struct WatchedGit {
    path: PathBuf,
    log: PathBuf,
    gate: PathBuf,
}
fn watched_git(dir: &Path) -> WatchedGit {
    let at = |name: &str| dir.join(name);
    let slashed = |path: &Path| s(path).replace('\\', "/");
    let (log, gate, script) = (at("log"), at("gate"), at("watched.sh"));
    let real = slashed(&git());
    let text = format!(
        "case \"$3\" in --no-optional-locks) ;; *) exec '{real}' \"$@\" ;; esac\n\
         echo \"start $2\" >> '{log}'\n\
         while [ ! -e '{gate}' ]; do sleep 0.05; done\n\
         echo \"end $2\" >> '{log}'\n\
         echo \"fatal: run $$\" >&2\n\
         exit 1\n",
        log = slashed(&log),
        gate = slashed(&gate),
    );
    fs::write(&script, text).unwrap();
    let script = slashed(&script);
    let path = if cfg!(windows) {
        let git = git();
        let mut near = git.ancestors().map(|dir| dir.join("bin/sh.exe"));
        let sh = near.find(|sh| sh.is_file()).unwrap();
        let path = at("git.cmd");
        let text = format!("@\"{}\" \"{script}\" %*\r\n", s(&sh));
        fs::write(&path, text).unwrap();
        path
    } else {
        let path = at("git");
        fs::write(&path, format!("#!/bin/sh\nexec sh '{script}' \"$@\"\n")).unwrap();
        hub_platform::make_executable(&path).unwrap();
        path
    };
    WatchedGit { path, log, gate }
}

impl WatchedGit {
    fn events(&self) -> Vec<(bool, String)> {
        let log = fs::read_to_string(&self.log).unwrap_or_default();
        let events = log.lines().filter_map(|line| line.split_once(' '));
        events
            .map(|(what, folder)| (what == "start", folder.to_string()))
            .collect()
    }

    fn close(&self) {
        for file in [&self.log, &self.gate] {
            if file.exists() {
                fs::remove_file(file).unwrap();
            }
        }
    }

    fn started(&self) -> HashSet<String> {
        let events = self.events().into_iter();
        events.filter(|(start, _)| *start).map(|(_, f)| f).collect()
    }
}

#[test]
fn one_at_a_time_for_a_folder() {
    let bin = tempfile::tempdir().unwrap();
    let watched = watched_git(bin.path());
    let w = world_with(Hooks::default(), Some(watched.path.clone()));
    let repos: Vec<_> = (0..6).map(|i| w.repo(&format!("r{i}"))).collect();

    let ask_all = |folders: &[&PathBuf], busy: usize| -> Vec<String> {
        watched.close();
        let all_there = Barrier::new(folders.len() + 1);
        std::thread::scope(|scope| {
            let asked = folders.iter().map(|folder| {
                scope.spawn(|| {
                    all_there.wait();
                    w.get(&changes_path(folder)).body
                })
            });
            let asked: Vec<_> = asked.collect();
            all_there.wait();
            wait_until("git to start", || watched.started().len() == busy);
            assert_eq!(w.get("/api/git/changes").status, 400);
            fs::write(&watched.gate, "").unwrap();
            asked.into_iter().map(|a| a.join().unwrap()).collect()
        })
    };
    let answers = ask_all(&[&repos[0]; 5], 1);
    assert!(answers[0].contains("fatal: run "), "{}", answers[0]);
    assert_eq!(answers, vec![answers[0].clone(); 5]);
    assert_eq!(watched.events().len(), 2);

    let answers = ask_all(&repos.iter().collect::<Vec<_>>(), 4);
    assert_eq!(answers.iter().collect::<HashSet<_>>().len(), 6);
    let (mut running, mut most) = (0, 0);
    for (start, _) in watched.events() {
        running = if start { running + 1 } else { running - 1 };
        most = most.max(running);
    }
    assert_eq!((running, most), (0, 4));
}
