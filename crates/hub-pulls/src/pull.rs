use serde::{Deserialize, Serialize};

use crate::text::{fit_to_show, url_within};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PullId {
    pub full_name: String,
    pub number: u64,
}

impl PullId {
    pub fn key(&self, host: &str) -> String {
        format!("{host}:{}:{}", self.full_name, self.number)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pull {
    #[serde(skip)]
    pub id: PullId,
    pub host: &'static str,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: Option<String>,
    pub updated_at: i64,
    pub mine: bool,
    pub head: Option<String>,
    pub merge: Merge,
    pub reasons: Vec<Reason>,
    pub said: Option<String>,
    pub build: Option<Build>,
    pub can_approve: bool,
    pub methods: Vec<Method>,
    pub can_delete_branch: bool,
    pub target: Option<String>,
    pub people: Vec<Person>,
}

impl Pull {
    pub fn key(&self) -> String {
        self.id.key(self.host)
    }

    pub(crate) fn has_my_approval(&self) -> bool {
        has_my_approval(&self.people)
    }

    pub(crate) fn approved_by_me(mut self) -> Pull {
        self.can_approve = false;
        for person in self.people.iter_mut().filter(|person| person.me) {
            person.status = PersonStatus::Approved;
        }
        self.sort_people();
        self
    }

    fn sort_people(&mut self) {
        self.people.sort_by_key(|person| person.status);
    }

    pub(crate) fn fit_to_show(mut self, domain: &str) -> Pull {
        for text in [&mut self.title, &mut self.author, &mut self.repo] {
            *text = fit_to_show(text);
        }
        for text in [&mut self.said, &mut self.target].into_iter().flatten() {
            *text = fit_to_show(text);
        }
        for person in &mut self.people {
            person.name = fit_to_show(&person.name);
        }
        self.url = self.url.and_then(|url| url_within(&url, domain));
        self.reasons.sort();
        self.reasons.dedup();
        self.sort_people();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Merge {
    Yes,
    No,
    Checking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Draft,
    NoPermission,
    Conflicts,
    ChangesRequested,
    BuildFailed,
    BuildRunning,
    NeedsApproval,
    OpenTasks,
    Behind,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Build {
    Running,
    Failed,
    Passed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Method {
    Squash,
    Merge,
    Rebase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub name: String,
    pub status: PersonStatus,
    pub me: bool,
}

pub(crate) fn has_my_approval(people: &[Person]) -> bool {
    let is_mine = |person: &Person| person.me && person.status == PersonStatus::Approved;
    people.iter().any(is_mine)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PersonStatus {
    Changes,
    Approved,
    Waiting,
}
