#![allow(dead_code, unused_imports)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use hub_base::testing::*;
pub use hub_folders::testing::{
    as_git_spells, changed_rows, changes_path, commit, commit_all, commit_file, diff_path, encoded,
    files, git, init, junction, link, run, s, set_up, sh, state_of, worktree, write,
};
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

const LESS_THAN_THE_CLIENT_WAITS: Duration = Duration::from_secs(18);

pub fn world_with(mut hooks: Hooks, git: Option<PathBuf>) -> World {
    hooks.time_limit.get_or_insert(LESS_THAN_THE_CLIENT_WAITS);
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

impl World {
    pub fn at(&self, name: &str) -> PathBuf {
        as_git_spells(self.tmp.path()).join(name)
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

pub fn leaves_a_file(dir: &Path) -> (String, PathBuf) {
    let ran = dir.join("it-ran");
    let program = format!("echo x >> '{}'; true", s(&ran).replace('\\', "/"));
    (program, ran)
}
