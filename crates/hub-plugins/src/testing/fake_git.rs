use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use hub_base::auth::sha256_hex;
use hub_platform::dir_key;
use tokio::sync::Semaphore;

use super::helpers::write;
use crate::git::Git;
use crate::market::Rev;
use crate::project_git::Exclude;

#[derive(Clone, Default)]
pub struct FakeGit {
    repos: Arc<Mutex<Repos>>,
}

#[derive(Default)]
struct Repos {
    commits: HashMap<String, Vec<Commit>>,
    tags: HashMap<(String, String), String>,
    failing: HashMap<String, String>,
    held: HashMap<String, Arc<Semaphore>>,
    waited: HashSet<String>,
    asks: Vec<String>,
    downloads: Vec<String>,
    tracked: HashMap<String, BTreeSet<String>>,
    looks: usize,
}

#[derive(Clone)]
struct Commit {
    id: String,
    files: BTreeMap<String, String>,
}

impl FakeGit {
    fn with<T>(&self, f: impl FnOnce(&mut Repos) -> T) -> T {
        f(&mut self.repos.lock().unwrap())
    }

    pub fn commit(&self, url: &str, files: &[(&str, &str)]) -> String {
        self.commit_without(url, "", files)
    }

    pub fn commit_without(&self, url: &str, gone: &str, files: &[(&str, &str)]) -> String {
        self.with(|repos| {
            let commits = repos.commits.entry(url.into()).or_default();
            let last = commits.last().map(|last| last.files.clone());
            let mut all = last.unwrap_or_default();
            all.retain(|rel, _| gone.is_empty() || !Path::new(rel).starts_with(gone));
            all.extend(
                files
                    .iter()
                    .map(|(rel, text)| (rel.to_string(), text.to_string())),
            );
            let id = sha256_hex(&format!("{url} {}", commits.len()))[..40].to_string();
            commits.push(Commit {
                id: id.clone(),
                files: all,
            });
            id
        })
    }

    pub fn tag(&self, url: &str, name: &str) {
        self.with(|repos| {
            let last = repos.commits[url].last().unwrap().id.clone();
            repos.tags.insert((url.into(), name.into()), last);
        });
    }

    pub fn fail(&self, url: &str, why: &str) {
        self.with(|repos| repos.failing.insert(url.into(), why.into()));
    }

    pub fn mend(&self, url: &str) {
        self.with(|repos| repos.failing.remove(url));
    }

    pub fn hold(&self, url: &str) -> Arc<Semaphore> {
        let permits = Arc::new(Semaphore::new(0));
        self.with(|repos| {
            repos.waited.remove(url);
            repos.held.insert(url.into(), permits.clone());
        });
        permits
    }

    pub fn has_waited(&self, url: &str) -> bool {
        self.with(|repos| repos.waited.contains(url))
    }

    pub fn asks(&self, url: &str) -> usize {
        self.with(|repos| repos.asks.iter().filter(|asked| *asked == url).count())
    }

    pub fn downloads(&self, url: &str) -> usize {
        self.with(|repos| repos.downloads.iter().filter(|there| *there == url).count())
    }

    pub fn track(&self, root: &Path, files: &[&str]) {
        let files = files.iter().map(|file| file.to_string()).collect();
        self.with(|repos| repos.tracked.insert(dir_key(root), files));
    }

    pub fn looks_for_tracked(&self) -> usize {
        self.with(|repos| repos.looks)
    }

    async fn pass(&self, url: &str) -> Result<(), String> {
        let held = self.with(|repos| repos.held.get(url).cloned());
        if let Some(held) = held {
            self.with(|repos| repos.waited.insert(url.into()));
            held.acquire().await.unwrap().forget();
        }
        self.with(|repos| match repos.failing.get(url) {
            Some(why) => Err(why.clone()),
            None if !repos.commits.contains_key(url) => Err(format!("{url} not found")),
            None => Ok(()),
        })
    }

    fn find(&self, url: &str, rev: Option<&Rev>) -> Option<Commit> {
        self.with(|repos| {
            let commits = repos.commits.get(url)?;
            let id = match rev {
                None => return commits.last().cloned(),
                Some(Rev::Sha(sha)) => sha,
                Some(Rev::Ref(name)) => repos.tags.get(&(url.into(), name.clone()))?,
            };
            commits.iter().find(|commit| commit.id == *id).cloned()
        })
    }
}

#[async_trait]
impl Git for FakeGit {
    async fn newest(
        &self,
        url: &str,
        rev: Option<&Rev>,
        _work: &Path,
    ) -> Result<Option<String>, String> {
        if let Some(Rev::Sha(sha)) = rev {
            return Ok(Some(sha.clone()));
        }
        self.with(|repos| repos.asks.push(url.into()));
        self.pass(url).await?;
        Ok(self.find(url, rev).map(|commit| commit.id))
    }

    async fn download(
        &self,
        url: &str,
        rev: Option<&Rev>,
        dir: &Path,
        _work: &Path,
    ) -> Result<String, String> {
        self.with(|repos| repos.downloads.push(url.into()));
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        self.pass(url).await?;
        let commit = self.find(url, rev).ok_or("no such commit")?;
        for (rel, text) in &commit.files {
            write(dir, rel, text);
        }
        Ok(commit.id)
    }

    async fn tracked(
        &self,
        root: &Path,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, String> {
        Ok(self.with(|repos| {
            repos.looks += 1;
            let tracked = repos.tracked.get(&dir_key(root));
            tracked.map_or_else(BTreeSet::new, |tracked| tracked & paths)
        }))
    }

    async fn exclude(&self, root: &Path) -> Result<Exclude, String> {
        Ok(Exclude(root.join(".git")))
    }
}

#[cfg(test)]
mod tests;
