//! For the tests of the plugins (PRD-53): marketplaces as Git repositories on this machine, and
//! a git that waits.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hub_agent::plugins::Marker;
use hub_core::plugins::inspect::inspect;
use hub_core::plugins::market::{Entry, Source};
use hub_core::plugins::package;
use serde_json::Value;

use super::TestCore;

/// The machine's git (CI has one).
pub fn git() -> PathBuf {
    hub_platform::find_executable("git", std::env::var_os("PATH").as_deref())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

/// Runs git in `dir`; its first line of output. Fails the test when git fails.
pub fn sh(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(git());
    cmd.arg("-C").arg(dir);
    cmd.args([
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
    ]);
    cmd.args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]);
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        cmd.env_remove(var);
    }
    let out = cmd.args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().unwrap_or("").trim().to_string()
}

pub fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A repository that can be downloaded.
pub struct Repo {
    pub dir: PathBuf,
}

impl Repo {
    /// A new one called `name` beside the core's folders, with `files` in its only commit.
    pub fn new(c: &TestCore, name: &str, files: &[(&str, &str)]) -> Repo {
        let dir = c.dir.path().join("repos").join(name);
        fs::create_dir_all(&dir).unwrap();
        sh(&dir, &["init", "-q", "-b", "main"]);
        let repo = Repo { dir };
        repo.commit(files);
        repo
    }

    /// One with this `marketplace.json`, and `files`.
    pub fn market(c: &TestCore, name: &str, json: &Value, files: &[(&str, &str)]) -> Repo {
        let repo = Repo::new(c, name, files);
        repo.offer(json);
        repo
    }

    /// Commits another `marketplace.json`; the commit's id.
    pub fn offer(&self, json: &Value) -> String {
        self.commit(&[(".claude-plugin/marketplace.json", &json.to_string())])
    }

    /// Writes `files` and commits all there is; the commit's id.
    pub fn commit(&self, files: &[(&str, &str)]) -> String {
        for (rel, text) in files {
            write(&self.dir, rel, text);
        }
        sh(&self.dir, &["add", "--all"]);
        let commit = ["commit", "-q", "--no-verify", "--allow-empty", "-m", "x"];
        sh(&self.dir, &commit);
        sh(&self.dir, &["rev-parse", "HEAD"])
    }

    pub fn url(&self) -> String {
        file_url(&self.dir)
    }
}

pub fn file_url(path: &Path) -> String {
    let path = path.to_str().unwrap().replace('\\', "/");
    format!("file:///{}", path.trim_start_matches('/'))
}

/// A git that waits for the file `gate`, and then is the machine's.
pub fn waiting_git(c: &TestCore, gate: &Path) -> PathBuf {
    let dir = c.dir.path().join("waiting-git");
    fs::create_dir_all(&dir).unwrap();
    let (gate, git) = (gate.display(), git());
    let git = git.display();
    #[cfg(windows)]
    let (name, script) = (
        "git.cmd",
        format!(
            "@echo off\r\n:wait\r\nif exist \"{gate}\" goto run\r\n\
             ping -n 2 127.0.0.1 >nul\r\ngoto wait\r\n\
             :run\r\n\"{git}\" %*\r\nexit /b %errorlevel%\r\n"
        ),
    );
    #[cfg(unix)]
    let (name, script) = (
        "git",
        format!("#!/bin/sh\nwhile [ ! -e '{gate}' ]; do sleep 0.1; done\nexec '{git}' \"$@\"\n"),
    );
    let path = dir.join(name);
    fs::write(&path, script).unwrap();
    hub_platform::make_executable(&path).unwrap();
    path
}

pub fn store(c: &TestCore) -> PathBuf {
    c.data_dir().join("plugins").join("store")
}

/// Puts the plugin `name` of the marketplace with the id `marketplace` in the core's store, as
/// installing it does, with `files`.
pub fn install(c: &TestCore, marketplace: &str, name: &str, files: &[(&str, &str)]) {
    let dir = c.dir.path().join("packed").join(name);
    for (rel, text) in files {
        write(&dir, rel, text);
    }
    let entry = Entry {
        name: name.to_string(),
        description: None,
        version: None,
        source: Source::Path(String::new()),
        overrides: Default::default(),
    };
    let found = inspect(&dir, &entry).unwrap();
    let marker = Marker {
        plugin: name.to_string(),
        marketplace: marketplace.to_string(),
        marketplace_name: "qa".to_string(),
        commit: "2de00883bd2be8b8578b46ab09baf2c8731376de".to_string(),
        packed_at: "2026-12-25T00:00:00Z".to_string(),
        hub: "01JHUB".to_string(),
    };
    package::package(&dir, &entry, &found, &store(c), "alweice-hub-test", &marker).unwrap();
}
