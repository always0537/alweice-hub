use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use hub_base::store::Migration;
use hub_base::testing::files_under;
use serde_json::Value;

use crate::probe::CLEARED_VARS;

pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

/// A Windows junction needs no right, unlike a symbolic link, but cannot lead to a file.
pub fn link(target: &Path, at: &Path) -> bool {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::Unsupported && target.is_dir() => {
            junction(target, at);
            true
        }
        Err(e) if e.kind() == ErrorKind::Unsupported => {
            eprintln!("skipped: cannot make links here: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

pub fn as_git_spells(folder: &Path) -> PathBuf {
    let real = fs::canonicalize(folder).unwrap();
    hub_platform::normalize_dir(&real.to_string_lossy(), Path::new("/")).unwrap()
}

pub fn junction(target: &Path, at: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .args([at, target].map(|path| path.to_string_lossy().replace('/', "\\")))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

pub fn git() -> PathBuf {
    hub_platform::find_executable("git", std::env::var_os("PATH").as_deref())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

pub fn sh(args: &[&str]) -> String {
    let mut cmd = std::process::Command::new(git());
    cmd.args(args);
    for var in CLEARED_VARS {
        cmd.env_remove(var);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

pub fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub fn init(dir: &Path) {
    sh(&["init", "-q", "-b", "main", s(dir)]);
}

pub fn commit(dir: &Path) {
    sh(&[
        "-C",
        s(dir),
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "--no-verify",
        "--allow-empty",
        "-m",
        "init",
    ]);
}

pub fn repo(dir: &Path) {
    init(dir);
    commit(dir);
}

pub fn worktree(main: &Path, path: &Path, branch: &str) {
    sh(&[
        "-C",
        s(main),
        "worktree",
        "add",
        "-q",
        s(path),
        "-b",
        branch,
    ]);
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

pub fn assert_asks_nobody(command: impl Fn(bool) -> tokio::process::Command) {
    for (ssh_is_set, ssh) in [(false, Some("ssh -o BatchMode=yes")), (true, None)] {
        let cmd = command(ssh_is_set);
        for (name, value) in [
            ("GIT_TERMINAL_PROMPT", Some("0")),
            ("GCM_INTERACTIVE", Some("never")),
            ("GIT_ASKPASS", Some("")),
            ("SSH_ASKPASS", Some("")),
            ("SSH_ASKPASS_REQUIRE", Some("never")),
            ("GIT_SSH_COMMAND", ssh),
        ] {
            let mut envs = cmd.as_std().get_envs();
            let set = envs.find(|(set, _)| set.eq_ignore_ascii_case(name));
            let set = set.and_then(|(_, value)| value?.to_str());
            assert_eq!(set, value, "{name}");
        }
    }
}

pub fn run(repo: &Path, args: &[&str]) -> String {
    sh(&[&["-C", s(repo)], args].concat())
}

pub fn set_up(repo: &Path) {
    let settings = "[user]\n name = test\n email = me@example.com\n\
                    [commit]\n gpgSign = false\n\
                    [core]\n autocrlf = false\n fileMode = false\n hooksPath = no-hooks\n";
    add_settings(repo, settings);
}

pub fn add_settings(repo: &Path, settings: &str) {
    let usual = repo.join(".git").join("config");
    let config = if usual.is_file() {
        usual
    } else {
        let path = "--path-format=absolute";
        run(repo, &["rev-parse", path, "--git-path", "config"]).into()
    };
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
