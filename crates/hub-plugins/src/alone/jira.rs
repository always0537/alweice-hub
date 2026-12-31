use std::fs;
use std::path::PathBuf;

use hub_agent::adapters;
use hub_agent_base::plugins::{Found, Marker};
use serde_json::Value;

use super::{Alone, url_of};
use crate::pending::{self, Pending};
use crate::testing::{
    Files, SKILL, failures, files_of, names_in, offering, own, read_files, row, versioned, write,
};

pub const IDS: [&str; 3] = ["a", "b", "c"];

impl Alone {
    pub async fn with_ids(kinds: &[&str]) -> Alone {
        let alone = Alone::start_with(&[], |_| {}).await;
        for (kind, id) in kinds.iter().zip(IDS) {
            alone.install_cli(kind);
            fs::create_dir_all(alone.default_dir(kind)).unwrap();
            alone.add_agent_at(id, kind, None).await;
        }
        alone
    }

    async fn unlike_each_other(kinds: [&str; 3]) -> Alone {
        let alone = Alone::with_ids(&kinds).await;
        let [_, turning_on, by_name] = kinds;
        alone.fake.turn_on_copies(turning_on);
        alone.fake.have_one_per_name(by_name);
        alone
    }

    pub async fn with_own(kinds: [&str; 3], with_own: &[(&str, bool)]) -> Alone {
        let alone = Alone::unlike_each_other(kinds).await;
        let version = versioned("3.0.0");
        let files = [
            ("jira/skills/a/SKILL.md", SKILL),
            ("jira/.claude-plugin/plugin.json", &*version),
        ];
        alone.add("qa", &offering("qa", &["jira"]), &files).await;
        for (kind, on) in with_own {
            let from = (*kind != kinds[2]).then_some("qa");
            alone.fake.put(kind, own("jira", from, "1.0.0", *on));
        }
        alone
    }

    pub async fn with_installed(kinds: [&str; 3]) -> Alone {
        let alone = Alone::unlike_each_other(kinds).await;
        alone.commit_version(1, &[]);
        let id = alone.add("qa", &offering("qa", &["jira"]), &[]).await;
        assert_eq!(alone.take(&id, "jira").await, None);
        alone
    }

    fn commit_version(&self, version: usize, more: &[(&str, &str)]) {
        let manifest = versioned(&format!("{version}.0.0"));
        let skill = format!("{SKILL}{version}");
        let mut files = vec![
            ("jira/.claude-plugin/plugin.json", &*manifest),
            ("jira/skills/a/SKILL.md", &*skill),
        ];
        files.extend(more);
        self.git.commit(&url_of("qa"), &files);
    }

    pub async fn offer_version(&self, version: usize, more: &[(&str, &str)]) {
        self.commit_version(version, more);
        assert_eq!(self.refresh(&self.market().await).await, None);
    }

    pub async fn market(&self) -> String {
        let first = "SELECT id FROM plugin_marketplaces ORDER BY rowid LIMIT 1";
        self.db(|c| c.query_row(first, [], |r| r.get(0))).await
    }

    pub fn default_dir(&self, kind: &str) -> PathBuf {
        adapters::find(kind).unwrap().default_dir(&self.home())
    }

    pub async fn put_version(&self, version: &str) {
        let version = versioned(version);
        let files = [
            ("skills/a/SKILL.md", SKILL),
            (".claude-plugin/plugin.json", &*version),
        ];
        self.put_in_store(&self.market().await, "jira", &files);
    }

    pub async fn begin_move(&self, agents: &[&str]) -> String {
        let agents = agents.iter().map(|id| id.to_string()).collect();
        let market = self.market().await;
        let asked = self
            .plugins
            .move_to_hub(market, "jira".into(), agents, None);
        self.begin(asked).await
    }

    pub async fn move_in(&self, agents: &[&str]) -> Option<Value> {
        let job = self.begin_move(agents).await;
        self.end_of(&job).await
    }

    pub async fn begin_settling(&self, agent: &str) -> String {
        let asked = self.plugins.settle("jira".into(), agent.into());
        self.begin(asked).await
    }

    pub async fn settle(&self, agent: &str) -> Option<Value> {
        let job = self.begin_settling(agent).await;
        self.end_of(&job).await
    }

    pub async fn update(&self) -> Option<Value> {
        self.ended(self.plugins.update("jira".into())).await
    }

    pub async fn go_on(&mut self) {
        self.restart().await;
        self.settled().await;
    }

    pub async fn leave(&self, agent: &str, is_on: bool, own: Option<&str>, had_ours: bool) {
        self.leave_of("jira", agent, is_on, own, had_ours).await;
    }

    pub async fn leave_of(
        &self,
        plugin: &str,
        agent: &str,
        is_on: bool,
        own: Option<&str>,
        had_ours: bool,
    ) {
        let row = Pending {
            agent: agent.to_string(),
            plugin: plugin.to_string(),
            is_on,
            own: own.map(str::to_string),
            had_ours,
            error: None,
        };
        let before = self.pending().await.len();
        self.db(move |c| pending::add(c, &row)).await;
        assert_eq!(self.pending().await.len(), before + 1);
    }

    pub async fn left(&self) -> Vec<String> {
        let text = |row: Pending| {
            let from = row.own.map_or("-".to_string(), |from| format!("'{from}'"));
            let (on, had, why) = (row.is_on, row.had_ours, row.error);
            let why = why.unwrap_or("-".to_string());
            format!("{} {} {on} {from} {had} {why}", row.agent, row.plugin)
        };
        self.pending().await.into_iter().map(text).collect()
    }

    pub async fn shown_as_left(&self) -> Vec<Value> {
        let row = row(&self.list().await, "jira");
        let agents = row["agents"].as_array().unwrap().iter();
        agents.map(|agent| agent["pending"].clone()).collect()
    }

    pub async fn switch_in_project(&self, kind: &str, project: &str, plugin: &str, on: bool) {
        let [kind, project, plugin] = [kind, project, plugin].map(str::to_string);
        self.db(move |c| {
            let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
                       VALUES (?1, ?2, ?3, ?4)";
            c.execute(sql, (kind, project, plugin, on))
        })
        .await;
    }

    pub async fn switched_in_projects(&self) -> Vec<String> {
        self.db(|c| {
            let sql = "SELECT kind || ' ' || project_key || ' ' || plugin || ' ' || is_on
                       FROM project_switches ORDER BY project_key, plugin, kind";
            let mut rows = c.prepare(sql)?;
            rows.query_map([], |r| r.get(0))?.collect()
        })
        .await
    }

    pub fn has(&self, kind: &str) -> Vec<String> {
        let mut plugins = self.fake.plugins(kind);
        plugins.retain(|p| p.name == "jira");
        plugins.sort_by_key(|p| p.ours);
        let text = |p: Found| {
            let whose = if p.ours { "ours" } else { "own" };
            format!("{whose} {} {}", p.version.unwrap_or_default(), p.enabled)
        };
        plugins.into_iter().map(text).collect()
    }

    pub fn copy(&self, kind: &str) -> Option<(bool, bool)> {
        let plugins = self.fake.plugins(kind);
        let ours = plugins.iter().find(|p| p.name == "jira" && p.ours)?;
        Some((ours.packed == Some(self.marker("jira")), ours.enabled))
    }

    pub fn folders(&self) -> PathBuf {
        self.inner().switch_folders().root
    }

    pub fn has_folder(&self) -> bool {
        self.folders().join("on/jira").exists()
    }

    pub fn has_new_folder(&self) -> bool {
        let folder = self.folders().join("on/jira/.agents/plugins/jira");
        Marker::read(&folder) == Some(self.marker("jira"))
    }

    pub fn backup(&self, agent: &str) -> PathBuf {
        self.inner().backups().of(agent, "jira")
    }

    pub fn put_backup(&self, agent: &str, files: &Files) {
        for (rel, text) in files {
            write(&self.backup(agent), rel, text);
        }
    }

    pub fn backed_up(&self, agent: &str) -> Option<Files> {
        let backup = self.backup(agent);
        let names = names_in(backup.parent().unwrap());
        if names.is_empty() {
            return None;
        }
        assert_eq!(names, ["jira"]);
        Some(read_files(&backup))
    }

    pub fn changes_of(&self, kind: &str, before: usize) -> Vec<String> {
        let mut calls = self.changes().split_off(before);
        calls.retain(|call| call.starts_with(&format!("{kind} ")) && !call.contains(" convert "));
        calls
    }

    pub async fn lose_own(&self, kind: &str, agent: &str) {
        self.fake.break_own(kind, None);
        self.fake.fail(kind, "install_copy", "it said no");
        self.fake.fail(kind, "put_back", "nor this");
        failures(self.move_in(&[agent]).await);
    }

    pub async fn installed_since(kinds: [&str; 3], version: &str, files: &Files) -> Alone {
        let ([.., kind], [.., agent]) = (kinds, IDS);
        let alone = Alone::with_own(kinds, &[(kind, true)]).await;
        let first = files_of("1.0.0", "the first");
        alone.fake.set_files(kind, "jira", first.clone());
        alone.lose_own(kind, agent).await;
        alone.fake.mend(kind, "install_copy");
        alone.fake.mend(kind, "put_back");
        assert_eq!(alone.backed_up(agent), Some(first));
        alone.fake.put(kind, own("jira", None, version, true));
        alone.fake.set_files(kind, "jira", files.clone());
        alone
    }

    pub async fn assert_untouched(&self) {
        assert!(self.stored().is_empty());
        for kind in adapters::ALL {
            let has = self.has(kind.kind());
            assert!(has.iter().all(|copy| copy.starts_with("own ")), "{has:?}");
        }
        assert!(self.pending().await.is_empty());
        assert!(self.work().is_empty());
    }
}
