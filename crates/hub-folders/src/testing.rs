use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use hub_base::store::Migration;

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

fn s(path: &Path) -> &str {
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
