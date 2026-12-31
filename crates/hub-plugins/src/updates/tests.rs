use std::fs;

use serde_json::{Value, json};

use super::*;
use crate::alone::{Alone, url_of};
use crate::service::LIMIT;
use crate::testing::{MCP, SKILL, failures, found, offering, row, states};

const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const SKILLS: [(&str, &str); 1] = [("skills/a/SKILL.md", SKILL)];

#[tokio::test]
async fn what_was_off_stays_off() {
    let alone = Alone::with_installed(KINDS).await;
    for agent in ["a", "b"] {
        assert_eq!(alone.switch("jira", agent, false).await, None);
    }
    for (kind, on) in [("claude", true), ("codex", true), ("agy", false)] {
        alone.switch_in_project(kind, "p", "jira", on).await;
    }
    let before = alone.switched_in_projects().await;
    assert_eq!(before.len(), 3);
    alone.offer_version(2, &[]).await;
    assert_eq!(alone.update().await, None);
    assert_eq!(alone.in_store("jira"), "2");
    let shown = states(&alone.list().await, "jira");
    assert_eq!(shown, ["off", "off", "on"]);
    assert_eq!(alone.copy("codex"), Some((true, false)));
    assert_eq!(alone.switched_in_projects().await, before);
    assert!(alone.pending().await.is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn updates_that_are_refused() {
    let alone = Alone::with_ids(&["claude"]).await;
    alone.git.commit(&url_of("far"), &SKILLS);
    let mut offered = offering("qa", &["same", "gone", "hooked", "away"]);
    offered["plugins"][3]["source"] = json!({ "source": "url", "url": url_of("far") });
    let files = [
        ("same/skills/a/SKILL.md", SKILL),
        ("gone/skills/a/SKILL.md", SKILL),
        ("hooked/skills/a/SKILL.md", SKILL),
    ];
    let id = alone.add("qa", &offered, &files).await;
    for name in ["same", "gone", "hooked", "away"] {
        assert_eq!(alone.take(&id, name).await, None, "{name}");
    }
    offered["plugins"].as_array_mut().unwrap().remove(1);
    let files = [("gone/x.md", "x"), ("hooked/hooks/hooks.json", "{}")];
    alone.git.commit(&url_of("qa"), &files);
    alone.publish("qa", &offered);
    refresh_and_check(&alone).await;
    let forgotten = alone.db(|c| c.execute("DELETE FROM plugin_checks", []));
    assert_eq!(forgotten.await, 1);

    let calls = alone.fake.calls();
    for (name, why) in [
        ("none", Refused::NotFound),
        ("same", Refused::NoUpdate),
        ("gone", Refused::NoUpdate),
        ("away", Refused::NoUpdate),
        ("hooked", Refused::CantInstall),
    ] {
        let refused = alone.plugins.update(name.into()).await;
        assert_eq!(refused, Err(why), "{name}");
    }
    assert!(alone.jobs().is_empty());
    assert_eq!(alone.fake.calls(), calls);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn retries_that_are_refused() {
    let alone = Alone::with_installed(KINDS).await;
    let away = alone.home().join(".claude-away");
    alone.add_agent_at("d", "claude", Some(&away)).await;
    alone.fake.fail("codex", "list", "codex cannot be read");
    let hint = alone.list().await["agents"][3]["reason"].clone();
    let hint = hint.as_str().unwrap().to_string();
    let cannot_be_read = "codex cannot be read";
    for (plugin, agent, why) in [
        ("none", "a", Refused::NotFound),
        ("jira", "01NOSUCH", Refused::NotFound),
        ("jira", "d", Refused::Unavailable(hint)),
        ("jira", "b", Refused::Unavailable(cannot_be_read.into())),
    ] {
        let refused = alone.plugins.settle(plugin.into(), agent.into()).await;
        assert_eq!(refused, Err(why), "{plugin} {agent}");
    }
    assert!(alone.jobs().is_empty());
    assert!(alone.pending().await.is_empty());

    alone.leave("b", false, None, true).await;
    let failed = failures(alone.settle("b").await);
    assert_eq!(failed, json!([["b", cannot_be_read]]));
    let left = format!("b jira false - true {cannot_be_read}");
    assert_eq!(alone.left().await, [left]);
    alone.plugins.shutdown().await;
}

async fn begin_update(alone: &Alone) -> String {
    alone.begin(alone.plugins.update("jira".into())).await
}

#[tokio::test]
async fn an_update_is_a_job() {
    let alone = Alone::with_installed(KINDS).await;
    alone.offer_version(2, &[]).await;
    let held = alone.fake.hold("codex", "install_copy");
    let id = begin_update(&alone).await;
    alone.held_at("codex", "install_copy").await;
    assert_eq!(
        alone.jobs(),
        [json!({
            "id": id, "kind": "update", "plugin": "jira", "marketplace": alone.market().await,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "updating",
            "error": null, "failures": [],
        })]
    );
    assert_eq!(begin_update(&alone).await, id);
    held.add_permits(9);
    assert_eq!(alone.end_of(&id).await, None);
    let again = alone.plugins.update("jira".into()).await;
    assert_eq!(again, Err(Refused::NoUpdate));
    alone.plugins.shutdown().await;
}

async fn refresh_and_check(alone: &Alone) {
    assert_eq!(alone.refresh(&alone.market().await).await, None);
    let is_over = || !alone.inner().lock().checks.is_running();
    alone.until("the check to end", is_over).await;
}

async fn far_and_newer() -> Alone {
    let alone = Alone::with_ids(&["codex"]).await;
    alone.fake.turn_on_copies("codex");
    alone.git.commit(&url_of("far"), &SKILLS);
    let mut offered = offering("qa", &["jira"]);
    offered["plugins"][0]["source"] = json!({ "source": "url", "url": url_of("far") });
    let id = alone.add("qa", &offered, &[]).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    let newer = format!("{SKILL}2");
    let files = [("skills/a/SKILL.md", &*newer)];
    alone.git.commit(&url_of("far"), &files);
    refresh_and_check(&alone).await;
    let update = shown(&alone, "update").await;
    assert!(
        update.is_object() && update["blocked"].is_null(),
        "{update}"
    );
    alone
}

async fn shown(alone: &Alone, field: &str) -> Value {
    row(&alone.list().await, "jira")[field].clone()
}

#[tokio::test]
async fn an_update_downloads_what_is_elsewhere() {
    let alone = far_and_newer().await;
    let downloading = alone.git.hold(&url_of("far"));
    let held = alone.fake.hold("codex", "install_copy");
    let id = begin_update(&alone).await;
    let step = || alone.job(&id).unwrap()["step"].clone();
    assert_eq!(step(), "downloading");
    alone.downloading(&url_of("far")).await;
    assert_eq!(step(), "downloading");
    downloading.add_permits(9);
    alone.held_at("codex", "install_copy").await;
    assert_eq!(step(), "updating");
    held.add_permits(9);
    assert_eq!(alone.end_of(&id).await, None);
    assert_eq!(alone.in_store("jira"), "2");
    assert_eq!(shown(&alone, "update").await, Value::Null);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_update_that_ends_early() {
    let alone = far_and_newer().await;
    let far = url_of("far");
    let before = alone.fake.plugins("codex");
    let ends_as_before = async |job: &str, code: &str| {
        let failed = alone.end_of(job).await.unwrap();
        assert_eq!(failed["error"]["code"], code);
        let skill = alone.inner().store().join("plugins/jira/skills/a/SKILL.md");
        assert_eq!(fs::read_to_string(skill).unwrap(), SKILL, "{code}");
        assert_eq!(alone.fake.plugins("codex"), before, "{code}");
        assert!(alone.pending().await.is_empty(), "{code}");
        assert_eq!(states(&alone.list().await, "jira"), ["on"], "{code}");
        assert!(alone.work().is_empty(), "{code}");
    };

    alone.git.fail(&far, "gone");
    let job = begin_update(&alone).await;
    ends_as_before(&job, "DOWNLOAD_FAILED").await;
    alone.git.mend(&far);

    let held = alone.git.hold(&far);
    let job = begin_update(&alone).await;
    alone.downloading(&far).await;
    alone.time_passes(LIMIT).await;
    ends_as_before(&job, "TIMED_OUT").await;
    held.add_permits(99);

    alone.git.commit(&far, &[("agents/x.md", "x")]);
    let job = begin_update(&alone).await;
    ends_as_before(&job, "CANT_INSTALL").await;
    let update = shown(&alone, "update").await;
    assert_eq!(update["blocked"], "extras");
    assert_eq!(update["extras"], json!(["agents"]));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_update_clears_the_failed_check() {
    let alone = far_and_newer().await;
    let far = url_of("far");
    let found = "SELECT result FROM plugin_checks";
    let found: String = alone.db(|c| c.query_row(found, [], |r| r.get(0))).await;
    alone.git.fail(&far, "gone");
    refresh_and_check(&alone).await;
    let why = shown(&alone, "updateError").await;
    assert!(why.is_string());
    let put_back = "INSERT INTO plugin_checks (marketplace_id, plugin, commit_id, result)
                    SELECT id, 'jira', commit_id, ?1 FROM plugin_marketplaces";
    alone.db(move |c| c.execute(put_back, [&found])).await;

    let failed = alone.update().await.unwrap();
    assert_eq!(failed["error"]["code"], "DOWNLOAD_FAILED");
    assert_eq!(shown(&alone, "updateError").await, why);
    alone.git.mend(&far);
    assert_eq!(alone.update().await, None);
    assert_eq!(shown(&alone, "updateError").await, Value::Null);
    assert_eq!(alone.in_store("jira"), "2");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_that_cannot_use_the_new_one() {
    let alone = Alone::with_installed(KINDS).await;
    alone.offer_version(2, &[("jira/.mcp.json", MCP)]).await;
    alone.fake.cannot_use("claude", "odd");
    alone.fake.cannot_use("codex", "odd");
    assert_eq!(alone.update().await, None);
    assert_eq!(alone.in_store("jira"), "2");
    let shown = async || states(&alone.list().await, "jira");
    assert_eq!(shown().await, ["cant_use", "cant_use", "on"]);
    assert_eq!(alone.copy("codex"), Some((true, false)));
    assert_eq!(alone.copy("agy"), Some((true, true)));
    assert!(alone.pending().await.is_empty());

    alone
        .git
        .commit_without(&url_of("qa"), "jira/.mcp.json", &[]);
    alone.offer_version(3, &[]).await;
    assert_eq!(alone.update().await, None);
    assert_eq!(shown().await, ["off", "off", "on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_an_agent_cannot_use_can_only_be_turned_off() {
    let alone = Alone::with_installed(KINDS).await;
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
    alone.put_in_store("01GONE", "odd", &files);
    alone.fake.put("claude", found("odd", true, true));
    alone.fake.cannot_use("claude", "odd");
    let failed = failures(alone.switch("odd", "a", true).await);
    let why = "This agent can't use this plugin's MCP server.";
    assert_eq!(failed, json!([["a", why]]));
    assert_eq!(alone.switch("odd", "a", false).await, None);
    assert_eq!(alone.fake.ours("claude", "odd"), Some(false));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_agent_does_not_stop_the_rest() {
    let alone = Alone::with_installed(KINDS).await;
    alone.offer_version(2, &[]).await;
    let why = "codex said no to me@example.com";
    alone.fake.fail_times("codex", "install_copy", why, 2);
    let failed = alone.update().await;
    let message = &failed.as_ref().unwrap()["error"]["message"];
    assert_eq!(message, "Couldn't change B");
    let why = "codex said no to [email]";
    assert_eq!(failures(failed), json!([["b", why]]));
    assert_eq!(alone.in_store("jira"), "2");
    assert_eq!(alone.copy("codex"), Some((false, true)));
    assert_eq!(alone.copy("agy"), Some((true, true)));
    assert_eq!(alone.left().await, [format!("b jira true - true {why}")]);

    alone.offer_version(3, &[]).await;
    alone.fake.fail_times("codex", "install_copy", "no", 1);
    assert_eq!(alone.update().await, None);
    assert_eq!(alone.copy("codex"), Some((true, true)));
    assert!(alone.pending().await.is_empty());

    alone.offer_version(4, &[]).await;
    alone.fake.fail("claude", "list", "claude cannot be read");
    alone.fake.fail("codex", "list", "codex cannot be read");
    let failed = failures(alone.update().await);
    assert_eq!(failed, json!([["b", "codex cannot be read"]]));
    assert_eq!(alone.in_store("jira"), "4");
    assert_eq!(alone.copy("agy"), Some((true, true)));
    assert!(alone.pending().await.is_empty());
    assert_eq!(alone.copy("codex"), Some((false, true)));
    assert_eq!(alone.has("codex"), ["ours 3.0.0 true"]);
    alone.plugins.shutdown().await;
}
