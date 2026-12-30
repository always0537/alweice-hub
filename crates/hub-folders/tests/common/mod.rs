#![allow(dead_code, unused_imports)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use hub_base::testing::*;
pub use hub_folders::testing::{commit, git, init, link, sh, worktree};
pub use hub_folders::{Deps, Folders, FoldersState, Follower, Hooks};

use hub_base::paths::PathRules;
use serde_json::{Value, json};

pub const FETCH: &str = "/api/git/fetch";

pub type TestCore = PartCore<FoldersState, Hooks>;

pub struct World {
    pub core: TestCore,
    pub cookie: String,
    pub folders: Arc<Folders>,
    pub tmp: tempfile::TempDir,
}

pub fn world() -> World {
    world_with(Hooks::default(), Some(git()))
}

pub fn world_with(hooks: Hooks, git: Option<PathBuf>) -> World {
    let made: Arc<Mutex<Option<Arc<Folders>>>> = Arc::default();
    let keep = made.clone();
    let core = PartCore::start(
        PathRules::new(hub_folders::rules()),
        hub_folders::testing::migrations(),
        hooks,
        move |env, hooks| {
            let folders = Folders::new(env.db.clone(), git.clone(), |_, _| {});
            *keep.lock().unwrap() = Some(folders.clone());
            let env = env.clone();
            Box::pin(async move {
                folders.set_poll(Duration::from_millis(50));
                folders.spawn();
                hub_folders::assemble(&env, Deps { folders }, hooks).await
            })
        },
    );
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    let folders = made.lock().unwrap().take().unwrap();
    World {
        core,
        cookie,
        folders,
        tmp: tempfile::tempdir().unwrap(),
    }
}

pub fn encoded(text: &str) -> String {
    let byte = |b: &u8| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => (*b as char).to_string(),
        _ => format!("%{b:02X}"),
    };
    text.as_bytes().iter().map(byte).collect()
}

pub fn changes_path(folder: &Path) -> String {
    format!("/api/git/changes?folder={}", encoded(s(folder)))
}

pub fn diff_path(root: &Path, group: &str, path: &str, from: Option<&str>) -> String {
    let (root, path) = (encoded(s(root)), encoded(path));
    let from = from.map_or(String::new(), |from| format!("&from={}", encoded(from)));
    format!("/api/git/diff?root={root}&group={group}&path={path}{from}")
}

impl World {
    pub fn at(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    pub fn follow(&self, folder: &Path) {
        let follower = Follower::Session(s(folder).to_string());
        self.folders.track(&follower, folder);
    }
    pub fn repo(&self, name: &str) -> PathBuf {
        let repo = self.at(name);
        init(&repo);
        set_up(&repo);
        commit(&repo);
        self.follow(&repo);
        repo
    }
    pub fn pushed_repo(&self, name: &str) -> PathBuf {
        let repo = self.repo(name);
        self.add_remote(&repo, "origin");
        run(&repo, &["push", "-q", "-u", "origin", "main"]);
        repo
    }

    pub fn add_remote(&self, repo: &Path, remote: &str) -> PathBuf {
        let bare = PathBuf::from(format!("{}-{remote}.git", s(repo)));
        sh(&["init", "-q", "--bare", "-b", "main", s(&bare)]);
        run(repo, &["remote", "add", remote, s(&bare)]);
        bare
    }

    pub fn get(&self, path: &str) -> Resp {
        browser(&self.core, &self.cookie, "GET", path, None)
    }

    pub fn changes(&self, folder: &Path) -> Value {
        let r = self.get(&changes_path(folder));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    pub fn post_fetch(&self, folder: &Path) -> Resp {
        let body = json!({ "folder": folder }).to_string();
        browser(&self.core, &self.cookie, "POST", FETCH, Some(&body))
    }

    pub fn fetch(&self, folder: &Path) -> Value {
        let r = self.post_fetch(folder);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    pub fn diff(&self, root: &Path, group: &str, path: &str, from: Option<&str>) -> Value {
        let r = self.get(&diff_path(root, group, path, from));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }
}

pub fn changed_rows(diff: &Value) -> Vec<String> {
    let rows = diff["rows"].as_array().unwrap().iter();
    let rows = rows.map(|row| (row["kind"].as_str().unwrap(), row["text"].as_str().unwrap()));
    rows.filter(|(kind, _)| ["add", "del"].contains(kind))
        .map(|(kind, text)| format!("{kind} {text}"))
        .collect()
}

pub fn state_of(repo: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let kept = files_under(repo).into_iter();
    let kept = kept.filter(|path| !path.starts_with(repo.join(".git/objects")));
    kept.map(|path| (path.clone(), fs::read(&path).unwrap()))
        .collect()
}

pub fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub fn run(repo: &Path, args: &[&str]) -> String {
    sh(&[&["-C", s(repo)], args].concat())
}
pub fn set_up(repo: &Path) {
    let settings = "[user]\n name = test\n email = me@example.com\n\
                    [commit]\n gpgSign = false\n\
                    [core]\n autocrlf = false\n hooksPath = no-hooks\n";
    let config = run(
        repo,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "config",
        ],
    );
    let mut config = fs::OpenOptions::new().append(true).open(config).unwrap();
    config.write_all(settings.as_bytes()).unwrap();
}

pub fn write(repo: &Path, name: &str, text: impl AsRef<[u8]>) {
    let path = repo.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn commit_all(repo: &Path) -> String {
    run(repo, &["add", "--all"]);
    run(repo, &["commit", "-q", "--allow-empty", "-m", "x"]);
    run(repo, &["rev-parse", "HEAD"])
}

pub fn commit_file(repo: &Path, name: &str, text: &str) -> String {
    write(repo, name, text);
    commit_all(repo)
}
pub fn files(group: &Value) -> Vec<String> {
    let files = group["files"].as_array().unwrap().iter();
    files
        .map(|file| {
            let from = file["from"].as_str();
            let from = from.map_or(String::new(), |from| format!(" from {from}"));
            format!(
                "{} {} +{} -{}{from}",
                file["status"].as_str().unwrap(),
                file["path"].as_str().unwrap(),
                file["added"],
                file["removed"]
            )
        })
        .collect()
}
pub fn leaves_a_file(dir: &Path) -> (String, PathBuf) {
    let ran = dir.join("it-ran");
    let program = format!("echo x >> '{}'; true", s(&ran).replace('\\', "/"));
    (program, ran)
}
