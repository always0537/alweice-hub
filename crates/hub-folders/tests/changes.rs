#![cfg(feature = "testing")]

mod common;

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::time::Duration;

use common::*;
use hub_platform::testing::{CliScript, write_failing_cli, write_recording_cli};
use serde_json::{Value, json};

const NONE: [&str; 0] = [];

fn unpushed(changes: &Value) -> (Option<u64>, Option<u64>) {
    (changes["ahead"].as_u64(), changes["behind"].as_u64())
}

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
fn both_groups_have_it() {
    let w = world();
    let repo = w.repo("r");
    commit_file(&repo, "a.txt", "1\n");
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    commit_file(&repo, "a.txt", "1\n2\n");
    write(&repo, "a.txt", "1\n2\n3\n4\n");
    let seen = w.changes(&repo);
    assert_eq!(files(&seen["committed"]), ["modified a.txt +1 -0"]);
    assert_eq!(files(&seen["uncommitted"]), ["modified a.txt +2 -0"]);
}

#[test]
fn what_the_branch_committed() {
    let w = world();
    let repo = w.pushed_repo("r");
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    commit_file(&repo, "mine.txt", "1\n");
    run(&repo, &["checkout", "-q", "main"]);
    commit_file(&repo, "theirs.txt", "1\n");
    run(&repo, &["push", "-q", "origin", "main"]);
    run(&repo, &["checkout", "-q", "fix"]);
    let seen = w.changes(&repo);
    assert_eq!(files(&seen["committed"]), ["added mine.txt +1 -0"]);
    assert_eq!(files(&seen["uncommitted"]), NONE);
    assert_eq!(seen["target"], "main");
}

#[test]
fn on_the_main_branch() {
    let w = world();
    let repo = w.pushed_repo("r");
    commit_file(&repo, "a.txt", "1\n");
    commit_file(&repo, "b.txt", "1\n");
    let seen = w.changes(&repo);
    let two = ["added a.txt +1 -0", "added b.txt +1 -0"];
    assert_eq!(files(&seen["committed"]), two);
    assert_eq!(unpushed(&seen), (Some(2), Some(0)));

    let alone = w.repo("alone");
    commit_file(&alone, "a.txt", "1\n");
    let seen = w.changes(&alone);
    assert_eq!(seen["target"], "main");
    assert_eq!(seen["committed"], Value::Null);
}

#[test]
fn odd_files() {
    let w = world();
    let repo = w.repo("r");
    for name in [
        "staged-and-more",
        "back-again",
        "both",
        "to-link",
        "cached",
        "they-deleted",
    ] {
        write(&repo, name, "1\n");
    }
    write(&repo, "moved", "1\n2\n3\n");
    write(&repo, "binary", b"\0one");
    let inner = w.at("inner");
    init(&inner);
    set_up(&inner);
    commit(&inner);
    let allow = ["-c", "protocol.file.allow=always"];
    let add = ["submodule", "--quiet", "add", s(&inner), "module"];
    run(&repo, &[&allow[..], &add].concat());
    commit_all(&repo);

    run(&repo, &["checkout", "-q", "-b", "other"]);
    fs::remove_file(repo.join("they-deleted")).unwrap();
    commit_file(&repo, "both", "theirs\n");
    run(&repo, &["checkout", "-q", "main"]);
    write(&repo, "they-deleted", "ours\n");
    commit_file(&repo, "both", "ours\n");
    let git_dir = ["-C", s(&repo)];
    let merge = [&git_dir[..], &["merge", "-q", "other"]].concat();
    let merged = std::process::Command::new(git()).args(merge).output();
    assert!(!merged.unwrap().status.success());

    write(&repo, "staged-and-more", "1\n2\n");
    write(&repo, "back-again", "2\n");
    write(&repo, "added-and-gone", "1\n");
    run(
        &repo,
        &["add", "staged-and-more", "back-again", "added-and-gone"],
    );
    write(&repo, "staged-and-more", "1\n2\n3\n");
    write(&repo, "back-again", "1\n");
    fs::remove_file(repo.join("added-and-gone")).unwrap();
    let target = w.at("to-link-target");
    fs::write(&target, "to-link").unwrap();
    let blob = run(&repo, &["hash-object", "-w", s(&target)]);
    let as_link = format!("120000,{blob},to-link");
    run(&repo, &["update-index", "--cacheinfo", &as_link]);
    fs::remove_file(repo.join("to-link")).unwrap();
    let linked = link(&repo.join("both"), &repo.join("to-link"));
    run(&repo, &["rm", "-q", "--cached", "cached"]);
    fs::rename(repo.join("moved"), repo.join("moved-by-hand")).unwrap();
    run(&repo, &["add", "moved-by-hand"]);
    set_up(&repo.join("module"));
    commit(&repo.join("module"));
    write(&repo, "binary", b"\0two");
    write(&repo, "large", "x\n".repeat(600_000));
    let nested = repo.join("nested");
    init(&nested);

    let seen = w.changes(&repo);
    let mut expected = vec![
        "modified binary +null -null",
        "modified both +4 -0",
        "deleted cached +0 -1",
        "added large +null -null",
        "modified module +null -null",
        "renamed moved-by-hand +0 -0 from moved",
        "added nested +null -null",
        "modified staged-and-more +2 -0",
        "modified they-deleted +0 -0",
    ];
    if linked {
        expected.push("modified to-link +1 -1");
    }
    let uncommitted = files(&seen["uncommitted"]);
    let uncommitted: Vec<_> = uncommitted
        .iter()
        .filter(|file| linked || !file.contains("to-link"))
        .collect();
    assert_eq!(uncommitted, expected);
}

#[test]
fn odd_repos() {
    let w = world();
    let empty = w.at("empty");
    init(&empty);
    set_up(&empty);
    write(&empty, "staged.txt", "1\n");
    run(&empty, &["add", "staged.txt"]);
    write(&empty, "new.txt", "1\n2\n");
    w.follow(&empty);
    let seen = w.changes(&empty);
    let both = ["added new.txt +2 -0", "added staged.txt +1 -0"];
    assert_eq!(files(&seen["uncommitted"]), both);
    for field in ["committed", "ahead", "behind", "head"] {
        assert_eq!(seen[field], Value::Null, "{field}");
    }

    let repo = w.pushed_repo("r");
    let first = commit_file(&repo, "a.txt", "1\n");
    let tree = w.at("tree");
    worktree(&repo, &tree, "fix");
    write(&tree, "only-here.txt", "1\n");
    w.follow(&tree);
    let seen = w.changes(&tree);
    assert_eq!(files(&seen["uncommitted"]), ["added only-here.txt +1 -0"]);
    assert_eq!(
        (&seen["branch"], &seen["root"]),
        (&json!("fix"), &json!(tree))
    );
    assert_eq!(files(&w.changes(&repo)["uncommitted"]), NONE);

    run(&repo, &["checkout", "-q", "--detach"]);
    let seen = w.changes(&repo);
    assert_eq!(seen["branch"], Value::Null);
    assert_eq!(seen["head"], first[..7]);
    assert_eq!(unpushed(&seen), (None, None));
    assert_eq!(files(&seen["committed"]), ["added a.txt +1 -0"]);

    commit_file(&tree, "a.txt", "here\n");
    run(&repo, &["checkout", "-q", "main"]);
    commit_file(&repo, "a.txt", "there\n");
    let rebase = ["-C", s(&tree), "rebase", "-q", "main"];
    let rebased = std::process::Command::new(git()).args(rebase).output();
    assert!(!rebased.unwrap().status.success());
    let seen = w.changes(&tree);
    assert_eq!(seen["branch"], Value::Null);
    let conflict = files(&seen["uncommitted"]);
    assert!(conflict[0].starts_with("modified a.txt "), "{conflict:?}");
}

#[test]
fn ahead_and_behind() {
    let w = world();
    let repo = w.pushed_repo("r");
    let ahead_and_behind = || unpushed(&w.changes(&repo));

    run(
        &repo,
        &["checkout", "-q", "-b", "fix", "--track", "origin/main"],
    );
    commit_file(&repo, "1.txt", "1\n");
    assert_eq!(ahead_and_behind(), (Some(1), None), "its upstream is main");

    run(&repo, &["push", "-q", "origin", "fix"]);
    commit_file(&repo, "2.txt", "1\n");
    commit_file(&repo, "3.txt", "1\n");
    assert_eq!(ahead_and_behind(), (Some(2), Some(0)), "pushed without -u");

    run(
        &repo,
        &["push", "-q", "origin", "HEAD~1:refs/heads/elsewhere"],
    );
    run(
        &repo,
        &["branch", "-q", "--set-upstream-to=origin/elsewhere"],
    );
    run(&repo, &["reset", "-q", "--hard", "HEAD~2"]);
    commit_file(&repo, "4.txt", "1\n");
    assert_eq!(ahead_and_behind(), (Some(1), Some(1)), "an upstream");

    run(&repo, &["checkout", "-q", "-b", "never", "main"]);
    commit_file(&repo, "5.txt", "1\n");
    assert_eq!(ahead_and_behind(), (Some(1), None), "never pushed");

    run(&repo, &["push", "-q", "-u", "origin", "never"]);
    assert_eq!(ahead_and_behind(), (Some(0), Some(0)));
    run(&repo, &["update-ref", "-d", "refs/remotes/origin/never"]);
    assert_eq!(ahead_and_behind(), (Some(1), None), "its record is gone");
}

#[test]
fn remotes_and_the_main_branch() {
    let w = world();
    for main in ["main", "master"] {
        let repo = w.repo(main);
        run(&repo, &["branch", "-q", "-m", main]);
        run(&repo, &["checkout", "-q", "-b", "fix"]);
        commit_file(&repo, "a.txt", "1\n");
        let seen = w.changes(&repo);
        assert_eq!(seen["target"], main);
        assert_eq!(files(&seen["committed"]), ["added a.txt +1 -0"]);
        assert_eq!(unpushed(&seen), (Some(1), None));
    }

    let repo = w.repo("r");
    w.add_remote(&repo, "company");
    run(&repo, &["push", "-q", "company", "main:trunk", "main:main"]);
    commit_file(&repo, "a.txt", "1\n");
    run(&repo, &["checkout", "-q", "-b", "fix"]);
    assert_eq!(w.changes(&repo)["target"], "main");
    run(&repo, &["remote", "set-head", "company", "trunk"]);
    let seen = w.changes(&repo);
    assert_eq!(seen["target"], "trunk");
    assert_eq!(files(&seen["committed"]), ["added a.txt +1 -0"]);

    let odd = w.repo("odd");
    run(&odd, &["branch", "-q", "-m", "work"]);
    let seen = w.changes(&odd);
    for field in ["target", "committed", "ahead", "behind"] {
        assert_eq!(seen[field], Value::Null, "{field}");
    }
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
#[test]
fn a_copy_is_a_new_file() {
    let w = world();
    let repo = w.repo("r");
    let old = "1\n2\n3\n4\n5\n6\n";
    commit_file(&repo, "a.txt", old);
    write(&repo, "a.txt", format!("{old}7\n"));
    write(&repo, "b.txt", old);
    run(&repo, &["add", "a.txt", "b.txt"]);
    for setting in ["diff.renames", "status.renames"] {
        run(&repo, &["config", setting, "copies"]);
        let listed = files(&w.changes(&repo)["uncommitted"]);
        let expected = ["modified a.txt +1 -0", "added b.txt +6 -0"];
        assert_eq!(listed, expected, "{setting}");
        let copy = w.diff(&repo, "uncommitted", "b.txt", None);
        assert_eq!(copy["status"], "added", "{setting}");
        run(&repo, &["config", "--unset", setting]);
    }
}

#[test]
fn a_file_is_moved_to_one_place_only() {
    let w = world();
    let repo = w.repo("r");
    let lines = |numbers: std::ops::Range<u32>| -> String {
        numbers.map(|number| format!("{number}\n")).collect()
    };
    commit_file(&repo, "old", &lines(0..20));
    run(&repo, &["mv", "old", "changed"]);
    write(&repo, "same", lines(0..20));
    run(&repo, &["add", "same"]);
    write(&repo, "changed", lines(0..14) + &lines(50..56));
    let listed = files(&w.changes(&repo)["uncommitted"]);
    let expected = ["added changed +20 -0", "renamed same +0 -0 from old"];
    assert_eq!(listed, expected);
    let changed = w.diff(&repo, "uncommitted", "changed", None);
    assert_eq!(changed["status"], "added");
    assert_eq!(changed_rows(&changed).len(), 20);
}

#[test]
fn the_list_is_that_of_git_whatever_is_moved_where() {
    let w = world();
    let text = |seed: usize| -> String { (0..12).map(|i| format!("{seed} {i}\n")).collect() };
    let by_hand = |repo: &Path, from: &str, to: &str| {
        fs::rename(repo.join(from), repo.join(to)).unwrap();
    };
    let staged = |repo: &Path, from: &str, to: &str| {
        run(repo, &["mv", "-f", from, to]);
    };
    type Moves<'a> = &'a dyn Fn(&Path);
    let cases: [(&str, Moves); 4] = [
        ("replaced", &|r| {
            staged(r, "a", "x");
            by_hand(r, "c", "x");
        }),
        ("moved-on", &|r| {
            by_hand(r, "a", "b");
            staged(r, "b", "d");
        }),
        ("swapped", &|r| {
            staged(r, "a", "x");
            staged(r, "b", "a");
            by_hand(r, "x", "b");
        }),
        ("rewritten", &|r| {
            staged(r, "a", "x");
            write(r, "x", text(9));
        }),
    ];
    for (name, moves) in cases {
        let repo = w.repo(name);
        for (seed, file) in ["a", "b", "c"].iter().enumerate() {
            write(&repo, file, text(seed));
        }
        commit_all(&repo);
        moves(&repo);
        let listed = files(&w.changes(&repo)["uncommitted"]);
        let listed: BTreeSet<_> = listed
            .iter()
            .map(|file| {
                let words: Vec<_> = file.split(' ').collect();
                let from = words
                    .get(5)
                    .map_or(String::new(), |from| format!("{from}>"));
                format!("{} {from}{}", words[0][..1].to_uppercase(), words[1])
            })
            .collect();
        let args = ["-C", s(&repo), "diff", "-M", "--name-status", "HEAD"];
        let told = std::process::Command::new(git()).args(args).output();
        let told = String::from_utf8(told.unwrap().stdout).unwrap();
        let mut expected: BTreeSet<_> = told
            .lines()
            .map(|line| {
                let words: Vec<_> = line.split('\t').collect();
                format!("{} {}", &words[0][..1], words[1..].join(">"))
            })
            .collect();
        let untracked = ["-C", s(&repo), "ls-files", "--others"];
        let others = std::process::Command::new(git()).args(untracked).output();
        let others = String::from_utf8(others.unwrap().stdout).unwrap();
        for path in others.lines() {
            let is_out_of_the_index_only = expected.contains(&format!("D {path}"));
            if !is_out_of_the_index_only {
                expected.insert(format!("A {path}"));
            }
        }
        assert_eq!(listed, expected, "{name}");
    }
}

#[test]
fn reading_changes_nothing() {
    let w = world();
    let repo = w.pushed_repo("r");
    commit_file(&repo, "a.txt", "1\n");
    commit_file(&repo, "b.txt", "1\n");
    write(&repo, "a.txt", "2\n");
    hub_platform::set_modified(&repo.join("b.txt"), 1_600_000_000_000).unwrap();
    write(&repo, "new.txt", "1\n");
    let before = state_of(&repo);
    w.changes(&repo);
    for (group, path) in [
        ("uncommitted", "a.txt"),
        ("uncommitted", "b.txt"),
        ("uncommitted", "new.txt"),
        ("committed", "a.txt"),
    ] {
        w.diff(&repo, group, path, None);
    }
    assert_eq!(state_of(&repo), before);
    run(&repo, &["status"]);
    assert_ne!(state_of(&repo), before);
}

#[test]
fn more_than_is_listed() {
    let w = world();
    let repo = w.repo("r");
    for i in 0..501 {
        write(&repo, &format!("{i}.txt"), "");
    }
    let uncommitted = w.changes(&repo)["uncommitted"].take();
    assert_eq!(uncommitted["files"].as_array().unwrap().len(), 500);
    assert_eq!(uncommitted["more"], 1);

    let hooks = Hooks {
        output_limit: Some(400),
        ..Hooks::default()
    };
    let w = world_with(hooks, Some(git()));
    let repo = w.repo("r");
    for i in 0..100 {
        write(&repo, &format!("{i}.txt"), "");
    }
    let uncommitted = w.changes(&repo)["uncommitted"].take();
    let listed = uncommitted["files"].as_array().unwrap().len();
    assert!((1..100).contains(&listed), "{listed}");
    assert_eq!(uncommitted["more"], Value::Null);
}

#[test]
fn what_cannot_be_read() {
    let w = world();
    let unreadable = |w: &World, folder: &Path| {
        let r = w.get(&changes_path(folder));
        assert_eq!(
            (r.status, &*r.code()),
            (424, "GIT_UNREADABLE"),
            "{}",
            r.body
        );
        r.json()["error"]["message"].as_str().unwrap().to_string()
    };
    let repo = w.repo("r");
    w.changes(&repo);
    fs::write(repo.join(".git/config"), "[broken\n").unwrap();
    assert!(unreadable(&w, &repo).contains("bad config"));

    let plain = w.at("plain");
    fs::create_dir(&plain).unwrap();
    w.follow(&plain);
    let message = "This folder is not in a git repository.";
    assert_eq!(unreadable(&w, &plain), message);

    let gone = w.repo("gone");
    wait_until("the folder to go", || fs::remove_dir_all(&gone).is_ok());
    let r = w.get(&changes_path(&gone));
    assert_error(&r, 404, "FOLDER_NOT_FOUND", "Folder not found.");

    let bin = tempfile::tempdir().unwrap();
    let no_git = world_with(Hooks::default(), None);
    no_git.follow(bin.path());
    assert_eq!(unreadable(&no_git, bin.path()), "git not found");

    let refuses = write_failing_cli(bin.path(), "refuses", "fatal: no", 128).unwrap();
    let refused = world_with(Hooks::default(), Some(refuses));
    refused.follow(bin.path());
    assert_eq!(unreadable(&refused, bin.path()), "fatal: no");

    let stuck = CliScript {
        stay_after_eof: true,
        ..CliScript::default()
    };
    let stuck = write_recording_cli(bin.path(), "stuck", &stuck).unwrap();
    let hooks = Hooks {
        time_limit: Some(Duration::from_secs(1)),
        ..Hooks::default()
    };
    let slow = world_with(hooks, Some(stuck));
    slow.follow(bin.path());
    let message = "git did not answer within 1 seconds";
    assert_eq!(unreadable(&slow, bin.path()), message);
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
