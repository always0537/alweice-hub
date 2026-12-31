use std::fs;

use hub_agent::adapters;
use hub_agent_base::plugins::{Found, MARKER_FILE};
use serde_json::json;

use crate::alone::{Alone, url_of};
use crate::service::{LIMIT, Refused};
use crate::testing::{
    MCP, SKILL, failures, files_of, found, names_in, offering, own, read_files, row, some_files,
    write,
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

async fn marked(alone: &Alone) -> Vec<String> {
    let removals = alone.db(|c| super::all(c)).await.into_iter();
    let text = |removal: super::Removal| match removal.error {
        Some(error) => format!("{}: {error}", removal.plugin),
        None => removal.plugin,
    };
    removals.map(text).collect()
}

async fn count(alone: &Alone, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    alone.db(move |c| c.query_row(&sql, [], |r| r.get(0))).await
}

async fn look_often(alone: &Alone) {
    for _ in 0..4 {
        alone.look_and_rest().await;
    }
}

async fn with_one_left() -> (Alone, String) {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.fake.fail("codex", "remove", "codex said no");
    assert!(alone.uninstall("jira").await.is_some());
    (alone, id)
}

const REMOVALS: [&str; 3] = ["agy remove jira", "claude remove jira", "codex remove jira"];

#[tokio::test]
async fn a_removal_that_failed_in_one_agent() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.switch_in_project("claude", "p", "jira", true).await;
    let set = alone.set().await;
    assert_eq!(set.len(), 3);
    let before = alone.changes().len();
    alone.fake.fail("codex", "remove", "codex said no");
    assert!(alone.uninstall("JIRA").await.is_some());
    let is_left_alone = async || {
        look_often(&alone).await;
        assert!(alone.hubs_copies("claude").is_empty());
        assert_eq!(alone.hubs_copies("codex"), ["jira on"]);
        assert!(alone.hubs_copies("agy").is_empty());
        assert_eq!(alone.changes()[before..], REMOVALS);
        assert_eq!(alone.set().await, set);
        assert_eq!(count(&alone, "plugin_pending").await, 0);
        assert_eq!(marked(&alone).await, ["jira: CODEX: codex said no"]);
    };
    is_left_alone().await;
    alone.check_and_rest().await;
    is_left_alone().await;
    let folder = alone.home().join(".claude-other");
    fs::create_dir(&folder).unwrap();
    alone.add_agent_at("d", "claude", Some(&folder)).await;
    alone.plugins.fill();
    is_left_alone().await;
    for agent in ["claude", "codex", "agy", "d"] {
        alone.outside(agent).await;
    }
    is_left_alone().await;
    alone.change_in_agent("codex", "jira", Some(false));
    look_often(&alone).await;
    assert_eq!(alone.hubs_copies("codex"), ["jira off"]);
    assert_eq!(alone.changes()[before..], REMOVALS);

    alone.fake.mend("codex", "remove");
    assert_eq!(alone.uninstall("jira").await, None);
    assert!(alone.stored().is_empty());
    for kind in KINDS {
        assert!(alone.hubs_copies(kind).is_empty());
    }
    for table in [
        "plugin_removals",
        "plugin_settings",
        "plugin_pending",
        "project_switches",
    ] {
        assert_eq!(count(&alone, table).await, 0, "{table}");
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_was_seen_before_it_was_removed() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    for kind in ["claude", "codex"] {
        alone.change_in_agent(kind, "jira", None);
    }
    let held = alone.fake.hold("claude", "install_copy");
    alone.fake.fail("codex", "remove", "codex said no");
    let before = alone.changes().len();
    alone.plugins.check().await.unwrap();
    alone.held_at("claude", "install_copy").await;
    let removing = alone.begin(alone.plugins.uninstall("jira".into())).await;
    assert_eq!(marked(&alone).await, ["jira"]);
    held.add_permits(9);
    alone.end_of(&removing).await;
    alone.quiet().await;
    let changes = alone.changes().split_off(before);
    let installs = changes.iter().filter(|call| call.contains("install_copy"));
    assert_eq!(installs.count(), 1, "{changes:?}");
    assert!(alone.hubs_copies("claude").is_empty());
    assert!(alone.hubs_copies("codex").is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn what_was_left_when_it_is_removed() {
    let (mut alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.leave_failed("jira", "claude", true, None).await;
    alone.change_in_agent("agy", "jira", None);
    alone.leave_failed("jira", "agy", true, None).await;
    let new = "UPDATE plugin_pending SET had_ours = 0, error = NULL WHERE agent_id = 'agy'";
    alone.db(|c| c.execute(new, [])).await;
    let held = alone.fake.hold("claude", "remove");
    alone.fake.fail("codex", "remove", "codex said no");
    let removing = alone.begin(alone.plugins.uninstall("jira".into())).await;
    assert_eq!(count(&alone, "plugin_pending").await, 0);
    assert_eq!(marked(&alone).await, ["jira"]);
    held.add_permits(9);
    assert!(alone.end_of(&removing).await.is_some());
    alone.restart().await;
    alone.quiet().await;
    assert!(alone.hubs_copies("claude").is_empty());
    assert!(alone.hubs_copies("agy").is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_move_left_half_done_gives_the_own_copy_back() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let fake = &alone.fake;
    fake.put("agy", own("wiki", None, "1.0.0", true));
    let files = fake.files("agy", "wiki");
    fake.break_own("agy", None);
    fake.fail("agy", "install_copy", "agy said no");
    fake.fail("agy", "put_back", "nor this");
    assert!(alone.move_of(&id, "wiki", &["agy"]).await.is_some());
    let backup = alone.inner().backups().of("agy", "wiki");
    assert!(alone.uninstall("wiki").await.is_some());
    let left = alone.pending().await;
    assert_eq!((left.len(), left[0].plugin.as_str()), (1, "wiki"));
    assert_eq!(read_files(&backup), files);
    fake.mend("agy", "put_back");
    assert_eq!(alone.uninstall("wiki").await, None);
    assert_eq!(fake.plugins("agy"), [own("wiki", None, "1.0.0", true)]);
    assert_eq!(fake.files("agy", "wiki"), files);
    assert!(!backup.exists());
    assert_eq!(count(&alone, "plugin_pending").await, 0);
    assert!(marked(&alone).await.is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_start_goes_on_removing() {
    let (mut alone, _) = with_one_left().await;
    assert_eq!(marked(&alone).await, ["jira: CODEX: codex said no"]);
    let tries = alone.count("codex remove jira");
    alone.fake.fail("codex", "remove", "codex still says no");
    alone.restart().await;
    alone.quiet().await;
    assert_eq!(marked(&alone).await, ["jira: CODEX: codex still says no"]);
    assert_eq!(alone.count("codex remove jira"), tries + 1);
    assert!(alone.hubs_copies("claude").is_empty());
    assert_eq!(alone.hubs_copies("codex"), ["jira on"]);
    alone.fake.mend("codex", "remove");
    alone.restart().await;
    alone.quiet().await;
    assert!(alone.stored().is_empty());
    assert!(alone.hubs_copies("codex").is_empty());
    assert!(marked(&alone).await.is_empty());
    assert!(alone.set().await.is_empty());

    let gone = "INSERT INTO plugin_removals (plugin, error) VALUES ('Jira', 'no'), ('other', NULL)";
    alone.db(|c| c.execute(gone, [])).await;
    let before = alone.fake.calls();
    alone.restart().await;
    assert!(alone.jobs().is_empty());
    assert!(marked(&alone).await.is_empty());
    alone.quiet().await;
    assert_eq!(alone.fake.calls(), before);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_start_goes_on_removing_but_not_the_own_copies() {
    let (mut alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    alone.put_in_store(&id, "jira", &SKILLS);
    alone.put("claude", "jira", true);
    let of_codex = own("jira", Some("qa"), "1.0.0", true);
    let of_agy = own("jira", None, "1.0.0", true);
    alone.fake.put("codex", of_codex.clone());
    alone.fake.put("agy", of_agy.clone());
    let files = alone.fake.files("agy", "jira");
    let backup = alone.backup("agy");
    alone.put_backup("agy", &files);
    alone.leave_failed("jira", "codex", true, Some("qa")).await;
    alone.leave_failed("jira", "agy", true, Some("")).await;
    let untried = "UPDATE plugin_pending SET had_ours = 0, error = NULL";
    alone.db(|c| c.execute(untried, [])).await;
    let first = "UPDATE agents SET name_key = '0' WHERE id = 'claude'";
    alone.db(|c| c.execute(first, [])).await;
    let held = alone.fake.hold("claude", "remove");
    alone.begin(alone.plugins.uninstall("jira".into())).await;
    alone.held_at("claude", "remove").await;
    alone.plugins.shutdown().await;
    assert_eq!(marked(&alone).await, ["jira"]);
    assert_eq!(count(&alone, "plugin_pending").await, 2);
    held.add_permits(9);

    alone.restart().await;
    alone.quiet().await;
    let left = ["codex", "agy"].map(|kind| alone.fake.plugins(kind));
    assert_eq!(left, [[of_codex], [of_agy]]);
    assert_eq!(alone.fake.files("agy", "jira"), files);
    assert!(alone.hubs_copies("claude").is_empty());
    assert!(alone.stored().is_empty());
    assert!(!backup.exists());
    assert!(marked(&alone).await.is_empty());
    assert_eq!(count(&alone, "plugin_pending").await, 0);
    let changes = alone.changes();
    let is_install = |call: &&String| call.contains("install_copy");
    assert_eq!(changes.iter().filter(is_install).count(), 0, "{changes:?}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_removal_that_took_too_long() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    let before = alone.changes().len();
    alone.fake.hold("claude", "remove");
    let removing = alone.begin(alone.plugins.uninstall("jira".into())).await;
    alone.held_at("claude", "remove").await;
    alone.time_passes(LIMIT).await;
    let failed = alone.end_of(&removing).await.unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    alone.quiet().await;
    assert_eq!(marked(&alone).await, ["jira: This took too long."]);
    look_often(&alone).await;
    assert!(alone.hubs_copies("agy").is_empty());
    assert_eq!(alone.hubs_copies("claude"), ["jira on"]);
    assert_eq!(alone.hubs_copies("codex"), ["jira on"]);
    assert_eq!(alone.changes()[before..], REMOVALS[..2]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn installing_it_again_keeps_it() {
    let (alone, id) = with_one_left().await;
    let (plugins, fake) = (&alone.plugins, &alone.fake);
    let marker = alone.marker("jira");
    let other = alone.add_jira("other").await;
    let press = |market: &str| plugins.install(market.into(), "jira".into());
    assert_eq!(press(&other).await, Err(Refused::SameName));
    assert_eq!(marked(&alone).await, ["jira: CODEX: codex said no"]);

    let held = fake.hold("codex", "remove");
    let again = alone.begin(plugins.uninstall("jira".into())).await;
    alone.held_at("codex", "remove").await;
    assert_eq!(press(&id).await, Err(Refused::AlreadyInstalled));
    assert_eq!(press(&other).await, Err(Refused::SameName));
    assert_eq!(marked(&alone).await, ["jira"]);
    held.add_permits(9);
    assert!(alone.end_of(&again).await.is_some());
    let held = fake.hold("claude", "turn_on");
    let before_it = alone
        .begin(plugins.install(id.clone(), "wiki".into()))
        .await;
    alone.held_at("claude", "turn_on").await;
    let waiting = alone.begin(plugins.uninstall("jira".into())).await;
    assert_eq!(press(&id).await, Err(Refused::AlreadyInstalled));
    assert_eq!(marked(&alone).await, ["jira"]);
    held.add_permits(9);
    assert_eq!(alone.end_of(&before_it).await, None);
    assert!(alone.end_of(&waiting).await.is_some());

    fake.fail("agy", "install_copy", "agy said no");
    alone.put_setting("codex", "jira", false).await;
    let forget = "DELETE FROM plugin_settings WHERE agent_id = 'claude'";
    alone.db(|c| c.execute(forget, [])).await;
    alone.publish("qa", &offering("qa", &["wiki"]));
    assert_eq!(alone.refresh(&id).await, None);
    alone.git.fail(&url_of("qa"), "gone");
    let before = alone.changes().len();
    let job = alone.begin(press(&id)).await;
    assert!(marked(&alone).await.is_empty());
    let failed = alone.end_of(&job).await.unwrap();
    assert_eq!(failed["kind"], "settle");
    assert_eq!(failed["failures"][0]["message"], "agy said no");
    assert_eq!(alone.jobs(), [failed]);
    let mut set = alone.set().await;
    set.retain(|row| row.contains("jira"));
    assert_eq!(set, ["agy jira on", "claude jira on", "codex jira on"]);
    assert_eq!(alone.hubs_copies("claude"), ["jira on", "wiki on"]);
    assert_eq!(alone.hubs_copies("codex"), ["jira on", "wiki on"]);
    assert_eq!(alone.left_by_plugin().await, ["agy jira on - agy said no"]);
    assert_eq!(alone.marker("jira"), marker);
    let changes = alone.changes().split_off(before);
    assert!(!changes.iter().any(|c| c.contains("remove")), "{changes:?}");
    fake.mend("agy", "install_copy");
    assert_eq!(alone.settle("agy").await, None);
    assert_eq!(press(&id).await, Err(Refused::NotFound));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_that_cannot_use_it_stays_without_it() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    alone.git.commit(&url_of("qa"), &[("jira/.mcp.json", MCP)]);
    assert_eq!(alone.refresh(&id).await, None);
    alone.fake.cannot_use("claude", "odd");
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.fake.fail("codex", "remove", "codex said no");
    assert!(alone.uninstall("jira").await.is_some());
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.set().await, ["agy jira on", "codex jira on"]);
    assert!(alone.hubs_copies("claude").is_empty());
    assert_eq!(alone.hubs_copies("agy"), ["jira on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn keeping_one_that_was_going_keeps_its_switch() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.set_auto("jira", false).await;
    alone.fake.fail("claude", "remove", "no");
    assert!(alone.uninstall("jira").await.is_some());
    alone.fake.mend("claude", "remove");
    assert_eq!(alone.take(&id, "jira").await, None);
    let now = row(&alone.list().await, "jira");
    assert_eq!(now["removing"], serde_json::Value::Null);
    assert_eq!(now["autoUpdate"], false);
    alone.plugins.shutdown().await;
}
