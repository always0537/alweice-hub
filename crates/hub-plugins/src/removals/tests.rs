use std::fs;

use hub_agent::adapters;
use hub_agent_base::plugins::{Found, MARKER_FILE};
use serde_json::json;

use crate::alone::Alone;
use crate::service::Refused;
use crate::testing::{
    SKILL, failures, files_of, found, names_in, offering, own, row, some_files, write,
};

const SKILLS: [(&str, &str); 1] = [("skills/a/SKILL.md", SKILL)];

#[tokio::test]
async fn removes_that_are_refused() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    alone.add_jira("qa").await;
    alone.fake.put("claude", found("jira", false, true));
    for name in ["jira", "none", "../store"] {
        let refused = alone.plugins.uninstall(name.into()).await;
        assert_eq!(refused, Err(Refused::NotFound), "{name}");
    }
    assert!(alone.jobs().is_empty());
    assert!(alone.changes().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_remove_can_be_tried_again() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    fake.fail("claude", "remove", "claude said no");
    let failed = alone.uninstall("jira").await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change CLAUDE" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": "claude", "message": "claude said no" }])
    );
    assert_eq!(row(&alone.list().await, "jira")["installed"], true);
    assert_eq!(fake.ours("claude", "jira"), Some(true));
    assert_eq!(fake.ours("codex", "jira"), None);

    fake.mend("claude", "remove");
    assert_eq!(alone.uninstall("jira").await, None);
    assert!(alone.jobs().is_empty());
    assert!(alone.stored().is_empty());
    assert!(fake.plugins("claude").is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removes_only_what_the_hub_installed() {
    let alone = Alone::start_with(&["agy", "claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    let away = alone.home().join(".claude-away");
    alone.add_agent_at("d", "claude", Some(&away)).await;
    fake.put("claude", found("jira", false, true));
    fake.put("claude", found("jira", true, true));
    fake.put("codex", found("jira", false, true));
    fs::remove_dir_all(alone.bin()).unwrap();
    fake.fail("agy", "list", "agy is not there");

    let failed = alone.uninstall("jira").await.unwrap();
    assert_eq!(failed["error"]["code"], "AGENTS_FAILED");
    assert_eq!(
        failed["failures"],
        json!([{ "agent": "agy", "message": "agy is not there" }])
    );
    assert_eq!(alone.changes(), ["claude remove jira"]);
    assert_eq!(row(&alone.list().await, "jira")["installed"], true);

    fake.mend("agy", "list");
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(alone.changes(), ["claude remove jira"]);
    assert!(alone.stored().is_empty());
    for kind in ["claude", "codex"] {
        assert_eq!(fake.plugins(kind), [found("jira", false, true)]);
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_kind_this_version_does_not_have_stops_a_remove() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    alone.add_agent_at("e", "newer", None).await;
    let failed = alone.uninstall("jira").await.unwrap();
    assert_eq!(failed["failures"][0]["agent"], "e");
    assert_ne!(failed["failures"][0]["message"], "");
    assert_eq!(alone.stored(), ["jira"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_waited_for_a_remove() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let plugins = &alone.plugins;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    let held = alone.fake.hold("claude", "remove");
    let first = alone.begin(plugins.uninstall("jira".into())).await;
    for on in [false, true] {
        let refused = plugins.switch("jira".into(), "claude".into(), on).await;
        assert_eq!(refused, Err(Refused::Removing));
    }
    assert_eq!(plugins.uninstall("jira".into()).await.as_ref(), Ok(&first));
    assert_eq!(alone.jobs()[0]["id"], first.as_str());
    held.add_permits(9);
    assert_eq!(alone.end_of(&first).await, None);
    assert_eq!(
        alone.changes(),
        ["claude turn_on jira reinstall", "claude remove jira"]
    );
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_whose_default_folder_is_gone_does_not_stop_a_remove() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    alone.fake.put("codex", found("jira", true, true));
    alone.fake.fail("claude", "list", "claude not found");
    fs::remove_dir_all(alone.bin()).unwrap();
    assert!(alone.uninstall("jira").await.is_some());
    let folder = adapters::find("claude").unwrap().default_dir(&alone.home());
    fs::remove_dir(folder).unwrap();
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(alone.changes(), ["codex remove jira"]);
    assert!(alone.stored().is_empty());
    alone.plugins.shutdown().await;
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

#[tokio::test]
async fn removing_gives_the_own_copy_back() {
    let alone = Alone::with_own(KINDS, &[("agy", true)]).await;
    alone.lose_own("agy", "c").await;
    let is_kept = async || {
        assert_eq!(alone.pending().await.len(), 1);
        assert_eq!(alone.backed_up("c"), Some(some_files()));
    };
    let failed = failures(alone.uninstall("jira").await);
    assert_eq!(failed, json!([["c", "nor this"]]));
    is_kept().await;
    assert_eq!(row(&alone.list().await, "jira")["installed"], true);

    let folder = alone.default_dir("agy");
    fs::remove_dir_all(&folder).unwrap();
    let failed = failures(alone.uninstall("jira").await);
    assert_eq!(failed, json!([["c", "Your own copy can't be put back."]]));
    is_kept().await;
    fs::create_dir_all(&folder).unwrap();

    alone.fake.mend("agy", "put_back");
    let before = alone.fake.calls().len();
    assert_eq!(alone.uninstall("jira").await, None);
    let mut calls = alone.fake.calls().split_off(before);
    calls.retain(|call| call.starts_with("agy"));
    assert_eq!(calls, ["agy list", "agy put_back jira", "agy list"]);
    assert_eq!(alone.has("agy"), ["own 1.0.0 true"]);
    assert_eq!(alone.fake.files("agy", "jira"), some_files());
    assert!(!alone.backup("c").exists());
    assert!(!alone.has_folder());
    alone.assert_untouched().await;
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removing_leaves_a_newer_own_copy() {
    let first = files_of("1.0.0", "the first");
    let newer = files_of("5.0.0", "another one, which is newer");
    let broken = files_of("1.0.0", "broken");
    for (version, files, left, puts_back) in [
        ("5.0.0", &newer, &newer, false),
        ("1.0.0", &first, &first, false),
        ("1.0.0", &broken, &first, true),
    ] {
        let mut alone = Alone::installed_since(KINDS, version, files).await;
        let before = alone.changes().len();
        assert_eq!(alone.uninstall("jira").await, None);
        let mut calls = vec!["agy compare jira"];
        calls.extend(puts_back.then_some("agy put_back jira"));
        assert_eq!(alone.changes_of("agy", before), calls);
        assert_eq!(alone.has("agy"), [format!("own {version} true")]);
        assert_eq!(&alone.fake.files("agy", "jira"), left);
        alone.assert_untouched().await;
        let kept = (version == "5.0.0").then_some(&first);
        assert_eq!(alone.backed_up("c").as_ref(), kept);
        alone.go_on().await;
        assert_eq!(alone.backed_up("c").as_ref(), kept);
        assert_eq!(&alone.fake.files("agy", "jira"), left);
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn removing_leaves_another_hubs_copy() {
    let alone = Alone::with_own(KINDS, &[("agy", true)]).await;
    alone.lose_own("agy", "c").await;
    alone.fake.mend("agy", "put_back");
    let other_hub = Found {
        from_other_hub: true,
        ..own("jira", None, "9.0.0", true)
    };
    alone.fake.put("agy", other_hub.clone());
    let failed = failures(alone.uninstall("jira").await);
    assert_eq!(failed, json!([["c", "Installed by another Alweice Hub."]]));
    assert_eq!(alone.fake.plugins("agy"), [other_hub]);
    assert_eq!(alone.pending().await.len(), 1);
    assert_eq!(alone.backed_up("c"), Some(some_files()));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removing_calls_a_move_off() {
    for failing in ["claude", "codex"] {
        let with_own = [("claude", true), ("codex", true)];
        let mut alone = Alone::with_own(KINDS, &with_own).await;
        alone.fake.fail("claude", "remove_own", "it is in use");
        failures(alone.move_in(&["a", "b"]).await);
        assert_eq!(alone.pending().await.len(), 1);
        alone.fake.mend("claude", "remove_own");
        alone.fake.fail(failing, "remove", "it said no");
        failures(alone.uninstall("jira").await);
        assert!(alone.pending().await.is_empty(), "{failing}");
        let has = alone.has("claude");
        assert_eq!(has[0], "own 1.0.0 true", "{failing}");
        assert_eq!(has.len(), if failing == "claude" { 2 } else { 1 });

        alone.go_on().await;
        assert_eq!(alone.has("claude"), has, "{failing}");
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn removing_a_plugin_forgets_what_was_left() {
    let alone = Alone::with_ids(&["claude", "codex"]).await;
    let files = [
        ("jira/skills/a/SKILL.md", SKILL),
        ("anc/skills/a/SKILL.md", SKILL),
    ];
    let offered = offering("qa", &["jira", "anc"]);
    let id = alone.add("qa", &offered, &files).await;
    alone.leave_of("Jira", "a", false, None, true).await;
    alone.leave_of("anc", "a", false, None, true).await;
    let other = ["a anc false - true -"];
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.left().await, other);

    alone.leave_of("jira", "a", true, None, true).await;
    alone.leave_of("JIRA", "b", false, None, true).await;
    alone.fake.fail("codex", "remove", "codex said no");
    assert!(alone.uninstall("jira").await.is_some());
    assert_eq!(alone.left().await, other);
    alone.fake.mend("codex", "remove");
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(alone.left().await, other);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_removed_plugin_does_not_come_back() {
    let mut alone = Alone::with_installed(KINDS).await;
    alone.offer_version(2, &[]).await;
    let store = alone.inner().store();
    let marker = store.join("plugins/jira").join(MARKER_FILE);
    let marker = fs::read_to_string(marker).unwrap();
    assert_eq!(alone.update().await, None);
    write(&store, &format!(".old-jira/{MARKER_FILE}"), &marker);
    write(&store, ".old-jira/skills/a/SKILL.md", SKILL);
    assert_eq!(alone.uninstall("jira").await, None);
    alone.restart().await;
    assert_eq!(row(&alone.list().await, "jira")["installed"], false);
    assert_eq!(names_in(&store), [".claude-plugin", "plugins"]);
    assert!(alone.stored().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn removing_a_plugin_forgets_its_settings() {
    let alone = Alone::with_ids(&["claude", "codex"]).await;
    let files = [
        ("jira/skills/a/SKILL.md", SKILL),
        ("jenkins/skills/a/SKILL.md", SKILL),
    ];
    let offered = offering("qa", &["jira", "jenkins"]);
    let id = alone.add("qa", &offered, &files).await;
    for name in ["jira", "jenkins"] {
        assert_eq!(alone.take(&id, name).await, None, "{name}");
    }
    alone.switch_in_project("claude", "one", "jira", true).await;
    for name in ["JIRA", "jenkins"] {
        alone.switch_in_project("codex", "two", name, false).await;
    }
    let before = alone.switched_in_projects().await;
    assert_eq!(before.len(), 3);

    alone.fake.fail("codex", "remove", "codex said no");
    assert!(alone.uninstall("jira").await.is_some());
    assert_eq!(alone.switched_in_projects().await, before);

    alone.fake.mend("codex", "remove");
    assert_eq!(alone.uninstall("jira").await, None);
    let left = ["codex two jenkins 0"];
    assert_eq!(alone.switched_in_projects().await, left);
    alone.plugins.shutdown().await;
}
