use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::*;
use crate::alone::projects::{LOCAL, contents, key_of};
use crate::alone::{Alone, url_of};
use crate::folder::tests::link;
use crate::projects::NotSet;
use crate::testing::{SKILL, write};

#[test]
fn a_round_forgets_only_what_it_knew() {
    let syncing = Syncing::default();
    let codes = |code| vec![code];
    assert!(syncing.keep("old", "a", &codes("link")).is_empty());
    syncing.keep("both", "a", &codes("busy"));
    syncing.keep("both", "b", &codes("link"));
    let known = syncing.problems().clone();
    syncing.keep("new", "a", &codes("failed"));
    syncing.forget(&known, |project, kind| (project, kind) == ("both", "a"));
    let left: Problems = [
        (
            "both".to_string(),
            [("a".to_string(), codes("busy"))].into(),
        ),
        (
            "new".to_string(),
            [("a".to_string(), codes("failed"))].into(),
        ),
    ]
    .into();
    assert_eq!(*syncing.problems(), left);
    assert!(syncing.has_failed("new", "a"));
    assert!(!syncing.has_failed("both", "a"));
    assert_eq!(syncing.keep("both", "a", &Codes::new()), ["busy"]);
    assert_eq!(syncing.problems().len(), 1);
}

const CODEX: &str = ".codex/config.toml";
const NAMES: &str = ".agents/plugins.json";
const COPY: &str = ".agents/plugins/jira/skills/a/SKILL.md";
const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const OFF: Option<bool> = Some(false);

async fn turn_off(alone: &Alone, kinds: &[&str], root: &Path) {
    for kind in kinds {
        alone
            .switch_in_project(kind, &key_of(root), "jira", false)
            .await;
    }
}

async fn all_off(alone: &Alone, name: &str) -> PathBuf {
    let root = alone.new_repo(name);
    write(&root, "a.txt", "a");
    turn_off(alone, &KINDS, &root).await;
    alone.work_in(&[&root]).await;
    root
}

fn off_files(alone: &Alone) -> [(&'static str, String); 3] {
    let id = format!("jira@{}", alone.inner().market);
    let claude = json!({ "enabledPlugins": { &id: false } });
    [
        (LOCAL, format!("{claude:#}\n")),
        (CODEX, format!("[plugins.\"{id}\"]\nenabled = false\n")),
        (NAMES, format!("{:#}\n", json!({ "exclude": ["jira"] }))),
    ]
}

fn claude_on(alone: &Alone) -> String {
    off_files(alone)[0].1.replace("false", "true")
}

fn read_in(root: &Path, rel: &str) -> Option<String> {
    fs::read_to_string(root.join(rel)).ok()
}

fn is_all_off(alone: &Alone, root: &Path) -> bool {
    let mut files = off_files(alone).into_iter();
    files.all(|(file, text)| read_in(root, file) == Some(text))
}

fn hidden(root: &Path) -> Vec<String> {
    let text = read_in(root, ".git/info/exclude").unwrap_or_default();
    let lines = text.lines().filter(|line| line.starts_with('/'));
    lines.map(str::to_string).collect()
}

async fn round(alone: &Alone) {
    alone.projects.round().await.unwrap();
}

async fn left(alone: &Alone) -> Vec<(String, String)> {
    let rows = alone.db(|c| all(c)).await.into_iter();
    rows.map(|row| (row.kind, row.project)).collect()
}

async fn problems(alone: &Alone, root: &Path) -> Value {
    let mut listed = alone.listed().await.into_iter();
    let project = listed.find(|project| project["key"] == key_of(root));
    project.unwrap()["problems"].clone()
}

async fn set(alone: &Alone, root: &Path, kind: &str, on: Option<bool>) -> Codes {
    let codes = alone.set_in(root, kind, "jira", on).await;
    let codes = codes.unwrap_or_else(|_| panic!("{kind} is not set"));
    let shown = problems(alone, root).await[kind].clone();
    let expected = match codes.is_empty() {
        true => Value::Null,
        false => json!(codes),
    };
    assert_eq!(shown, expected);
    codes
}

fn is_woken(alone: &Alone) -> impl Future<Output = bool> {
    let wake = alone.inner().project_sync.wake.clone();
    async move {
        tokio::select! {
            biased;
            () = wake.notified() => true,
            () = std::future::ready(()) => false,
        }
    }
}

#[tokio::test]
async fn a_change_in_the_project_is_put_back() {
    let (alone, id) = Alone::with_projects(&KINDS).await;
    let root = all_off(&alone, "one").await;
    round(&alone).await;
    assert!(is_all_off(&alone, &root));
    write(&root, LOCAL, &claude_on(&alone));
    write(&root, CODEX, "");
    fs::remove_file(root.join(NAMES)).unwrap();
    is_woken(&alone).await;
    alone.look_and_rest().await;
    assert!(is_woken(&alone).await);
    round(&alone).await;
    assert!(is_all_off(&alone, &root));

    let key = key_of(&root);
    let on = alone.projects.replace("agy", &key, "jira", Some(true));
    assert_eq!(on.await, Ok(OFF));
    round(&alone).await;
    assert_eq!(read_in(&root, COPY).as_deref(), Some(SKILL));
    let newer = SKILL.replace("Do it.", "Do it well.");
    let files = [("jira/skills/a/SKILL.md", &*newer)];
    alone.git.commit(&url_of("qa"), &files);
    assert_eq!(alone.refresh(&id).await, None);
    is_woken(&alone).await;
    assert_eq!(alone.update_of("jira").await, None);
    alone.settled().await;
    assert!(is_woken(&alone).await);
    round(&alone).await;
    assert_eq!(read_in(&root, COPY), Some(newer));
    assert!(!root.join(NAMES).exists());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_tracked_file_is_left_alone() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = all_off(&alone, "one").await;
    let codex = off_files(&alone)[1].1.clone();
    for (file, text) in [(LOCAL, "{}"), (CODEX, &codex), (NAMES, "{}")] {
        write(&root, file, text);
    }
    alone.git.track(&root, &[LOCAL, CODEX, NAMES]);
    let before = contents(&root);
    round(&alone).await;
    let tracked = json!({ "claude": ["tracked"], "agy": ["tracked"], "codex": ["untrusted"] });
    assert_eq!(problems(&alone, &root).await, tracked);
    assert_eq!(contents(&root), before);
    assert!(hidden(&root).is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_folder_that_is_two_projects() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let folder = alone.new_dir("folder");
    let way = folder.with_file_name("way");
    assert!(link(&folder, &way));
    alone.work_in(&[&folder, &way]).await;
    assert!(set(&alone, &way, "claude", OFF).await.is_empty());
    let modified = || {
        let there = fs::metadata(folder.join(LOCAL)).unwrap();
        there.modified().unwrap()
    };
    let before = modified();
    round(&alone).await;
    assert_eq!(modified(), before);
    assert_eq!(set(&alone, &folder, "claude", Some(true)).await, ["failed"]);
    round(&alone).await;
    assert_eq!(modified(), before);

    assert!(set(&alone, &way, "claude", None).await.is_empty());
    round(&alone).await;
    assert_eq!(read_in(&folder, LOCAL), Some(claude_on(&alone)));
    assert_eq!(problems(&alone, &folder).await, json!({}));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_out_of_the_list_is_left() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = all_off(&alone, "one").await;
    round(&alone).await;
    assert!(is_all_off(&alone, &root));
    alone.leave_folder(&root);
    assert!(alone.listed().await.is_empty());
    let on = claude_on(&alone);
    write(&root, LOCAL, &on);
    round(&alone).await;
    assert_eq!(read_in(&root, LOCAL), Some(on));
    assert!(root.join(CODEX).exists() && root.join(NAMES).exists());
    assert_eq!(left(&alone).await.len(), 3);

    alone.work_in(&[&root]).await;
    round(&alone).await;
    assert!(is_all_off(&alone, &root));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removing_a_plugin_cleans_every_project() {
    let (alone, id) = Alone::with_projects(&KINDS).await;
    let mut roots = Vec::new();
    for name in ["listed", "unlisted", "gone"] {
        roots.push(all_off(&alone, name).await);
    }
    let [listed, unlisted, gone] = [&roots[0], &roots[1], &roots[2]];
    let before = contents(unlisted);
    round(&alone).await;
    assert!(roots.iter().all(|root| is_all_off(&alone, root)));
    assert_eq!(left(&alone).await.len(), 9);
    alone.leave_folder(unlisted);
    alone.leave_folder(gone);

    alone.fake.fail("codex", "remove", "codex said no");
    is_woken(&alone).await;
    assert!(alone.uninstall("jira").await.is_some());
    alone.settled().await;
    assert!(is_woken(&alone).await);
    round(&alone).await;
    for file in [LOCAL, CODEX, NAMES] {
        assert!(!listed.join(file).exists(), "{file}");
    }
    assert_eq!(alone.switched_in_projects().await.len(), 9);
    assert_eq!(alone.take(&id, "jira").await, None);
    round(&alone).await;
    assert!(is_all_off(&alone, listed));

    fs::remove_dir_all(gone).unwrap();
    alone.fake.mend("codex", "remove");
    assert_eq!(alone.uninstall("jira").await, None);
    round(&alone).await;
    assert!(left(&alone).await.is_empty());
    assert_eq!(contents(unlisted), before);
    assert!(hidden(unlisted).is_empty());
    assert!(!listed.join(LOCAL).exists());
    assert!(!gone.exists());
    assert!(alone.switched_in_projects().await.is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_folder_that_was_away_is_cleaned_too() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = all_off(&alone, "one").await;
    let before = contents(&root);
    round(&alone).await;
    assert!(is_all_off(&alone, &root));
    alone.leave_folder(&root);
    let away = root.with_file_name("away");
    fs::rename(&root, &away).unwrap();
    round(&alone).await;
    fs::rename(&away, &root).unwrap();
    assert_eq!(left(&alone).await.len(), 3);
    assert_eq!(alone.uninstall("jira").await, None);
    round(&alone).await;
    assert!(left(&alone).await.is_empty());
    assert_eq!(contents(&root), before);
    assert!(hidden(&root).is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_last_agent_of_a_kind() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = all_off(&alone, "one").await;
    round(&alone).await;
    assert!(is_all_off(&alone, &root));
    let account = alone.new_dir("home/.codex-other");
    alone.add_agent_at("second", "codex", Some(&account)).await;
    let remove = |id: &'static str| {
        let removed = alone.db(move |c| c.execute("DELETE FROM agents WHERE id = ?1", [id]));
        async move { assert_eq!(removed.await, 1) }
    };
    remove("codex").await;
    round(&alone).await;
    assert!(root.join(CODEX).exists());
    remove("second").await;
    round(&alone).await;
    assert!(!root.join(".codex").exists());
    let key = key_of(&root);
    let others = ["agy", "claude"].map(|kind| (kind.to_string(), key.clone()));
    assert_eq!(left(&alone).await, others);
    let mut set = alone.switched_in_projects().await;
    set.sort();
    assert_eq!(
        set,
        ["agy", "claude"].map(|kind| format!("{kind} {key} jira 0"))
    );
    assert!(root.join(LOCAL).exists() && root.join(NAMES).exists());
    alone.plugins.shutdown().await;
}

async fn one_for_claude(alone: &Alone) -> (PathBuf, [(String, String); 1]) {
    let root = alone.new_repo("one");
    turn_off(alone, &["claude"], &root).await;
    alone.work_in(&[&root]).await;
    round(alone).await;
    let place = [("claude".to_string(), key_of(&root))];
    assert_eq!(left(alone).await, place);
    assert_eq!(hidden(&root), [format!("/{LOCAL}")]);
    alone.leave_folder(&root);
    (root, place)
}

#[tokio::test]
async fn what_cannot_be_cleaned_waits() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let (root, place) = one_for_claude(&alone).await;
    alone.git.track(&root, &[LOCAL]);
    let text = read_in(&root, LOCAL);
    assert_eq!(text, Some(off_files(&alone)[0].1.clone()));
    assert_eq!(alone.uninstall("jira").await, None);
    round(&alone).await;
    assert_eq!(left(&alone).await, place);
    assert_eq!(read_in(&root, LOCAL), text);

    alone.git.track(&root, &[]);
    round(&alone).await;
    assert!(left(&alone).await.is_empty());
    assert!(!root.join(".claude").exists());
    assert!(hidden(&root).is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_line_that_cannot_be_taken_out_waits() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let (root, place) = one_for_claude(&alone).await;
    let exclude = root.join(".git/info/exclude");
    let writable = fs::metadata(&exclude).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&exclude, read_only).unwrap();
    assert_eq!(alone.uninstall("jira").await, None);
    round(&alone).await;
    assert!(!root.join(LOCAL).exists());
    assert_eq!(left(&alone).await, place);
    assert_eq!(hidden(&root).len(), 1);

    fs::set_permissions(&exclude, writable).unwrap();
    round(&alone).await;
    assert!(left(&alone).await.is_empty());
    assert!(hidden(&root).is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_stop_while_writing() {
    let (mut alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    turn_off(&alone, &["agy"], &root).await;
    alone.work_in(&[&root]).await;
    let stops = "the core stops";
    alone.fake.fail_times("agy", "write_project", stops, 1);
    round(&alone).await;
    assert!(root.join(NAMES).exists());
    let key = key_of(&root);
    let row = alone.db(move |c| find(c, "agy", &key)).await.unwrap();
    assert_eq!(row.written.excluded, ["jira".to_string()].into());
    assert_eq!(row.written.hidden, [format!("/{NAMES}")].into());

    alone
        .db(|c| c.execute("DELETE FROM project_switches", []))
        .await;
    alone.restart().await;
    alone.work_in(&[&root]).await;
    round(&alone).await;
    assert!(left(&alone).await.is_empty());
    assert!(!root.join(".agents").exists());
    assert!(hidden(&root).is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn sets_a_project() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    alone.work_in(&[&root]).await;
    let calls = alone.changes().len();
    alone.take_events();
    assert!(set(&alone, &root, "claude", OFF).await.is_empty());
    assert!(set(&alone, &root, "agy", OFF).await.is_empty());
    assert_eq!(set(&alone, &root, "codex", OFF).await, ["untrusted"]);
    assert!(is_all_off(&alone, &root));
    assert_eq!(alone.take_events(), vec![json!({ "done": true }); 3]);
    let off = json!({ "jira": false });
    let shown = alone.listed().await[0]["set"].clone();
    assert_eq!(shown, json!({ "claude": off, "codex": off, "agy": off }));

    let on = alone.set_in(&root, "agy", "JIRA", Some(true)).await;
    assert!(on.is_ok_and(|codes| codes.is_empty()));
    assert_eq!(read_in(&root, COPY).as_deref(), Some(SKILL));
    assert!(!root.join(NAMES).exists());
    set(&alone, &root, "claude", Some(true)).await;
    assert_eq!(read_in(&root, LOCAL), Some(claude_on(&alone)));
    for kind in KINDS {
        assert!(set(&alone, &root, kind, None).await.is_empty());
    }
    for folder in [".claude", ".codex", ".agents"] {
        assert!(!root.join(folder).exists(), "{folder}");
    }
    assert!(hidden(&root).is_empty());
    assert_eq!(alone.listed().await[0]["set"], json!({}));
    assert_eq!(alone.changes().len(), calls);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn projects_that_cannot_be_set() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    alone.work_in(&[&root]).await;
    let unlisted = alone.new_repo("two");
    let gone = "DELETE FROM agents WHERE id = 'codex'";
    alone.db(|c| c.execute(gone, [])).await;
    let (here, there) = (key_of(&root), key_of(&unlisted));
    for (project, kind, plugin) in [
        (there.as_str(), "claude", "jira"),
        (root.to_str().unwrap(), "claude", "jira"),
        (&here, "claude", "none"),
        (&here, "claude", "../x"),
        (&here, "none", "jira"),
        (&here, "codex", "jira"),
    ] {
        let asked = [project, kind, plugin].map(str::to_string);
        let [project, kind, plugin] = asked.clone();
        let set = alone.projects.set_listed(project, kind, plugin, Some(true));
        assert!(matches!(set.await, Err(NotSet::NotFound)), "{asked:?}");
    }
    assert!(alone.switched_in_projects().await.is_empty());
    assert!(!unlisted.join(LOCAL).exists() && !root.join(LOCAL).exists());

    set(&alone, &root, "claude", OFF).await;
    assert!(root.join(LOCAL).exists());
    alone.fake.fail("claude", "remove", "claude said no");
    assert!(alone.uninstall("jira").await.is_some());
    let refused = alone.set_in(&root, "claude", "jira", Some(true)).await;
    assert!(matches!(refused, Err(NotSet::Removing)));
    round(&alone).await;
    assert!(!root.join(LOCAL).exists());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn says_what_is_wrong() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let [tracked, linked, odd] = ["tracked", "linked", "odd"].map(|name| alone.new_repo(name));
    let home = alone.home();
    alone.work_in(&[&tracked, &linked, &odd, &home]).await;
    write(&tracked, LOCAL, "{}");
    alone.git.track(&tracked, &[LOCAL]);
    assert_eq!(set(&alone, &tracked, "claude", OFF).await, ["tracked"]);

    assert!(link(&alone.new_dir("outside"), &linked.join(".claude")));
    assert_eq!(set(&alone, &linked, "claude", OFF).await, ["link"]);

    write(&odd, LOCAL, "{ // mine\n}");
    assert_eq!(set(&alone, &odd, "claude", OFF).await, ["unreadable"]);
    assert!(set(&alone, &odd, "claude", None).await.is_empty());
    write(&odd, ".agents/plugins/jira/x", "own");
    assert_eq!(set(&alone, &odd, "agy", OFF).await, ["same_name"]);
    alone.fake.fail("claude", "busy", "someone writes");
    write(&odd, LOCAL, "{}");
    assert_eq!(set(&alone, &odd, "claude", OFF).await, ["busy"]);
    alone.fake.mend("claude", "busy");
    assert!(set(&alone, &odd, "claude", OFF).await.is_empty());

    assert_eq!(set(&alone, &home, "claude", OFF).await, ["account_folder"]);

    let (bare, tree) = (alone.new_dir("bare.git"), alone.new_repo("tree"));
    alone.work_in_repo(&tree, &bare, &key_of(&bare)).await;
    assert_eq!(set(&alone, &bare, "claude", OFF).await, ["missing"]);
    assert!(!tree.join(LOCAL).exists() && !bare.join(LOCAL).exists());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_folder_that_cannot_be_made_is_tried_again() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    alone.work_in(&[&root]).await;
    fs::remove_dir_all(alone.folders().join("on/jira")).unwrap();
    alone.fake.fail("agy", "convert", "agy cannot have it");
    assert_eq!(set(&alone, &root, "agy", Some(true)).await, ["failed"]);
    let before = alone.fake.converted().len();
    for _ in 0..3 {
        round(&alone).await;
    }
    assert_eq!(alone.fake.converted().len(), before + 3);
    let log = alone.log();
    for why in ["agy cannot have it", "folder for jira is not ready"] {
        assert_eq!(log.matches(why).count(), 1, "{log}");
    }
    let on = json!({ "agy": { "jira": true } });
    assert_eq!(alone.listed().await[0]["set"], on);
    alone.fake.mend("agy", "convert");
    round(&alone).await;
    assert!(root.join(COPY).exists());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn codex_reads_only_what_its_user_trusts() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    alone.work_in(&[&root]).await;
    assert_eq!(set(&alone, &root, "codex", OFF).await, ["untrusted"]);
    assert!(root.join(CODEX).exists());
    let trust = format!(
        "[projects.'{}']\ntrust_level = \"trusted\"\n",
        root.display()
    );
    write(&alone.default_dir("codex"), "config.toml", &trust);
    round(&alone).await;
    assert_eq!(problems(&alone, &root).await, json!({}));
    assert!(set(&alone, &root, "codex", OFF).await.is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_projects_and_what_is_set_in_them() {
    let alone = Alone::start_with(&["codex"], |_| {}).await;
    assert!(alone.listed().await.is_empty());
    alone.projects.start();
    alone.take_events();
    let (repo, plain) = (alone.new_repo("Beta"), alone.new_dir("alpha"));
    alone
        .switch_in_project("codex", &key_of(&repo), "jira", false)
        .await;
    alone.work_in(&[&repo, &plain]).await;
    let told = alone.take_events();
    assert_eq!(told[..2], vec![json!({ "done": true }); 2]);
    let expected = [
        json!({ "key": key_of(&plain), "name": "alpha", "root": plain, "set": {}, "problems": {} }),
        json!({ "key": key_of(&repo), "name": "Beta", "root": repo,
                "set": { "codex": { "jira": false } }, "problems": {} }),
    ];
    assert_eq!(alone.listed().await, expected);
    alone.plugins.shutdown().await;
}
