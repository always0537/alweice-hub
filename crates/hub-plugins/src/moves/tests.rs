use std::fs;

use hub_agent_base::plugins::Found;
use serde_json::json;

use super::*;
use crate::alone::jira::IDS;
use crate::alone::{Alone, url_of};
use crate::testing::{
    MCP, SKILL, failures, files_of, found, offering, own, read_files, row, some_files,
};

const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const EVERYWHERE: [(&str, bool); 3] = [("claude", true), ("codex", true), ("agy", true)];

async fn to_move(alone: &Alone, agent: &str) -> Vec<Value> {
    let answer = alone.outside(agent).await;
    assert_eq!(answer["error"], Value::Null);
    let rows = answer["plugins"].as_array().unwrap().iter();
    rows.map(|row| row["move"].clone()).collect()
}

async fn is_installed(alone: &Alone) -> bool {
    row(&alone.list().await, "jira")["installed"] == true
}

fn sorted(failures: &Value) -> Vec<Value> {
    let mut failures = failures.as_array().unwrap().clone();
    failures.sort_by_key(|failed| failed.to_string());
    failures
}

#[tokio::test]
async fn moves_to_the_hub() {
    for has_own in [true, false] {
        let mut own = vec![("claude", true), ("agy", true)];
        own.extend(has_own.then_some(("codex", true)));
        let alone = Alone::with_own(KINDS, &own).await;
        alone.switch_in_project("claude", "p", "jira", false).await;
        let others = &to_move(&alone, "a").await[0]["others"];
        assert_eq!(*others, json!(["b", "c"]));
        assert_eq!(alone.move_in(&["c", "a", "c"]).await, None);
        assert_eq!(alone.has("claude"), ["ours 3.0.0 true"]);
        assert_eq!(alone.has("agy"), ["ours 3.0.0 true"]);
        let codex = if has_own {
            "own 1.0.0 true"
        } else {
            "ours 3.0.0 true"
        };
        assert_eq!(alone.has("codex"), [codex]);
        let is_changed = alone.changes().iter().any(|call| call.starts_with("codex"));
        assert_eq!(is_changed, !has_own);
        let row = row(&alone.list().await, "jira");
        assert_eq!(row["installed"], true);
        assert_eq!(row["version"], "3.0.0");
        let left = match has_own {
            true => vec![json!({
                "marketplace": alone.market().await, "plugin": "jira", "version": "3.0.0",
                "unchecked": false, "savedData": false, "unknownSource": false,
                "alsoHub": false, "stays": null, "others": [],
            })],
            false => vec![],
        };
        assert_eq!(to_move(&alone, "b").await, left);
        assert!(alone.switched_in_projects().await.is_empty());
        assert!(alone.pending().await.is_empty());
        assert!(alone.has_folder());
        assert!(!alone.backup("c").exists());
        alone.plugins.shutdown().await;
    }

    let alone = Alone::with_own(KINDS, &[("claude", true), ("codex", false)]).await;
    let ours = Found {
        version: Some("3.0.0".into()),
        ..found("jira", true, false)
    };
    alone.fake.put("claude", ours);
    assert_eq!(alone.move_in(&["a", "b"]).await, None);
    assert_eq!(alone.has("claude"), ["ours 3.0.0 false"]);
    assert_eq!(alone.has("codex"), ["ours 3.0.0 false"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn moves_to_the_installed_one() {
    let alone = Alone::with_own(KINDS, &[("claude", true), ("codex", false)]).await;
    alone.put_version("2.0.0").await;
    alone.fake.put("agy", found("jira", true, true));
    alone.switch_in_project("claude", "p", "jira", false).await;
    let packed = || fs::read(alone.inner().store().join("plugins/jira/.alweice-hub.json")).unwrap();
    let before = packed();
    let update = &row(&alone.list().await, "jira")["update"];
    assert_eq!(update["version"], "3.0.0");
    assert_eq!(alone.move_in(&["a"]).await, None);
    assert_eq!(alone.has("claude"), ["ours 2.0.0 true"]);
    assert_eq!(alone.has("codex"), ["own 1.0.0 false"]);
    assert_eq!(alone.fake.plugins("agy"), [found("jira", true, true)]);
    assert_eq!(packed(), before);
    assert_eq!(alone.switched_in_projects().await, ["claude p jira 0"]);

    alone.publish("qa", &offering("qa", &[]));
    assert_eq!(alone.refresh(&alone.market().await).await, None);
    assert_eq!(alone.move_in(&["b"]).await, None);
    assert_eq!(alone.has("codex"), ["ours 2.0.0 false"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_others_get_nothing_when_nothing_is_moved() {
    let alone = Alone::with_own(KINDS, &[("claude", true)]).await;
    alone.fake.fail("claude", "install_copy", "claude said no");
    let why = json!([["a", "claude said no"]]);
    assert_eq!(failures(alone.move_in(&["a"]).await), why);
    alone.assert_untouched().await;
    assert!(alone.has("codex").is_empty() && alone.has("agy").is_empty());
    let changes = alone.changes();
    let is_expected = |call: &String| call.starts_with("claude ") || call.contains(" convert ");
    assert!(changes.iter().all(is_expected), "{changes:?}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn another_one_that_fails_can_be_tried_again() {
    let alone = Alone::with_own(KINDS, &[("claude", true)]).await;
    alone
        .fake
        .fail_times("codex", "install_copy", "codex said no", 2);
    let why = json!([["b", "codex said no"]]);
    assert_eq!(failures(alone.move_in(&["a"]).await), why);
    assert_eq!(alone.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(alone.has("agy"), ["ours 3.0.0 true"]);
    assert!(alone.has("codex").is_empty());
    assert_eq!(alone.left().await, ["b jira true - false codex said no"]);
    assert_eq!(alone.settle("b").await, None);
    assert_eq!(alone.has("codex"), ["ours 3.0.0 true"]);
    assert!(alone.pending().await.is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_stop_does_not_keep_it_from_the_others() {
    for cut in ["claude", "codex"] {
        let mut alone = Alone::with_own(KINDS, &[("claude", false)]).await;
        let held = alone.fake.hold(cut, "install_copy");
        alone.begin_move(&["a"]).await;
        alone.held_at(cut, "install_copy").await;
        alone.plugins.shutdown().await;
        held.add_permits(9);
        alone.go_on().await;
        assert_eq!(alone.has("claude"), ["ours 3.0.0 false"], "{cut}");
        assert_eq!(alone.has("codex"), ["ours 3.0.0 true"], "{cut}");
        assert_eq!(alone.has("agy"), ["ours 3.0.0 true"], "{cut}");
        assert!(alone.pending().await.is_empty(), "{cut}");
        alone.plugins.shutdown().await;
    }
}

#[tokio::test]
async fn moves_that_are_refused() {
    let alone = Alone::with_ids(&KINDS[..2]).await;
    let names = ["jira", "extra", "taken", "nobody"];
    let files = [
        ("jira/skills/a/SKILL.md", SKILL),
        ("extra/skills/a/SKILL.md", SKILL),
        ("taken/skills/a/SKILL.md", SKILL),
        ("nobody/skills/a/SKILL.md", SKILL),
        ("extra/agents/x.md", "x"),
    ];
    let market = alone.add("qa", &offering("qa", &names), &files).await;
    alone.put_in_store("01ANOTHER", "taken", &[("skills/a/SKILL.md", SKILL)]);
    for name in ["jira", "extra", "taken"] {
        alone
            .fake
            .put("claude", own(name, Some("qa"), "1.0.0", true));
    }
    let elsewhere = own("jira", Some("elsewhere"), "1.0.0", true);
    alone.fake.put("codex", elsewhere);

    let all = &IDS[..2];
    for (market, plugin, agents, why) in [
        ("01NOSUCH", "jira", all, Refused::NotFound),
        (&market, "none", all, Refused::NotFound),
        (&market, "jira", &[], Refused::NothingToMove),
        (&market, "jira", &["01NOSUCH"], Refused::NothingToMove),
        (&market, "jira", &["b"], Refused::NothingToMove),
        (&market, "nobody", all, Refused::NothingToMove),
        (&market, "extra", all, Refused::CantInstall),
        (&market, "taken", all, Refused::SameName),
    ] {
        let ids = agents.iter().map(|id| id.to_string()).collect();
        let asked = alone
            .plugins
            .move_to_hub(market.into(), plugin.into(), ids, None);
        assert_eq!(asked.await, Err(why), "{market} {plugin} {agents:?}");
    }
    assert!(alone.jobs().is_empty());
    assert!(alone.changes().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_move_is_a_job() {
    let alone = Alone::with_own(KINDS, &[("claude", true), ("codex", true)]).await;
    let held = alone.fake.hold("claude", "install_copy");
    let id = alone.begin_move(&["a"]).await;
    alone.held_at("claude", "install_copy").await;
    assert_eq!(
        alone.jobs(),
        [json!({
            "id": id, "kind": "move", "plugin": "jira", "marketplace": alone.market().await,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "moving",
            "error": null, "failures": [],
        })]
    );
    assert_eq!(alone.begin_move(&["a"]).await, id);
    assert_eq!(alone.shown_as_left().await[0], Value::Null);
    assert_eq!(alone.pending().await.len(), 2);
    let other = alone.begin_move(&["b"]).await;
    assert_ne!(other, id);
    held.add_permits(9);
    assert_eq!(alone.end_of(&other).await, None);
    assert_eq!(alone.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(alone.has("codex"), ["ours 3.0.0 true"]);
    alone.plugins.shutdown().await;
}

async fn far(more: &[(&str, &str)]) -> Alone {
    let alone = Alone::with_own(KINDS, &[("claude", true)]).await;
    let mut files = vec![("skills/a/SKILL.md", SKILL)];
    files.extend(more);
    alone.git.commit(&url_of("far"), &files);
    let mut offered = offering("qa", &["jira"]);
    offered["plugins"][0]["source"] = json!({ "source": "url", "url": url_of("far") });
    alone.publish("qa", &offered);
    assert_eq!(alone.refresh(&alone.market().await).await, None);
    assert_eq!(to_move(&alone, "a").await[0]["unchecked"], true);
    alone
}

#[tokio::test]
async fn a_move_downloads_what_is_elsewhere() {
    let alone = far(&[]).await;
    let downloading = alone.git.hold(&url_of("far"));
    let held = alone.fake.hold("claude", "install_copy");
    let id = alone.begin_move(&["a"]).await;
    let step = || alone.job(&id).unwrap()["step"].clone();
    assert_eq!(step(), "downloading");
    alone.downloading(&url_of("far")).await;
    assert_eq!(step(), "downloading");
    downloading.add_permits(9);
    alone.held_at("claude", "install_copy").await;
    assert_eq!(step(), "moving");
    held.add_permits(9);
    assert_eq!(alone.end_of(&id).await, None);
    let has = alone.has("claude");
    assert_eq!(has.len(), 1);
    assert!(has[0].starts_with("ours "), "{has:?}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn looks_again_before_moving() {
    let alone = Alone::with_own(KINDS, &EVERYWHERE).await;
    let held = alone.git.hold(&url_of("qa"));
    let refresh = alone.plugins.refresh(alone.market().await);
    alone.begin(refresh).await;
    let id = alone.begin_move(&IDS).await;
    assert_eq!(alone.job(&id).unwrap()["state"], "waiting");
    alone.fake.take("claude", "jira");
    alone.fake.take("agy", "jira");
    let other_hub = Found {
        from_other_hub: true,
        ..own("jira", None, "1.0.0", true)
    };
    alone.fake.put("agy", other_hub.clone());
    held.add_permits(9);
    let failed = failures(alone.end_of(&id).await);
    let expected = [
        json!(["a", "Your own copy is not installed any more."]),
        json!(["c", "Installed by another Alweice Hub."]),
    ];
    assert_eq!(sorted(&failed), expected);
    assert_eq!(alone.has("claude"), [""; 0]);
    assert_eq!(alone.has("codex"), ["ours 3.0.0 true"]);
    assert_eq!(alone.fake.plugins("agy"), [other_hub]);
    alone.plugins.shutdown().await;

    let alone = Alone::with_own(KINDS, &[("codex", true)]).await;
    let elsewhere = own("jira", Some("elsewhere"), "1.0.0", true);
    alone.fake.put("claude", elsewhere);
    alone.fake.fail("agy", "list", "agy cannot be read");
    let failed = failures(alone.move_in(&IDS).await);
    let expected = [
        json!(["a", "Installed from elsewhere."]),
        json!(["c", "agy cannot be read"]),
    ];
    assert_eq!(sorted(&failed), expected);
    assert_eq!(alone.has("codex"), ["ours 3.0.0 true"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_move_that_ends_early() {
    let alone = far(&[("agents/x.md", "x")]).await;
    let failed = alone.move_in(&["a"]).await.unwrap();
    assert_eq!(failed["error"]["code"], "CANT_INSTALL");
    alone.assert_untouched().await;
    alone.plugins.shutdown().await;

    let alone = far(&[]).await;
    alone.git.fail(&url_of("far"), "gone");
    let failed = alone.move_in(&["a"]).await.unwrap();
    assert_eq!(failed["error"]["code"], "DOWNLOAD_FAILED");
    alone.assert_untouched().await;
    alone.plugins.shutdown().await;

    let alone = far(&[(".mcp.json", MCP)]).await;
    alone.fake.cannot_use("claude", "odd");
    let why = "This agent can't use this plugin's MCP server.";
    let failed = failures(alone.move_in(&["a"]).await);
    assert_eq!(failed, json!([["a", why]]));
    alone.assert_untouched().await;
    assert!(alone.changes().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn nothing_moved_leaves_nothing() {
    let alone = Alone::with_own(KINDS, &[("codex", true), ("agy", true)]).await;
    for kind in ["codex", "agy"] {
        alone.fake.fail(kind, "install_copy", "it said no");
    }
    let why = json!([["b", "it said no"], ["c", "it said no"]]);
    assert_eq!(failures(alone.move_in(&["b", "c"]).await), why);
    assert!(!is_installed(&alone).await);
    assert!(!alone.has_folder());
    assert!(!alone.backup("c").exists());
    alone.assert_untouched().await;

    alone.put_version("2.0.0").await;
    alone.switch_in_project("claude", "p", "jira", false).await;
    failures(alone.move_in(&["b", "c"]).await);
    assert!(is_installed(&alone).await);
    assert!(alone.has_folder());
    assert_eq!(alone.switched_in_projects().await.len(), 1);
    assert_eq!(alone.has("codex"), ["own 1.0.0 true"]);
    alone.plugins.shutdown().await;

    let alone = Alone::with_own(KINDS, &[("agy", true)]).await;
    alone.lose_own("agy", "c").await;
    assert!(is_installed(&alone).await);
    assert_eq!(alone.pending().await.len(), 1);
    assert_eq!(alone.backed_up("c"), Some(some_files()));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_agent_does_not_stop_the_rest() {
    let alone = Alone::with_own(KINDS, &EVERYWHERE).await;
    alone
        .fake
        .fail_times("codex", "install_copy", "codex said no", 1);
    assert_eq!(alone.move_in(&IDS).await, None);
    for kind in KINDS {
        assert_eq!(alone.has(kind), ["ours 3.0.0 true"], "{kind}");
    }
    alone.plugins.shutdown().await;

    let alone = Alone::with_own(KINDS, &EVERYWHERE).await;
    let why = "codex said no to me@example.com";
    alone.fake.fail_times("codex", "install_copy", why, 2);
    let failed = alone.move_in(&IDS).await;
    let message = &failed.as_ref().unwrap()["error"]["message"];
    assert_eq!(message, "Couldn't change B");
    let why = json!([["b", "codex said no to [email]"]]);
    assert_eq!(failures(failed), why);
    assert_eq!(alone.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(alone.has("codex"), ["own 1.0.0 true"]);
    assert_eq!(alone.has("agy"), ["ours 3.0.0 true"]);
    assert!(alone.pending().await.is_empty());
    alone.plugins.shutdown().await;

    let alone = Alone::with_own(KINDS, &EVERYWHERE).await;
    alone.fake.break_own("agy", None);
    alone
        .fake
        .fail_times("agy", "install_copy", "agy said no", 1);
    alone.fake.fail_times("agy", "put_back", "nor this", 1);
    let why = json!([["c", "Your own copy was put back."]]);
    assert_eq!(failures(alone.move_in(&IDS).await), why);
    assert_eq!(
        alone.changes_of("agy", 0),
        [
            "agy back_up jira",
            "agy install_copy jira",
            "agy put_back jira",
            "agy put_back jira"
        ]
    );
    assert_eq!(alone.has("agy"), ["own 1.0.0 true"]);
    assert_eq!(alone.fake.files("agy", "jira"), some_files());
    assert_eq!(alone.has("claude"), ["ours 3.0.0 true"]);
    assert!(alone.pending().await.is_empty());
    assert!(!alone.backup("c").exists());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_update_left_undone_becomes_a_move() {
    let alone = Alone::with_own(KINDS, &[("codex", true)]).await;
    alone.put_version("2.0.0").await;
    alone.fake.put("codex", found("jira", true, true));
    alone.leave("b", false, None, true).await;
    alone
        .db(|c| pending::set_error(c, "b", "jira", "codex said no"))
        .await;
    assert_eq!(alone.move_in(&["b"]).await, None);
    assert_eq!(alone.has("codex"), ["ours 2.0.0 false"]);
    assert!(alone.pending().await.is_empty());
    assert_eq!(
        alone.changes(),
        [
            "codex install_copy jira",
            "codex set_on jira false",
            "codex remove_own jira qa"
        ]
    );
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_update_left_undone_without_the_hubs_copy() {
    for had_ours in [false, true] {
        for (kind, agent) in [("agy", "c"), ("codex", "b")] {
            let alone = Alone::with_own(KINDS, &[(kind, true)]).await;
            alone.put_version("2.0.0").await;
            alone.leave(agent, false, None, had_ours).await;
            alone
                .db(|c| pending::set_error(c, agent, "jira", "it said no"))
                .await;
            assert_eq!(alone.move_in(&[agent]).await, None);
            assert_eq!(alone.has(kind), ["ours 2.0.0 true"], "{kind} {had_ours}");
            assert!(alone.pending().await.is_empty());
            assert!(!alone.backup("c").exists());
            alone.plugins.shutdown().await;
        }
    }
}

#[tokio::test]
async fn a_move_goes_by_what_the_user_has_now() {
    for has_backup in [true, false] {
        let mut alone = Alone::with_own(KINDS, &[("agy", false)]).await;
        let first = files_of("1.0.0", "the first");
        alone.fake.set_files("agy", "jira", first.clone());
        if has_backup {
            alone.lose_own("agy", "c").await;
            assert_eq!(read_files(&alone.backup("c")), first);
        } else {
            alone.put_version("2.0.0").await;
            alone.leave("c", false, Some(""), false).await;
        }
        alone.fake.reset("agy");
        let newer = files_of("5.0.0", "another one, which is newer");
        alone.fake.put("agy", own("jira", None, "5.0.0", true));
        alone.fake.set_files("agy", "jira", newer);
        if has_backup {
            alone.go_on().await;
        } else {
            assert_eq!(alone.move_in(&["c"]).await, None);
        }
        let version = if has_backup { "3.0.0" } else { "2.0.0" };
        assert_eq!(alone.has("agy"), [format!("ours {version} true")]);
        assert!(alone.pending().await.is_empty());
        alone.plugins.shutdown().await;
    }

    for (kind, agent) in [("claude", "a"), ("codex", "b")] {
        let alone = Alone::with_own(KINDS, &[(kind, false)]).await;
        alone.put_version("2.0.0").await;
        alone.leave(agent, true, Some("qa"), false).await;
        alone.fake.fail_times(kind, "list", "it cannot be read", 2);
        assert_eq!(alone.settle(agent).await, None);
        assert_eq!(alone.has(kind), ["ours 2.0.0 false"], "{kind}");
        alone.plugins.shutdown().await;
    }
}
