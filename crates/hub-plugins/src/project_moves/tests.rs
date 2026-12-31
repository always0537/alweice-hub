use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::alone::Alone;
use crate::alone::projects::{LOCAL, TEAM, contents, copy, key_of};
use crate::folder::tests::link;
use crate::outside::tests::offer_what_cannot;
use crate::service::Refused;
use crate::testing::{CANNOT, SKILL, failures, own, write};

const CLAUDE: &str = "claude";
const KINDS: [&str; 3] = [CLAUDE, "codex", "agy"];
const MINE: &str = r#"{"model":"opus","enabledPlugins":{"jira@qa":true}}"#;
const SKILLS: [(&str, &str); 1] = [("skills/a/SKILL.md", SKILL)];

struct Moving {
    alone: Alone,
    market: String,
    root: PathBuf,
}

impl Moving {
    async fn new() -> Moving {
        let (alone, market) = Alone::with_two_offered(&KINDS, |_| {}).await;
        let root = alone.new_repo("one");
        alone.work_in(&[&root]).await;
        Moving {
            alone,
            market,
            root,
        }
    }

    async fn with_own(on: bool) -> (Moving, PathBuf) {
        let moving = Moving::new().await;
        let other = moving.alone.new_repo("two");
        moving.alone.work_in(&[&other]).await;
        for root in [&moving.root, &other] {
            let own = copy("jira", "qa", on, &[LOCAL]);
            moving.alone.fake.put_in_project(CLAUDE, root, own);
        }
        write(&moving.root, LOCAL, MINE);
        (moving, other)
    }

    async fn press(&self) -> Result<String, Refused> {
        let project = key_of(&self.root);
        let moved = self
            .alone
            .move_out_of(&project, &self.market, "jira", &[CLAUDE]);
        moved.await
    }

    async fn start(&self) -> String {
        self.press().await.unwrap()
    }

    async fn why(&self, job: &str) -> String {
        let failed = failures(self.alone.end_of(job).await);
        let [failure] = failed.as_array().unwrap().as_slice() else {
            panic!("{failed}");
        };
        assert_eq!(failure[0], CLAUDE);
        failure[1].as_str().unwrap().to_string()
    }

    async fn press_again(&self, when: &str) {
        let pressed = self.press().await;
        match self.has_own() {
            true => assert_eq!(self.alone.end_of(&pressed.unwrap()).await, None, "{when}"),
            false => assert_eq!(pressed, Err(Refused::NothingToMove), "{when}"),
        }
    }

    async fn set(&self) -> Vec<String> {
        self.alone.switched_in_projects().await
    }

    fn jira_on(&self) -> String {
        format!("{CLAUDE} {} jira 1", key_of(&self.root))
    }

    fn in_file(&self) -> Option<bool> {
        let text = fs::read_to_string(self.root.join(LOCAL)).unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["model"], "opus", "{text}");
        assert_eq!(file["enabledPlugins"]["jira@qa"], true, "{text}");
        let ours = format!("jira@{}", self.alone.inner().market);
        file["enabledPlugins"][ours].as_bool()
    }

    fn has_own(&self) -> bool {
        let own = self.alone.fake.in_project(CLAUDE, &self.root);
        !own.is_empty()
    }

    fn assert_one(&self, when: &str) {
        let is_installed = self.alone.fake.ours(CLAUDE, "jira").is_some();
        let has_ours = is_installed && self.in_file() == Some(true);
        assert!(self.has_own() || has_ours, "{when}");
    }

    async fn assert_moved(&self, other: &Path, when: &str) {
        let alone = &self.alone;
        assert!(!self.has_own(), "{when}");
        assert_eq!(self.set().await, [self.jira_on()], "{when}");
        assert_eq!(self.in_file(), Some(true), "{when}");
        let has = KINDS.map(|kind| alone.fake.ours(kind, "jira"));
        assert_eq!(has, [Some(false), Some(false), None], "{when}");
        let off = ["agy jira off", "claude jira off", "codex jira off"];
        assert_eq!(alone.set().await, off, "{when}");
        assert!(alone.pending().await.is_empty(), "{when}");
        assert_eq!(alone.fake.in_project(CLAUDE, other).len(), 1, "{when}");
        assert!(!other.join(".claude").exists(), "{when}");
    }
}

#[tokio::test]
async fn one_that_is_off_stays_off() {
    let (moving, _) = Moving::with_own(false).await;
    let alone = &moving.alone;
    assert_eq!(alone.end_of(&moving.start().await).await, None);
    assert!(!moving.has_own());
    assert_eq!(moving.set().await, [""; 0]);
    let text = fs::read_to_string(moving.root.join(LOCAL)).unwrap();
    assert_eq!(text, MINE);
    assert_eq!(alone.fake.ours(CLAUDE, "jira"), Some(false));
    let off = ["agy jira off", "claude jira off", "codex jira off"];
    assert_eq!(alone.set().await, off);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_the_hub_has_already() {
    for claude in [None, Some(false), Some(true)] {
        let (moving, other) = Moving::with_own(true).await;
        let alone = &moving.alone;
        alone.put_in_store(&moving.market, "jira", &SKILLS);
        alone.put("codex", "jira", true);
        if let Some(on) = claude {
            alone.put(CLAUDE, "jira", on);
        }
        let on = claude.unwrap_or(true);
        alone.put_setting(CLAUDE, "jira", on).await;
        alone.put_setting("codex", "jira", true).await;
        let there = key_of(&other);
        alone
            .switch_in_project("codex", &there, "jira", false)
            .await;
        let settings = alone.set().await;
        let before = alone.fake.calls().len();
        assert_eq!(alone.end_of(&moving.start().await).await, None);
        assert!(!moving.has_own());
        assert_eq!(moving.in_file(), Some(true));
        let elsewhere = format!("codex {there} jira 0");
        assert_eq!(moving.set().await, [moving.jira_on(), elsewhere]);
        let mut now = alone.set().await;
        now.retain(|row| !row.starts_with("agy "));
        assert_eq!(now, settings);
        assert_eq!(alone.fake.ours(CLAUDE, "jira"), Some(on));
        assert_eq!(alone.fake.ours("codex", "jira"), Some(true));
        let calls = alone.fake.calls().split_off(before);
        let installs = calls.iter().filter(|call| call.contains("install_copy"));
        assert_eq!(installs.count(), usize::from(claude.is_none()), "{calls:?}");
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn a_project_that_cannot_be_written() {
    let (moving, _) = Moving::with_own(true).await;
    let alone = &moving.alone;
    alone.fake.fail(CLAUDE, "busy", "");
    assert_eq!(
        moving.why(&moving.start().await).await,
        "This project's settings file keeps changing. Try again."
    );
    assert!(moving.has_own());
    assert_eq!(moving.set().await, [""; 0]);
    assert_eq!(moving.in_file(), None);

    let project = key_of(&moving.root);
    alone
        .switch_in_project(CLAUDE, &project, "jira", false)
        .await;
    moving.why(&moving.start().await).await;
    assert_eq!(moving.set().await, [format!("claude {project} jira 0")]);
    assert!(moving.has_own());
    alone.fake.mend(CLAUDE, "busy");

    let held = alone.fake.hold(CLAUDE, "list_project");
    let let_one_through = async {
        alone.held_at(CLAUDE, "list_project").await;
        held.add_permits(1);
    };
    let (started, ()) = tokio::join!(moving.start(), let_one_through);
    alone.git.track(&moving.root, &[LOCAL]);
    held.add_permits(9);
    let why = moving.why(&started).await;
    assert_eq!(why, "This project's settings file is shared in Git.");
    assert!(moving.has_own());
    let calls = alone.fake.calls();
    let is_removal = |call: &String| call.contains("remove");
    assert!(!calls.iter().any(is_removal), "{calls:?}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn goes_on_after_a_failure() {
    for method in [
        "install_copy",
        "set_on",
        "remove_project",
        "remove_project done",
    ] {
        let (moving, other) = Moving::with_own(true).await;
        let fake = &moving.alone.fake;
        fake.fail(CLAUDE, method, "claude said no");
        let why = moving.why(&moving.start().await).await;
        assert_eq!(why, "claude said no", "{method}");
        moving.assert_one(method);
        assert_eq!(fake.ours("codex", "jira"), Some(false), "{method}");
        fake.mend(CLAUDE, method);
        moving.press_again(method).await;
        moving.assert_moved(&other, method).await;
        moving.alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn one_that_is_switched_meanwhile() {
    for was_on in [false, true] {
        let (moving, _) = Moving::with_own(was_on).await;
        let alone = &moving.alone;
        let held = alone.fake.hold(CLAUDE, "install_copy");
        let id = moving.start().await;
        alone.held_at(CLAUDE, "install_copy").await;
        alone.fake.clear_project(CLAUDE, &moving.root);
        let switched = copy("jira", "qa", !was_on, &[LOCAL]);
        alone.fake.put_in_project(CLAUDE, &moving.root, switched);
        held.add_permits(9);
        let why = "Your own copy was turned on or off meanwhile. Try again.";
        assert_eq!(moving.why(&id).await, why);
        assert!(moving.has_own());
        assert_eq!(moving.set().await, [""; 0]);
        assert_eq!(moving.in_file(), None);

        moving.press_again("switched").await;
        assert!(!moving.has_own());
        assert_eq!(moving.in_file(), (!was_on).then_some(true));
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn a_folder_another_project_writes_to() {
    let mut moving = Moving::new().await;
    let folder = moving.alone.new_dir("folder");
    let way = folder.with_file_name("way");
    assert!(link(&folder, &way));
    moving.alone.work_in(&[&folder, &way]).await;
    moving.root = way.clone();
    let alone = &moving.alone;
    write(&way, LOCAL, MINE);
    let own = copy("jira", "qa", true, &[LOCAL]);
    alone.fake.put_in_project(CLAUDE, &way, own);
    let blocked = async || {
        let listed = alone.outside_in(CLAUDE, &way).await;
        listed["plugins"][0]["blocked"].clone()
    };
    assert_eq!(blocked().await, Value::Null);

    let held = alone.fake.hold(CLAUDE, "install_copy");
    let id = moving.start().await;
    alone.held_at(CLAUDE, "install_copy").await;
    let first = key_of(&folder);
    alone.switch_in_project(CLAUDE, &first, "jira", false).await;
    held.add_permits(9);
    let why = "This project's settings can't be written; see logs/core.log.";
    assert_eq!(moving.why(&id).await, why);
    assert!(moving.has_own());
    assert_eq!(moving.set().await, [format!("{CLAUDE} {first} jira 0")]);
    let written = alone.projects.write_files(CLAUDE, &first).await;
    assert_eq!(written, Ok(Vec::new()));
    assert_eq!(moving.in_file(), Some(false));
    assert_eq!(blocked().await, "failed");
    assert_eq!(moving.press().await, Err(Refused::NothingToMove));
    assert!(moving.has_own());

    let (kind, plugin) = (CLAUDE.to_string(), "jira".to_string());
    let unset = alone.projects.set_listed(first, kind, plugin, None).await;
    assert!(unset.is_ok_and(|problems| problems.is_empty()));
    assert_eq!(moving.in_file(), None);
    assert_eq!(alone.end_of(&moving.start().await).await, None);
    assert!(!moving.has_own());
    assert_eq!(moving.set().await, [moving.jira_on()]);
    assert_eq!(moving.in_file(), Some(true));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn another_agent_that_fails() {
    let (moving, _) = Moving::with_own(true).await;
    let alone = &moving.alone;
    alone.fake.fail("codex", "install_copy", "codex said no");
    let failed = alone.end_of(&moving.start().await).await.unwrap();
    assert_eq!(failed["project"], json!(key_of(&moving.root)));
    let of_codex = json!([["codex", "codex said no"]]);
    assert_eq!(failures(Some(failed)), of_codex);
    assert!(!moving.has_own());
    assert_eq!(moving.in_file(), Some(true));
    assert_eq!(moving.set().await, [moving.jira_on()]);
    let left = alone.left_by_plugin().await;
    assert_eq!(left, ["codex jira off - codex said no"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_users_own_stays_when_the_hubs_is_removed() {
    for (kind, method) in [
        (CLAUDE, "install_copy"),
        (CLAUDE, "install_copy done"),
        ("codex", "install_copy"),
    ] {
        let (moving, _) = Moving::with_own(true).await;
        let alone = &moving.alone;
        let held = alone.fake.hold(kind, method);
        let id = moving.start().await;
        alone.held_at(kind, method).await;
        let removal = alone.begin(alone.plugins.uninstall("jira".into())).await;
        held.add_permits(99);
        assert!(alone.end_of(&id).await.is_some(), "{method}");
        assert_eq!(alone.end_of(&removal).await, None, "{method}");
        assert!(moving.has_own(), "{method}");
        assert_eq!(alone.fake.ours(CLAUDE, "jira"), None, "{method}");
        assert_eq!(moving.set().await, [""; 0], "{method}");
        assert_eq!(moving.in_file(), None, "{method}");
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn moves_that_are_refused() {
    let moving = Moving::new().await;
    let (alone, root) = (&moving.alone, &moving.root);
    let nobodys = alone.new_repo("nobodys");
    for root in [&nobodys, root] {
        let wiki = copy("wiki", "qa", true, &[LOCAL]);
        alone.fake.put_in_project(CLAUDE, root, wiki);
    }
    let put = |copy| alone.fake.put_in_project(CLAUDE, root, copy);
    put(copy("jira", "elsewhere", true, &[LOCAL]));
    alone
        .fake
        .put(CLAUDE, own("jira", Some("qa"), "1.0.0", true));
    offer_what_cannot(alone).await;
    let last = "SELECT id FROM plugin_marketplaces ORDER BY rowid DESC LIMIT 1";
    let more: String = alone.db(|c| c.query_row(last, [], |r| r.get(0))).await;
    for (name, ..) in CANNOT {
        put(copy(name, "more", true, &[LOCAL]));
    }
    let (here, qa) = (key_of(root), moving.market.as_str());
    let (there, by_path) = (key_of(&nobodys), root.to_str().unwrap());
    let not_found = [
        (there.as_str(), qa, "wiki"),
        (by_path, qa, "wiki"),
        (&here, "x", "wiki"),
        (&here, qa, "none"),
    ];
    for (project, from, plugin) in not_found {
        let asked = alone.move_out_of(project, from, plugin, &[CLAUDE]).await;
        assert_eq!(asked, Err(Refused::NotFound), "{project} {from} {plugin}");
    }
    let mut nothing = vec![
        (qa, "jira", CLAUDE),
        (qa, "wiki", "codex"),
        (qa, "wiki", "x"),
    ];
    nothing.extend(CANNOT.map(|(name, ..)| (more.as_str(), name, CLAUDE)));
    let untouched = contents(root);
    for (from, plugin, agent) in nothing {
        let asked = alone.move_out_of(&here, from, plugin, &[agent]).await;
        assert_eq!(asked, Err(Refused::NothingToMove), "{plugin} {agent}");
    }
    let move_wiki = || alone.move_out_of(&here, qa, "wiki", &[CLAUDE]);
    alone.git.track(root, &[TEAM]);
    alone.fake.clear_project(CLAUDE, root);
    put(copy("wiki", "qa", true, &[LOCAL, TEAM]));
    assert_eq!(move_wiki().await, Err(Refused::NothingToMove));

    alone.put_in_store(qa, "wiki", &SKILLS);
    alone.mark_removing("wiki").await;
    assert_eq!(move_wiki().await, Err(Refused::Removing));

    assert!(alone.jobs().is_empty());
    let calls = alone.fake.calls();
    let changes = calls.iter().filter(|call| !call.contains(" list"));
    assert_eq!(changes.count(), 0, "{calls:?}");
    assert_eq!(contents(root), untouched);
    assert_eq!(moving.set().await, [""; 0]);
    assert!(alone.pending().await.is_empty());
    alone.plugins.shutdown().await;
}
