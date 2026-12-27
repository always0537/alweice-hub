use std::fs;
use std::io::ErrorKind;

use super::*;
use crate::folders::probe::tests::{git, repo, sh, worktree};
use crate::plugins::folder::tests::link;

const FILE: &str = ".claude/settings.local.json";
const FOLDER: &str = ".agents/plugins/jira/";

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn set(all: &[&str]) -> BTreeSet<String> {
    all.iter().map(|text| text.to_string()).collect()
}

/// A repository that goes by no ignore file of this machine's user.
fn new_repo(root: &Path) {
    repo(root);
    sh(&["-C", s(root), "config", "core.excludesFile", "none"]);
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn excluded(root: &Path) -> String {
    match fs::read_to_string(root.join(".git/info/exclude")) {
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        text => text.unwrap(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracked_file_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("r");
    new_repo(&root);
    let git = git();
    let repo = Repo {
        git: &git,
        root: &root,
    };
    let asked = set(&[FILE, FOLDER, ".agents/plugins/wiki/", ".codex/config.toml"]);
    assert_eq!(repo.tracked(&asked).await, Ok(set(&[])));
    write(&root, FILE, "{}");
    write(&root, ".agents/plugins/jira/a/x y.md", "x");
    // Neither the same path nor in the folder.
    write(&root, ".agents/plugins/wiki2/x", "x");
    write(&root, "sub/.codex/config.toml", "x");
    assert_eq!(repo.tracked(&asked).await, Ok(set(&[])));
    sh(&["-C", s(&root), "add", "."]);
    assert_eq!(repo.tracked(&asked).await, Ok(set(&[FILE, FOLDER])));
    // The file is gone, but not for Git.
    fs::remove_file(root.join(FILE)).unwrap();
    assert_eq!(repo.tracked(&asked).await, Ok(set(&[FILE, FOLDER])));

    // Only where that is another file does the case of the letters count.
    let ignores_case = hub_platform::dir_key(Path::new("A")) == "a";
    let upper = set(&[".CLAUDE/settings.local.json"]);
    let expected = if ignores_case {
        upper.clone()
    } else {
        set(&[])
    };
    assert_eq!(repo.tracked(&upper).await, Ok(expected));

    let nowhere = Repo {
        git: &git,
        root: dir.path(),
    };
    assert!(nowhere.tracked(&asked).await.is_err());
    assert!(nowhere.exclude().await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn git_sees_nothing_new() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("r");
    new_repo(&root);
    let git = git();
    let repo = Repo {
        git: &git,
        root: &root,
    };
    let status = || sh(&["-C", s(&root), "status", "--porcelain"]);
    let exclude = repo.exclude().await.unwrap();
    // A last line without an end, and one of the user's that is like the Hub's.
    let own = "# mine\r\n/.claude/settings.local.json.old\n*.log";
    write(&root, ".git/info/exclude", own);
    let lines = set(&[&line_of(FILE), &line_of(FOLDER)]);
    assert_eq!(exclude.missing(lines.clone()), Ok(lines.clone()));
    exclude.change(&lines, &set(&[]), dir.path()).unwrap();
    let with = format!("{own}\n/{FOLDER}\n/{FILE}\n");
    assert_eq!(excluded(&root), with);
    assert_eq!(exclude.missing(lines.clone()), Ok(set(&[])));
    write(&root, FILE, "{}");
    write(&root, ".agents/plugins/jira/x", "x");
    assert_eq!(status(), "");
    exclude.change(&set(&[]), &lines, dir.path()).unwrap();
    assert_eq!(excluded(&root), format!("{own}\n"));
    assert_ne!(status(), "");
    // What is not there is not taken out.
    exclude.change(&set(&[]), &lines, dir.path()).unwrap();
    assert_eq!(excluded(&root), format!("{own}\n"));

    // Without the file, and from a worktree, whose is the same.
    fs::remove_dir_all(root.join(".git/info")).unwrap();
    let linked = dir.path().join("linked");
    worktree(&root, &linked, "x");
    let there = Repo {
        git: &git,
        root: &linked,
    };
    let exclude = there.exclude().await.unwrap();
    assert_eq!(exclude.missing(set(&["/x"])), Ok(set(&["/x"])));
    exclude
        .change(&set(&["/x"]), &set(&[]), dir.path())
        .unwrap();
    assert_eq!(excluded(&root), "/x\n");
}

#[test]
fn a_link_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    write(&outside, "exclude", "own\n");
    let git_dir = dir.path().join("r/.git");
    assert!(link(&outside, &git_dir.join("info")));
    let exclude = Exclude(git_dir);
    assert_eq!(exclude.missing(set(&["/x"])), Err(ProjectProblem::Link));
    let changed = exclude.change(&set(&["/x"]), &set(&["own"]), dir.path());
    assert_eq!(changed, Err(ProjectProblem::Link));
    assert_eq!(
        fs::read_to_string(outside.join("exclude")).unwrap(),
        "own\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_submodule_is_the_teams() {
    let dir = tempfile::tempdir().unwrap();
    let (root, inner) = (dir.path().join("r"), dir.path().join("inner"));
    new_repo(&root);
    new_repo(&inner);
    let allow = "protocol.file.allow=always";
    let add = ["submodule", "--quiet", "add", s(&inner), ".agents"];
    sh(&[&["-C", s(&root), "-c", allow][..], &add].concat());
    let git = git();
    let repo = Repo {
        git: &git,
        root: &root,
    };
    let in_it = [".agents/plugins.json", FOLDER];
    let asked = set(&[&in_it[..], &[FILE]].concat());
    assert_eq!(repo.tracked(&asked).await, Ok(set(&in_it)));
}

/// The project can name a program for Git to run.
#[tokio::test(flavor = "multi_thread")]
async fn runs_nothing_of_the_projects() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("r");
    new_repo(&root);
    let ran = dir.path().join("ran");
    let hook = format!("echo x > '{}'; false", s(&ran).replace('\\', "/"));
    sh(&["-C", s(&root), "config", "core.fsmonitor", &hook]);
    let git = git();
    let repo = Repo {
        git: &git,
        root: &root,
    };
    repo.tracked(&set(&[FILE])).await.unwrap();
    repo.exclude().await.unwrap();
    assert!(!ran.exists());
}
