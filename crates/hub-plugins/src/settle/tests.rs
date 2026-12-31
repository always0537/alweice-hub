use std::fs;
use std::ops::Deref;

use hub_agent_base::plugins::{Found, Marker};
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::alone::Alone;
use crate::alone::jira::IDS;
use crate::service::SETTLE_LIMIT;
use crate::testing::{
    Files, MCP, SKILL, failures, files_of, found, names_in, offering, own, some_files, states,
    versioned, write,
};

#[tokio::test]
async fn a_try_again_installs_what_is_not_there() {
    let alone = Alone::start_with(&["claude", "agy"], |_| {}).await;
    alone.fake.have_one_per_name("agy");
    alone.put_in_store("01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    for (agent, has) in [("claude", Some(false)), ("agy", None)] {
        let again = alone.plugins.settle("jira".into(), agent.into());
        assert_eq!(alone.ended(again).await, None);
        assert_eq!(alone.fake.ours(agent, "jira"), has);
    }
    alone.plugins.shutdown().await;
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const BESIDE: &str = "codex";
const ONLY: &str = "agy";
const ID: &str = IDS[0];

struct Hub {
    alone: Alone,
    kind: &'static str,
}

impl Deref for Hub {
    type Target = Alone;

    fn deref(&self) -> &Alone {
        &self.alone
    }
}

impl Hub {
    async fn new(kind: &'static str, on: bool) -> Hub {
        let alone = Alone::with_ids(&[kind]).await;
        match kind {
            ONLY => alone.fake.have_one_per_name(kind),
            _ => alone.fake.turn_on_copies(kind),
        }
        let version = versioned("3.0.0");
        let files = [
            ("jira/skills/a/SKILL.md", "newer"),
            ("jira/.claude-plugin/plugin.json", &*version),
        ];
        alone.add("qa", &offering("qa", &["jira"]), &files).await;
        alone.put_version("2.0.0").await;
        let from = (kind != ONLY).then_some("qa");
        alone.fake.put(kind, own("jira", from, "1.0.0", on));
        Hub { alone, kind }
    }

    async fn put_row(&self, on: bool, had_ours: bool) {
        let from = if self.kind == ONLY { "" } else { "qa" };
        self.leave(ID, on, Some(from), had_ours).await;
    }

    async fn settle(&self) -> Option<String> {
        let failed = self.alone.settle(ID).await?;
        let failed = failures(Some(failed));
        assert_eq!(failed.as_array().unwrap().len(), 1, "{failed}");
        assert_eq!(failed[0][0], ID);
        Some(failed[0][1].as_str().unwrap().to_string())
    }

    fn has(&self) -> Vec<String> {
        let packed = Marker::read(&self.inner().store().join("plugins/jira"));
        for plugin in self.fake.plugins(self.kind) {
            assert!(!plugin.ours || plugin.packed == packed, "{plugin:?}");
        }
        self.alone.has(self.kind)
    }

    fn changes(&self, before: usize) -> Vec<String> {
        let calls = self.changes_of(self.kind, before).into_iter();
        let of_it = |call: String| call.split_once(' ').unwrap().1.to_string();
        calls.map(of_it).collect()
    }

    fn assert_backup(&self, files: Option<&Files>) {
        assert_eq!(self.backed_up(ID).as_ref(), files);
    }

    async fn shown(&self) -> Value {
        self.shown_as_left().await[0].clone()
    }
}

#[tokio::test]
async fn settles_a_move_side_by_side() {
    for on in [true, false] {
        let hub = Hub::new(BESIDE, on).await;
        hub.put_row(on, false).await;
        assert_eq!(hub.settle().await, None);
        let set_on = format!("set_on jira {on}");
        assert_eq!(
            hub.changes(0),
            ["install_copy jira", &set_on, "remove_own jira qa"]
        );
        assert_eq!(hub.has(), [format!("ours 2.0.0 {on}")]);
        assert!(hub.left().await.is_empty());
        hub.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn a_move_that_fails_side_by_side() {
    let hub = Hub::new(BESIDE, false).await;
    let fake = &hub.fake;
    for step in ["install_copy", "install_copy done", "set_on"] {
        hub.put_row(false, false).await;
        fake.fail(BESIDE, step, "codex said no");
        let why = hub.settle().await;
        assert_eq!(why.as_deref(), Some("codex said no"), "{step}");
        assert_eq!(hub.has(), ["own 1.0.0 false"], "{step}");
        assert!(hub.left().await.is_empty(), "{step}");
        fake.mend(BESIDE, step);
    }

    hub.put_row(false, false).await;
    fake.fail(BESIDE, "set_on", "codex said no");
    fake.fail(BESIDE, "remove", "nor this");
    assert_eq!(hub.settle().await.as_deref(), Some("codex said no"));
    assert_eq!(hub.has(), ["own 1.0.0 false", "ours 2.0.0 true"]);
    assert_eq!(hub.left().await, ["a jira false 'qa' false codex said no"]);
    assert_eq!(hub.shown().await, json!({ "error": "codex said no" }));
    fake.mend(BESIDE, "remove");
    fake.mend(BESIDE, "set_on");
    assert_eq!(hub.settle().await, None);
    assert_eq!(hub.has(), ["ours 2.0.0 false"]);
    assert!(hub.left().await.is_empty());

    fake.put(BESIDE, own("jira", Some("qa"), "1.0.0", false));
    fake.with_only_own(BESIDE, "jira");
    hub.put_row(false, false).await;
    fake.fail(BESIDE, "set_on", "codex said no");
    let held = fake.hold(BESIDE, "remove");
    let job = hub.begin_settling(ID).await;
    hub.held_at(BESIDE, "remove").await;
    fake.fail(BESIDE, "list", "it cannot be read");
    held.add_permits(9);
    assert!(hub.end_of(&job).await.is_some());
    assert_eq!(hub.has(), ["own 1.0.0 false"]);
    let left = hub.left().await;
    assert_eq!(left.len(), 1);
    assert!(left[0].starts_with("a jira false 'qa' false "), "{left:?}");
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_failed_move_leaves_the_hubs_copy_that_was_there() {
    let hub = Hub::new(BESIDE, true).await;
    hub.put_row(true, true).await;
    hub.fake.put(BESIDE, found("jira", true, false));
    hub.fake.fail(BESIDE, "set_on", "codex said no");
    assert_eq!(hub.settle().await.as_deref(), Some("codex said no"));
    let calls = hub.changes(0);
    let removes = calls.iter().any(|call| call.starts_with("remove"));
    assert!(!removes, "{calls:?}");
    assert_eq!(hub.has(), ["own 1.0.0 true", "ours 2.0.0 true"]);
    assert_eq!(hub.left().await, ["a jira true 'qa' true codex said no"]);
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn a_move_that_fails_after_a_stop_keeps_the_own_copy() {
    let mut hub = Hub::new(BESIDE, true).await;
    hub.put_row(true, false).await;
    let held = hub.fake.hold(BESIDE, "install_copy done");
    hub.begin_settling(ID).await;
    hub.held_at(BESIDE, "install_copy done").await;
    hub.plugins.shutdown().await;
    held.add_permits(9);
    assert_eq!(hub.has(), ["own 1.0.0 true", "ours 2.0.0 true"]);
    hub.fake.fail(BESIDE, "set_on", "codex said no");
    hub.alone.go_on().await;
    assert_eq!(hub.has(), ["own 1.0.0 true"]);
    assert!(hub.left().await.is_empty());
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn an_own_copy_that_cannot_be_removed_is_tried_again() {
    let hub = Hub::new(BESIDE, true).await;
    hub.put_row(true, false).await;
    hub.fake.fail(BESIDE, "remove_own", "it is in use");
    assert_eq!(hub.settle().await.as_deref(), Some("it is in use"));
    assert_eq!(hub.has(), ["own 1.0.0 true", "ours 2.0.0 true"]);
    assert_eq!(hub.left().await, ["a jira true 'qa' false it is in use"]);
    assert_eq!(hub.shown().await, json!({ "error": "it is in use" }));
    hub.fake.mend(BESIDE, "remove_own");
    assert_eq!(hub.settle().await, None);
    assert_eq!(hub.has(), ["ours 2.0.0 true"]);
    assert!(hub.left().await.is_empty());
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn the_only_copy_left_is_not_removed() {
    let hub = Hub::new(BESIDE, true).await;
    hub.put_row(true, false).await;
    let held = hub.fake.hold(BESIDE, "set_on");
    let job = hub.begin_settling(ID).await;
    hub.held_at(BESIDE, "set_on").await;
    hub.fake.with_only_ours(BESIDE, "jira");
    hub.fake.fail(BESIDE, "set_on", "codex said no");
    held.add_permits(9);
    assert!(hub.end_of(&job).await.is_some());
    assert_eq!(hub.has(), ["ours 2.0.0 true"]);
    let left = hub.left().await;
    assert_eq!(left.len(), 1);
    assert!(left[0].starts_with("a jira true 'qa' false "), "{left:?}");
    hub.plugins.shutdown().await;

    for kind in [BESIDE, ONLY] {
        let mut hub = Hub::new(kind, true).await;
        hub.put_row(true, false).await;
        if kind == ONLY {
            hub.put_backup(ID, &some_files());
            hub.fake.take(ONLY, "jira");
        } else {
            hub.fake.put(BESIDE, found("jira", true, true));
        }
        fs::remove_dir_all(hub.inner().store().join("plugins/jira")).unwrap();
        hub.alone.go_on().await;
        assert_eq!(hub.has(), ["own 1.0.0 true"], "{kind}");
        assert!(hub.left().await.is_empty(), "{kind}");
        hub.assert_backup(None);
        hub.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn an_agent_that_cannot_use_it_keeps_its_own() {
    for kind in [BESIDE, ONLY] {
        let hub = Hub::new(kind, true).await;
        write(&hub.inner().store(), "plugins/jira/.mcp.json", MCP);
        hub.fake.cannot_use(kind, "odd");
        hub.put_row(true, false).await;
        let why = "This agent can't use this plugin's MCP server.";
        assert_eq!(hub.settle().await.as_deref(), Some(why), "{kind}");
        assert_eq!(hub.changes(0), [""; 0], "{kind}");
        assert_eq!(hub.has(), ["own 1.0.0 true"], "{kind}");
        assert!(hub.left().await.is_empty(), "{kind}");
        hub.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn settles_a_move_of_the_only_copy() {
    for on in [true, false] {
        let hub = Hub::new(ONLY, on).await;
        hub.put_row(on, false).await;
        let held = hub.fake.hold(ONLY, "install_copy");
        let job = hub.begin_settling(ID).await;
        hub.held_at(ONLY, "install_copy").await;
        hub.assert_backup(Some(&some_files()));
        held.add_permits(9);
        assert_eq!(hub.end_of(&job).await, None);
        let set_on = format!("set_on jira {on}");
        assert_eq!(
            hub.changes(0),
            ["back_up jira", "install_copy jira", &set_on]
        );
        let expected: &[&str] = if on { &["ours 2.0.0 true"] } else { &[] };
        assert_eq!(hub.has(), expected);
        assert!(hub.left().await.is_empty());
        hub.assert_backup(None);
        assert!(hub.has_new_folder());
        hub.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn a_list_that_cannot_be_read_after_a_failure() {
    let hub = Hub::new(ONLY, true).await;
    hub.put_row(true, false).await;
    hub.fake.break_own(ONLY, None);
    hub.fake.fail_times(ONLY, "install_copy", "agy said no", 1);
    let held = hub.fake.hold(ONLY, "install_copy");
    let job = hub.begin_settling(ID).await;
    hub.held_at(ONLY, "install_copy").await;
    hub.fake.fail_times(ONLY, "list", "it cannot be read", 1);
    let before = hub.alone.changes().len();
    held.add_permits(9);
    assert_eq!(hub.end_of(&job).await, None);
    assert_eq!(hub.changes(before)[0], "put_back jira");
    assert_eq!(hub.has(), ["ours 2.0.0 true"]);
    hub.assert_backup(None);
    hub.plugins.shutdown().await;

    let hub = Hub::new(ONLY, true).await;
    hub.put_row(true, false).await;
    hub.put_backup(ID, &some_files());
    hub.fake.fail(ONLY, "list", "it cannot be read");
    assert_eq!(hub.settle().await.as_deref(), Some("it cannot be read"));
    assert_eq!(hub.changes(0), [""; 0]);
    assert_eq!(hub.left().await, ["a jira true '' false it cannot be read"]);
    hub.assert_backup(Some(&some_files()));
    hub.plugins.shutdown().await;
}

async fn stop_at(kind: &'static str, on: bool, cut: &str, fails: bool) {
    let what = format!("{kind} {on} {cut}");
    let mut hub = Hub::new(kind, on).await;
    hub.put_row(on, false).await;
    if fails {
        hub.fake.break_own(kind, None);
        hub.fake.fail_times(kind, "install_copy", "agy said no", 1);
    }
    let held = hub.fake.hold(kind, cut);
    hub.begin_settling(ID).await;
    hub.held_at(kind, cut).await;
    hub.plugins.shutdown().await;
    let is_backed_up = names_in(&hub.backup(ID)) == ["plugin.json", "skills"];
    let is_done = kind == ONLY && !on && cut == "set_on done";
    assert!(!hub.has().is_empty() || is_backed_up || is_done, "{what}");
    held.add_permits(99);
    hub.alone.go_on().await;
    let moved: &[&str] = match (on, kind) {
        (true, _) => &["ours 2.0.0 true"],
        (false, ONLY) => &[],
        (false, _) => &["ours 2.0.0 false"],
    };
    let has = hub.has();
    let has_own_files = hub.fake.files(kind, "jira") == some_files();
    let is_back = fails && has == ["own 1.0.0 true"] && has_own_files;
    let is_moved = has == moved || (fails && has == ["ours 2.0.0 true"]);
    assert!(is_moved || is_back, "{what}: {has:?}");
    assert!(hub.left().await.is_empty(), "{what}");
    hub.assert_backup(None);
    assert_eq!(hub.jobs().is_empty(), !is_back, "{what}");
    hub.plugins.shutdown().await;
}

async fn all_of(mut tasks: JoinSet<()>) {
    while let Some(done) = tasks.join_next().await {
        done.unwrap();
    }
}

#[tokio::test]
async fn a_move_goes_on_after_a_stop() {
    let beside = ["install_copy", "set_on", "remove_own"].map(|step| (BESIDE, step, false));
    let only = ["back_up", "install_copy", "set_on"].map(|step| (ONLY, step, false));
    let steps = [&beside[..], &only, &[(ONLY, "put_back", true)]].concat();
    let mut tasks = JoinSet::new();
    for on in [true, false] {
        for part in steps.chunks(4) {
            let part = part.to_vec();
            tasks.spawn(async move {
                for (kind, step, fails) in part {
                    stop_at(kind, on, step, fails).await;
                    stop_at(kind, on, &format!("{step} done"), fails).await;
                }
            });
        }
    }
    all_of(tasks).await;
}

#[tokio::test]
async fn a_move_left_over_takes_the_new_content() {
    let hub = Hub::new(BESIDE, false).await;
    hub.put_row(false, false).await;
    hub.fake.fail(BESIDE, "remove_own", "it is in use");
    assert!(hub.settle().await.is_some());
    hub.fake.mend(BESIDE, "remove_own");
    let before = hub.alone.changes().len();
    assert_eq!(hub.update().await, None);
    assert_eq!(
        hub.changes(before),
        [
            "install_copy jira",
            "set_on jira false",
            "remove_own jira qa"
        ]
    );
    assert_eq!(hub.has(), ["ours 3.0.0 false"]);
    assert!(hub.left().await.is_empty());
    hub.plugins.shutdown().await;
}

#[tokio::test]
async fn an_earlier_backup_is_not_put_back() {
    let alone = Alone::with_own(KINDS, &[("agy", true)]).await;
    let old: Files = [("plugin.json".to_string(), "old".to_string())].into();
    alone.put_backup("c", &old);
    alone.fake.break_own("agy", None);
    alone.fake.fail("agy", "install_copy", "agy said no");
    failures(alone.move_in(&["c"]).await);
    assert_eq!(alone.fake.files("agy", "jira"), some_files());
    assert_eq!(alone.has("agy"), ["own 1.0.0 true"]);
    assert!(!alone.backup("c").exists());
    alone.fake.mend("agy", "install_copy");

    // Only Windows keeps a folder with an open file in it from being moved.
    if cfg!(windows) {
        alone.put_backup("c", &old);
        let open = fs::File::open(alone.backup("c").join("plugin.json")).unwrap();
        let before = alone.changes().len();
        let failed = failures(alone.move_in(&["c"]).await);
        let why = failed[0][1].as_str().unwrap();
        assert!(
            why.starts_with("An earlier backup can't be deleted: "),
            "{why}"
        );
        assert_eq!(alone.changes().len(), before);
        assert_eq!(alone.backed_up("c"), Some(old));
        alone.assert_untouched().await;
        drop(open);
    }
    assert_eq!(alone.move_in(&["c"]).await, None);
    assert_eq!(alone.has("agy"), ["ours 3.0.0 true"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_newer_own_copy_is_moved_not_put_back() {
    let newer = files_of("5.0.0", "another one, which is newer");
    for restarts in [false, true] {
        let mut alone = Alone::installed_since(KINDS, "5.0.0", &newer).await;
        let before = alone.changes().len();
        let held = alone.fake.hold("agy", "install_copy");
        if restarts {
            alone.restart().await;
        } else {
            alone.begin_settling("c").await;
        }
        alone.held_at("agy", "install_copy").await;
        assert_eq!(alone.backed_up("c").as_ref(), Some(&newer));
        held.add_permits(9);
        alone.until("the job", || alone.jobs().is_empty()).await;
        assert_eq!(
            alone.changes_of("agy", before),
            [
                "agy compare jira",
                "agy back_up jira",
                "agy install_copy jira",
                "agy set_on jira true"
            ]
        );
        assert_eq!(alone.has("agy"), ["ours 3.0.0 true"]);
        assert!(alone.pending().await.is_empty());
        assert!(!alone.backup("c").exists());
        alone.plugins.shutdown().await;
    }

    let alone = Alone::installed_since(KINDS, "5.0.0", &newer).await;
    alone.fake.fail("agy", "install_copy", "agy said no");
    failures(alone.settle("c").await);
    assert_eq!(alone.has("agy"), ["own 5.0.0 true"]);
    assert_eq!(alone.fake.files("agy", "jira"), newer);
    alone.plugins.shutdown().await;

    let broken = files_of("1.0.0", "broken");
    let alone = Alone::installed_since(KINDS, "1.0.0", &broken).await;
    let before = alone.changes().len();
    assert_eq!(alone.settle("c").await, None);
    assert_eq!(
        alone.changes_of("agy", before)[..2],
        ["agy compare jira", "agy put_back jira"]
    );
    assert_eq!(alone.has("agy"), ["ours 3.0.0 true"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_second_try_goes_by_the_first() {
    let alone = Alone::with_own(KINDS, &[("agy", false)]).await;
    alone.fake.break_own("agy", None);
    alone
        .fake
        .fail_times("agy", "install_copy", "agy said no", 1);
    assert_eq!(alone.move_in(&["c"]).await, None);
    assert_eq!(
        alone.changes_of("agy", 0),
        [
            "agy back_up jira",
            "agy install_copy jira",
            "agy put_back jira",
            "agy back_up jira",
            "agy install_copy jira",
            "agy set_on jira false"
        ]
    );
    assert_eq!(alone.has("agy"), [""; 0]);
    alone.plugins.shutdown().await;

    let alone = Alone::with_own(KINDS, &[("agy", false)]).await;
    alone.put_version("2.0.0").await;
    alone.leave("c", true, Some(""), false).await;
    alone.fake.break_own("agy", None);
    alone
        .fake
        .fail_times("agy", "install_copy", "agy said no", 1);
    assert_eq!(alone.settle("c").await, None);
    assert_eq!(alone.has("agy"), [""; 0]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_switch_during_a_move_has_the_last_word() {
    for on in [true, false] {
        let alone = Alone::with_own(KINDS, &[("codex", !on)]).await;
        alone.put_version("2.0.0").await;
        let ours = Found {
            version: Some("2.0.0".into()),
            ..found("jira", true, !on)
        };
        alone.fake.put("codex", ours);
        alone.leave("b", !on, Some("qa"), false).await;
        alone.leave("c", !on, Some(""), false).await;
        alone.put_backup("c", &files_of("1.0.0", "the first"));
        for agent in ["b", "c"] {
            assert_eq!(alone.switch("jira", agent, on).await, None);
        }
        assert_eq!(alone.has("codex"), [format!("ours 2.0.0 {on}")]);
        let agy: &[&str] = if on { &["ours 2.0.0 true"] } else { &[] };
        assert_eq!(alone.has("agy"), agy);
        assert!(alone.pending().await.is_empty());
        alone.plugins.shutdown().await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Backup {
    None,
    Same,
    Older,
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    TryAgain,
    Restart,
    MoveAgain,
    Remove,
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    at: usize,
    own: Option<bool>,
    ours: Option<bool>,
    row: bool,
    backup: Backup,
    action: Action,
    installs: bool,
}

impl Cell {
    fn all() -> Vec<Cell> {
        let states = [Some(true), Some(false), None];
        let backups = [Backup::None, Backup::Same, Backup::Older, Backup::Whole];
        let actions = [
            Action::TryAgain,
            Action::Restart,
            Action::MoveAgain,
            Action::Remove,
        ];
        let mut cells = Vec::new();
        for at in [1, 2] {
            for (own, ours) in states.iter().flat_map(|a| states.map(|b| (*a, b))) {
                for backup in backups {
                    for row in [true, false] {
                        for action in actions {
                            for installs in [true, false] {
                                cells.push(Cell {
                                    at,
                                    own,
                                    ours,
                                    row,
                                    backup,
                                    action,
                                    installs,
                                });
                            }
                        }
                    }
                }
            }
        }
        cells.retain(Cell::can_be);
        cells
    }

    fn is_by_name(&self) -> bool {
        self.at == 2
    }

    fn can_be(&self) -> bool {
        let is_by_name = self.is_by_name();
        let has_both = is_by_name && self.own.is_some() && self.ours.is_some();
        let has_none_to_have = !is_by_name && self.backup != Backup::None;
        let differs_from_nothing =
            self.own.is_none() && [Backup::Older, Backup::Whole].contains(&self.backup);
        let is_refused = self.action == Action::MoveAgain && self.own.is_none();
        !(has_both || has_none_to_have || differs_from_nothing || is_refused)
    }

    fn own_files(&self) -> Files {
        match self.backup {
            Backup::Older => files_of("5.0.0", "another one, which is newer"),
            _ => files_of("1.0.0", "the first"),
        }
    }

    async fn set_up(&self, alone: &Alone) {
        let kind = KINDS[self.at];
        alone.fake.reset(kind);
        for table in ["plugin_pending", "plugin_settings"] {
            let sql = format!("DELETE FROM {table}");
            alone.db(move |c| c.execute(&sql, [])).await;
        }
        let _ = fs::remove_dir_all(&alone.inner().backups().root);
        if alone.stored().is_empty() {
            alone.put_version("2.0.0").await;
        }
        let from = (!self.is_by_name()).then_some("qa");
        if let Some(on) = self.own {
            let version = match self.backup {
                Backup::Older => "5.0.0",
                _ => "1.0.0",
            };
            alone.fake.put(kind, own("jira", from, version, on));
            let files = match self.backup {
                Backup::Whole => files_of("1.0.0", "broken"),
                _ => self.own_files(),
            };
            alone.fake.set_files(kind, "jira", files);
        }
        let ours = |on: bool| Found {
            packed: Some(alone.marker("jira")),
            ..found("jira", true, on)
        };
        if let Some(on) = self.ours {
            let version = Some("2.0.0".into());
            let ours = ours(on);
            alone.fake.put(kind, Found { version, ..ours });
        }
        for other in ["claude", "codex"] {
            let has_ours = alone.fake.ours(other, "jira").is_some();
            if other != kind && !has_ours {
                alone.fake.put(other, ours(true));
            }
        }
        if self.backup != Backup::None {
            alone.put_backup("c", &files_of("1.0.0", "the first"));
        }
        let from = from.unwrap_or_default();
        alone.leave(IDS[self.at], self.row, Some(from), false).await;
        if !self.installs {
            alone.fake.fail(kind, "install_copy", "it said no");
            let broken = files_of("1.0.0", "broken");
            alone.fake.break_own(kind, Some(broken));
        }
    }

    async fn act(&self, alone: &mut Alone) -> bool {
        let id = IDS[self.at];
        let failed = match self.action {
            Action::Restart => {
                alone.go_on().await;
                return alone.jobs().is_empty();
            }
            Action::TryAgain => alone.settle(id).await,
            Action::MoveAgain => alone.move_in(&[id]).await,
            Action::Remove => alone.uninstall("jira").await,
        };
        failed.is_none()
    }

    async fn check(&self, alone: &mut Alone) {
        self.set_up(alone).await;
        let worked = self.act(alone).await;
        let kind = KINDS[self.at];
        let has = alone.fake.plugins(kind);
        let own = has.iter().find(|p| !p.ours);
        let ours = has.iter().find(|p| p.ours);
        let is_backed_up = alone.backup("c").exists();
        let what = format!("{self:?}: worked {worked}, {has:?}, backed up {is_backed_up}");

        let is_in_agent = self.own.is_some() && self.backup != Backup::Whole;
        let is_to_be_on = match self.own {
            Some(on) if is_in_agent && self.ours.is_none() => on,
            _ => self.row,
        };
        if is_in_agent && self.own == Some(true) {
            assert!(!has.is_empty() || is_backed_up, "none left: {what}");
        }
        if !is_to_be_on {
            assert!(ours.is_none_or(|p| !p.enabled), "turned on: {what}");
            let was_off = is_in_agent && self.own == Some(false);
            assert!(
                !was_off || own.is_none_or(|p| !p.enabled),
                "turned on: {what}"
            );
        }
        let had_own = self.own.is_some() || self.backup != Backup::None;
        if !worked && had_own {
            assert!(own.is_some() || is_backed_up, "lost: {what}");
        }
        if own.is_some() && self.is_by_name() {
            assert_eq!(alone.fake.files(kind, "jira"), self.own_files(), "{what}");
        }

        let is_left = !alone.pending().await.is_empty();
        if self.action == Action::Remove {
            assert!(worked && ours.is_none() && !is_left, "{what}");
            assert_eq!(own.is_some(), had_own, "{what}");
            assert_eq!(is_backed_up, self.backup == Backup::Older, "{what}");
        } else if worked {
            let is_not_installed = self.is_by_name() && !is_to_be_on;
            assert!(own.is_none() && !is_left && !is_backed_up, "{what}");
            assert_eq!(ours.is_none(), is_not_installed, "{what}");
            assert!(ours.is_none_or(|p| p.enabled == is_to_be_on), "{what}");
        } else {
            let puts_back = self.action == Action::Restart && self.is_by_name();
            assert!(!self.installs || puts_back, "{what}");
        }
    }
}

#[tokio::test]
async fn every_way_a_move_goes_on() {
    let cells = Cell::all();
    let mut tasks = JoinSet::new();
    for part in cells.chunks(cells.len().div_ceil(6)) {
        let part = part.to_vec();
        tasks.spawn(async move {
            let mut alone = Alone::with_own(KINDS, &[]).await;
            for cell in part {
                cell.check(&mut alone).await;
            }
            alone.plugins.shutdown().await;
        });
    }
    all_of(tasks).await;
}

const CUTS: [&str; 3] = ["install_copy", "install_copy done", "set_on done"];

fn is_done_the_second_time(cut: &str) -> bool {
    cut == "install_copy done"
}

#[tokio::test]
async fn an_update_goes_on_after_a_failure() {
    for cut in CUTS {
        let alone = Alone::with_installed(KINDS).await;
        assert_eq!(alone.switch("jira", "b", false).await, None);
        alone.offer_version(2, &[]).await;
        alone.fake.fail_times("codex", cut, "no", 1);
        assert_eq!(alone.update().await, None, "{cut}");
        assert_eq!(alone.copy("codex"), Some((true, false)), "{cut}");
        assert!(alone.pending().await.is_empty(), "{cut}");

        alone.offer_version(3, &[]).await;
        alone.fake.fail_times("codex", cut, "no", 2);
        let failed = alone.update().await;
        if is_done_the_second_time(cut) {
            assert_eq!(failed, None);
        } else {
            failures(failed);
            assert_eq!(alone.left().await, ["b jira false - true no"], "{cut}");
            assert_eq!(alone.settle("b").await, None, "{cut}");
        }
        alone.fake.mend("codex", cut);
        assert_eq!(alone.copy("codex"), Some((true, false)), "{cut}");
        assert!(alone.pending().await.is_empty(), "{cut}");
        alone.plugins.shutdown().await;
    }
}

async fn takes_too_long(alone: &Alone, kind: &str, cut: &str) {
    alone.held_at(kind, cut).await;
    alone.fake.hold(kind, cut);
    alone.time_passes(SETTLE_LIMIT).await;
}

#[tokio::test]
async fn an_update_goes_on_after_it_took_too_long() {
    for cut in CUTS {
        let alone = Alone::with_installed(KINDS).await;
        assert_eq!(alone.switch("jira", "b", false).await, None);
        alone.offer_version(2, &[]).await;
        alone.fake.hold("codex", cut);
        let job = alone.begin(alone.plugins.update("jira".into())).await;
        takes_too_long(&alone, "codex", cut).await;
        if is_done_the_second_time(cut) {
            assert_eq!(alone.end_of(&job).await, None);
        } else {
            takes_too_long(&alone, "codex", cut).await;
            let failed = failures(alone.end_of(&job).await);
            assert_eq!(failed[0][1], "This took too long.");
            alone.fake.hold("codex", cut).add_permits(9);
            assert_eq!(alone.settle("b").await, None, "{cut}");
        }
        assert_eq!(alone.copy("codex"), Some((true, false)), "{cut}");
        assert!(alone.pending().await.is_empty(), "{cut}");
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn each_agent_has_its_own_time() {
    let alone = Alone::with_installed(KINDS).await;
    assert_eq!(alone.switch("jira", "b", false).await, None);
    alone.offer_version(2, &[]).await;
    let limit = alone.knobs.limit;
    assert!(SETTLE_LIMIT < limit && limit < 2 * SETTLE_LIMIT);
    alone.fake.hold("codex", "install_copy");
    let job = alone.begin(alone.plugins.update("jira".into())).await;
    for _ in 0..2 {
        takes_too_long(&alone, "codex", "install_copy").await;
    }
    let why = "This took too long.";
    let failed = alone.end_of(&job).await;
    assert_eq!(failures(failed), json!([["b", why]]));
    assert_eq!(alone.copy("agy"), Some((true, true)));
    let left = format!("b jira false - true {why}");
    assert_eq!(alone.left().await, [left]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_update_goes_on_after_a_stop() {
    for cut in CUTS {
        let mut alone = Alone::with_installed(KINDS).await;
        assert_eq!(alone.switch("jira", "b", false).await, None);
        alone.offer_version(2, &[]).await;
        let held = alone.fake.hold("codex", cut);
        alone.begin(alone.plugins.update("jira".into())).await;
        alone.held_at("codex", cut).await;
        let there = match cut {
            "install_copy" => (false, false),
            "install_copy done" => (true, true),
            _ => (true, false),
        };
        assert_eq!(alone.copy("codex"), Some(there), "{cut}");
        assert_eq!(alone.pending().await.len(), 2, "{cut}");
        alone.plugins.shutdown().await;
        held.add_permits(9);
        alone.restart().await;
        alone.until("the job", || alone.jobs().is_empty()).await;
        assert_eq!(alone.in_store("jira"), "2", "{cut}");
        assert_eq!(alone.copy("codex"), Some((true, false)), "{cut}");
        assert_eq!(alone.copy("agy"), Some((true, true)), "{cut}");
        let shown = states(&alone.list().await, "jira");
        assert_eq!(shown, ["on", "off", "on"], "{cut}");
        assert!(alone.pending().await.is_empty(), "{cut}");
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn tries_one_agent_again() {
    let alone = Alone::with_installed(KINDS).await;
    let (plugins, fake) = (&alone.plugins, &alone.fake);
    assert_eq!(alone.switch("jira", "b", false).await, None);
    alone.offer_version(2, &[]).await;
    fake.fail_times("codex", "set_on", "no", 2);
    failures(alone.update().await);
    assert_eq!(alone.copy("codex"), Some((true, true)));

    let held = fake.hold("codex", "set_on");
    let settle = || alone.begin(plugins.settle("JIRA".into(), "b".into()));
    let before = alone.changes().len();
    let job = settle().await;
    alone.held_at("codex", "set_on").await;
    assert_eq!(
        alone.jobs(),
        [json!({
            "id": job, "kind": "settle", "plugin": "jira", "marketplace": alone.market().await,
            "agent": "b", "project": null, "url": null, "state": "running",
            "step": "updating",
            "error": null, "failures": [],
        })]
    );
    assert_eq!(settle().await, job);
    held.add_permits(9);
    assert_eq!(alone.end_of(&job).await, None);
    assert_eq!(alone.copy("codex"), Some((true, false)));
    assert_eq!(alone.changes()[before..], ["codex set_on jira false"]);
    assert!(alone.pending().await.is_empty());

    for (version, on) in [(3, false), (4, true)] {
        assert_eq!(alone.switch("jira", "b", on).await, None);
        alone.offer_version(version, &[]).await;
        fake.fail("codex", "list", "cannot read it");
        failures(alone.update().await);
        fake.mend("codex", "list");
        assert_eq!(alone.copy("codex"), Some((false, on)));
        assert!(alone.pending().await.is_empty());
        assert_eq!(alone.settle("b").await, None);
        assert_eq!(alone.copy("codex"), Some((true, on)));
        assert!(alone.pending().await.is_empty());
    }
    assert_eq!(alone.switch("jira", "c", false).await, None);
    alone.offer_version(5, &[]).await;
    fake.fail("agy", "list", "cannot read it");
    failures(alone.update().await);
    fake.mend("agy", "list");
    assert!(!alone.has_new_folder());
    assert_eq!(alone.settle("c").await, None);
    assert!(alone.has_new_folder());
    assert_eq!(alone.copy("agy"), None);
    plugins.shutdown().await;
}

#[tokio::test]
async fn the_start_goes_on_with_what_was_left() {
    let mut alone = Alone::with_installed(KINDS).await;
    let (calls, before) = (alone.fake.calls().len(), alone.changes().len());
    alone.restart().await;
    let has_looked = || alone.fake.calls().len() >= calls + 3;
    alone.until("the look", has_looked).await;
    assert!(alone.jobs().is_empty());
    assert_eq!(alone.fake.calls().len(), calls + 3);
    assert_eq!(alone.changes().len(), before);

    alone.leave("b", false, None, true).await;
    alone.leave("c", true, None, true).await;
    let held = alone.fake.hold("codex", "list");
    alone.fake.fail("agy", "set_on", "agy said no");
    alone.restart().await;
    let refresh = alone.plugins.refresh(alone.market().await);
    let refreshing = alone.begin(refresh).await;
    let shown = alone.jobs();
    let first = shown[0]["id"].as_str().unwrap();
    assert_eq!(
        shown[0],
        json!({
            "id": first, "kind": "settle", "plugin": null, "marketplace": null,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "updating",
            "error": null, "failures": [],
        })
    );
    assert_eq!(shown[1]["id"], refreshing.as_str());
    assert_eq!(shown[1]["state"], "waiting");
    held.add_permits(9);
    let failed = alone.end_of(first).await;
    assert_eq!(failures(failed), json!([["c", "agy said no"]]));
    assert_eq!(
        alone.changes()[before..],
        ["codex set_on jira false", "agy set_on jira true"]
    );
    assert_eq!(alone.copy("codex"), Some((true, false)));
    assert_eq!(alone.left().await, ["c jira true - true agy said no"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_switch_goes_before_what_was_left() {
    let alone = Alone::with_installed(KINDS).await;
    for agent in ["b", "c"] {
        assert_eq!(alone.switch("jira", agent, false).await, None);
    }
    alone.offer_version(2, &[]).await;
    alone.fake.fail_times("codex", "install_copy", "no", 2);
    alone.fake.fail_times("agy", "convert", "no", 2);
    failures(alone.update().await);
    assert_eq!(alone.pending().await.len(), 2);
    for (agent, kind) in [("b", "codex"), ("c", "agy")] {
        assert_eq!(alone.switch("jira", agent, true).await, None);
        assert_eq!(alone.copy(kind), Some((true, true)), "{kind}");
    }
    assert!(alone.has_new_folder());
    assert!(alone.pending().await.is_empty());

    alone.offer_version(3, &[]).await;
    alone.fake.fail_times("codex", "install_copy", "no", 4);
    failures(alone.update().await);
    failures(alone.switch("jira", "b", false).await);
    assert_eq!(alone.left().await, ["b jira false - true no"]);
    assert_eq!(alone.settle("b").await, None);
    assert_eq!(alone.copy("codex"), Some((true, false)));
    alone.plugins.shutdown().await;
}
