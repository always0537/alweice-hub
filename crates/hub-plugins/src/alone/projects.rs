use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hub_agent_base::plugins::ProjectCopy;
use hub_base::testing::files_under;
use hub_folders::Follower;
use hub_platform::dir_key;
use serde_json::{Value, json};

use super::Alone;
use crate::project_sync::Codes;
use crate::projects::{NotSet, Switches};
use crate::service::Refused;
use crate::testing::{SKILL, offering, own};

pub const LOCAL: &str = ".claude/settings.local.json";
pub const TEAM: &str = ".claude/settings.json";

pub fn key_of(root: &Path) -> String {
    match root.join(".git").exists() {
        true => dir_key(&root.join(".git")),
        false => dir_key(root),
    }
}

pub fn copy(name: &str, market: &str, enabled: bool, files: &[&str]) -> ProjectCopy {
    ProjectCopy {
        found: own(name, Some(market), "1.0.0", enabled),
        files: files.iter().map(|file| file.to_string()).collect(),
    }
}

pub fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = files_under(root);
    files.retain(|file| !file.starts_with(root.join(".git")));
    let read = |file: PathBuf| {
        let bytes = fs::read(&file).unwrap();
        (file, bytes)
    };
    files.into_iter().map(read).collect()
}

fn session_in(cwd: &Path) -> Follower {
    Follower::Session(dir_key(cwd))
}

impl Alone {
    pub async fn with_projects(kinds: &[&str; 3]) -> (Alone, String) {
        let alone = Alone::start_with(kinds, |_| {}).await;
        alone.fake.use_folders(kinds[2]);
        let files = ["jira/skills/a/SKILL.md", "wiki/skills/a/SKILL.md"].map(|path| (path, SKILL));
        let id = alone
            .add("qa", &offering("qa", &["jira", "wiki"]), &files)
            .await;
        for name in ["jira", "wiki"] {
            assert_eq!(alone.take(&id, name).await, None, "{name}");
        }
        (alone, id)
    }

    pub fn new_dir(&self, name: &str) -> PathBuf {
        let dir = self.dir.path().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn new_repo(&self, name: &str) -> PathBuf {
        let root = self.new_dir(name);
        fs::create_dir_all(root.join(".git/info")).unwrap();
        root
    }

    pub async fn work_in(&self, folders: &[&Path]) {
        for folder in folders {
            match folder.join(".git").exists() {
                true => self.work_in_repo(folder, folder, &key_of(folder)).await,
                false => self.follow(folder, "plain", None).await,
            }
        }
    }

    pub async fn work_in_repo(&self, cwd: &Path, root: &Path, key: &str) {
        let name = root.file_name().unwrap().to_str().unwrap();
        let root = root.to_str().unwrap();
        let repo = [key, name, root].map(str::to_string);
        self.follow(cwd, "main", Some(repo)).await;
    }

    async fn follow(&self, cwd: &Path, kind: &'static str, repo: Option<[String; 3]>) {
        let folders = &self.projects.folders;
        folders.track(&session_in(cwd), cwd);
        let cwd = dir_key(cwd);
        let [key, name, root] = repo.map_or([None, None, None], |repo| repo.map(Some));
        self.db(move |c| {
            let sql =
                "INSERT OR REPLACE INTO folders (cwd_key, kind, repo_key, repo_name, repo_root)
                       VALUES (?1, ?2, ?3, ?4, ?5)";
            c.execute(sql, (cwd, kind, key, name, root))
        })
        .await;
        folders.load().await;
    }

    pub fn leave_folder(&self, cwd: &Path) {
        self.projects.folders.untrack(&session_in(cwd));
    }

    pub async fn listed(&self) -> Vec<Value> {
        let listed = json!(self.projects.projects().await.unwrap());
        listed.as_array().unwrap().clone()
    }

    pub async fn set_in(
        &self,
        root: &Path,
        kind: &str,
        plugin: &str,
        on: Option<bool>,
    ) -> Result<Codes, NotSet> {
        let (kind, plugin) = (kind.to_string(), plugin.to_string());
        let set = self.projects.set_listed(key_of(root), kind, plugin, on);
        set.await
    }

    pub async fn set_at(
        &self,
        agent: &str,
        cwd: &Path,
        plugin: &str,
        on: Option<bool>,
    ) -> Result<Switches, NotSet> {
        self.projects.set(agent, cwd, plugin.to_string(), on).await
    }

    pub async fn view(&self, agent: &str, cwd: &Path) -> Value {
        json!(self.projects.view(agent, cwd).await.unwrap().unwrap())
    }

    pub async fn outside_in(&self, agent: &str, root: &Path) -> Value {
        let key = key_of(root);
        let listed = self.plugins.outside(agent, Some(&key)).await;
        json!(listed.unwrap().unwrap())
    }

    pub async fn move_out_of(
        &self,
        project: &str,
        marketplace: &str,
        plugin: &str,
        agents: &[&str],
    ) -> Result<String, Refused> {
        let agents = agents.iter().map(|id| id.to_string()).collect();
        let (from, plugin) = (marketplace.to_string(), plugin.to_string());
        let project = Some(project.to_string());
        self.plugins
            .move_to_hub(from, plugin, agents, project)
            .await
    }

    pub async fn mark_removing(&self, plugin: &str) {
        let plugin = plugin.to_string();
        let sql = "INSERT INTO plugin_removals (plugin) VALUES (?1)";
        self.db(move |c| c.execute(sql, [plugin])).await;
    }
}
