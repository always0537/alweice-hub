use serde::Serialize;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PersonStatus {
    Approved,
    Changes,
    Waiting,
}
