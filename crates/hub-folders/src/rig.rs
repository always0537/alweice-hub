use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hub_base::bus::Bus;
use hub_base::clock::ManualClock;
use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_base::testing::START;
use hub_base::{AuthState, BaseHooks, CoreConfig, Db, PartEnv};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::diff::{Asked, GroupName};
use crate::reader::{Deadline, Reader};
use crate::testing::{add_settings, as_git_spells, commit, git, init, run, set_up};
use crate::{Folders, FoldersState, Hooks, store};

const LONG_ENOUGH: Duration = Duration::from_secs(60);

pub(crate) struct Rig {
    tmp: tempfile::TempDir,
    pub clock: Arc<ManualClock>,
    pub folders: Arc<Folders>,
    pub state: FoldersState,
}

impl Rig {
    pub(crate) fn new() -> Rig {
        Rig::with_git(Some(git()))
    }

    pub(crate) fn with_git(git: Option<PathBuf>) -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        std::fs::create_dir(&data_dir).unwrap();
        let clock = Arc::new(ManualClock::new(START));
        let db = Db::new(store::open(&data_dir).unwrap());
        let log = Log::new(&data_dir);
        let config = CoreConfig {
            home: None,
            data_dir,
            clock: clock.clone(),
            token: String::new(),
            proxy_origins: Vec::new(),
            askpass_exe: PathBuf::new(),
            computer_name: String::new(),
            search_path: None,
        };
        let base = BaseHooks::default();
        let env = PartEnv {
            auth: AuthState::new(0, config.clone(), db.clone(), log.clone(), base.clone()),
            config,
            db: db.clone(),
            clock: clock.clone(),
            log,
            bus: Arc::new(Bus::new()),
            closing: watch::channel(false).1,
            stop_requested: Arc::new(watch::channel(false).0),
            hooks: base,
        };
        let folders = Folders::new(db, git, |_, _| {});
        let mut state = FoldersState::new(&env, folders.clone(), &Hooks::default());
        state.limits.time = LONG_ENOUGH;
        Rig {
            tmp,
            clock,
            folders,
            state,
        }
    }

    pub(crate) fn at(&self, name: &str) -> PathBuf {
        as_git_spells(self.tmp.path()).join(name)
    }

    pub(crate) fn repo(&self) -> PathBuf {
        let repo = self.at("r");
        init(&repo);
        set_up(&repo);
        commit(&repo);
        repo
    }

    pub(crate) fn pushed_repo(&self) -> PathBuf {
        let repo = self.repo();
        add_own_remote(&repo, "origin");
        add_settings(
            &repo,
            "[branch \"main\"]\n remote = origin\n merge = refs/heads/main\n",
        );
        pushed(&repo, "HEAD", "origin/main");
        repo
    }

    pub(crate) async fn reader(&self, repo: &Path) -> Reader {
        let deadline = Deadline::after(LONG_ENOUGH);
        let reader = Reader::new(git(), repo.to_path_buf(), deadline, 8 * 1024 * 1024);
        reader.await.unwrap()
    }

    pub(crate) async fn changes(&self, folder: &Path) -> Value {
        json!(Box::pin(self.state.changes(folder)).await.unwrap())
    }

    pub(crate) async fn fetch(&self, folder: &Path) -> Option<String> {
        Box::pin(self.state.fetch(folder)).await.unwrap()
    }

    pub(crate) async fn unreadable(&self, folder: &Path) -> String {
        let e: ApiError = self.state.changes(folder).await.unwrap_err();
        assert_eq!((e.status.as_u16(), e.code), (424, "GIT_UNREADABLE"));
        e.message
    }

    pub(crate) async fn uncommitted(&self, root: &Path, path: &str) -> Value {
        self.diff(root, GroupName::Uncommitted, path).await
    }

    pub(crate) async fn diff(&self, root: &Path, group: GroupName, path: &str) -> Value {
        let path = path.to_string();
        let asked = Asked { group, path };
        json!(self.state.diff(root.to_path_buf(), &asked).await.unwrap())
    }
}

pub(crate) fn add_own_remote(repo: &Path, name: &str) {
    let fetch = format!("+refs/heads/*:refs/remotes/{name}/*");
    let settings = format!("[remote \"{name}\"]\n url = .\n fetch = {fetch}\n");
    add_settings(repo, &settings);
}

pub(crate) fn pushed(repo: &Path, commit: &str, to: &str) {
    run(repo, &["update-ref", &format!("refs/remotes/{to}"), commit]);
}

pub(crate) fn unpushed(changes: &Value) -> (Option<u64>, Option<u64>) {
    (changes["ahead"].as_u64(), changes["behind"].as_u64())
}

pub(crate) fn merge_fails(repo: &Path, args: &[&str]) {
    let args = [&["-C", repo.to_str().unwrap()], args].concat();
    let done = std::process::Command::new(git()).args(args).output();
    assert!(!done.unwrap().status.success());
}

pub(crate) fn add_submodule(repo: &Path, name: &str, commit: &str) {
    std::fs::create_dir_all(repo.join(name)).unwrap();
    let entry = format!("160000,{commit},{name}");
    run(repo, &["update-index", "--add", "--cacheinfo", &entry]);
}
