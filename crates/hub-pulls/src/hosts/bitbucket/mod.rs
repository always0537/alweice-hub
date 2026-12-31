mod answers;
mod api;
mod checks;
#[cfg(test)]
pub(crate) mod fake;

use async_trait::async_trait;
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};

use super::answers::needed;
use super::{Details, GitHost, HostError, MergeHow, Merged};
use crate::calls::CallError;
use crate::ctx::HostCtx;
use crate::pull::{Method, Pull, PullId, has_my_approval};

use answers::{OPEN, Row};
use api::{Miss, Newest};
use checks::{Verdict, checks_in};

const PULLS_AT_ONCE: usize = 4;
const PAGES: usize = 3;

// The API refuses more for pull requests: 400 "Invalid pagelen".
const LISTED_AT_ONCE: usize = 50;

const ONE_PULL: &str = "getBitbucketRepoPullRequest";

const ME: &str = "me";
const WORKSPACES: &str = "workspaces";
const HEADS_READ_AT: &str = "headsReadAt";

pub struct Bitbucket;

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    ToReview,
    Mine,
}

impl List {
    fn tool(self) -> &'static str {
        match self {
            List::ToReview => "listMyBitbucketReviewRequests",
            List::Mine => "listMyBitbucketPullRequests",
        }
    }
}

async fn values_of(at: &HostCtx, tool: &str, args: Value) -> Result<Vec<Value>, HostError> {
    let mut values = Vec::new();
    for page in 1..=PAGES {
        let mut args = args.clone();
        if page > 1 {
            args["page"] = json!(page);
        }
        let data = at.call(tool, args).await.map_err(HostError::of_reading)?;
        values.extend_from_slice(values_in(&data)?);
        if data["next"].is_null() {
            break;
        }
    }
    Ok(values)
}

fn values_in(data: &Value) -> Result<&Vec<Value>, HostError> {
    needed(data, "data", "/values", Value::as_array)
}

async fn my_id(at: &HostCtx) -> Result<String, HostError> {
    if let Some(Value::String(me)) = at.memo.get(ME) {
        return Ok(me);
    }
    let answer = at.call("atlassianUserInfo", json!({})).await;
    let data = answer.map_err(HostError::of_reading)?;
    let me = needed(&data, "data", "/accountId", Value::as_str)?.to_string();
    at.memo.set(ME, json!(me));
    Ok(me)
}

async fn workspaces(at: &HostCtx) -> Result<Vec<String>, HostError> {
    let slugs = match at.memo.get(WORKSPACES) {
        Some(Value::Array(slugs)) => slugs,
        _ => {
            let answer = at.call("listBitbucketWorkspaces", json!({})).await;
            let data = answer.map_err(HostError::of_reading)?;
            let slug = |workspace: &Value| {
                let slug = needed(workspace, "data.values[]", "/slug", Value::as_str)?;
                Ok(json!(slug))
            };
            let slugs = values_in(&data)?.iter().map(slug);
            let slugs = slugs.collect::<Result<Vec<_>, HostError>>()?;
            at.memo.set(WORKSPACES, json!(slugs));
            slugs
        }
    };
    let slugs = slugs.iter().filter_map(Value::as_str);
    Ok(slugs.map(str::to_string).collect())
}

async fn rows_of(at: &HostCtx, workspace: &str, me: &str) -> Result<Vec<Row>, HostError> {
    let mut rows: Vec<Row> = Vec::new();
    for list in [List::ToReview, List::Mine] {
        let args = json!({ "workspaceId": workspace, "pagelen": LISTED_AT_ONCE });
        for value in values_of(at, list.tool(), args).await? {
            let row = Row::read(&value, me, list)?;
            match rows.iter_mut().find(|known| known.id == row.id) {
                Some(known) => known.add(&row),
                None => rows.push(row),
            }
        }
    }
    rows.retain(|row| row.is_open);
    Ok(rows)
}

fn ids(id: &PullId) -> Value {
    let (workspace, repo) = id.full_name.split_once('/').unwrap_or_default();
    json!({ "workspaceId": workspace, "repoId": repo, "prId": id.number })
}

struct Last<'a> {
    pull: &'a Pull,
    head_is_current: bool,
}

struct Filled {
    pull: Pull,
    head_problem: Option<HostError>,
}

async fn filled(at: &HostCtx, row: Row, last: Option<Last<'_>>) -> Filled {
    let id = row.id.clone();
    let commit = async {
        let known = last.as_ref().filter(|last| last.head_is_current);
        let newest = match known {
            Some(last) if !api::is_off(at) => Ok(Newest {
                head: last.pull.head.clone(),
                target: last.pull.target.clone(),
            }),
            _ => api::newest(at, &id).await,
        };
        let head = match &newest {
            Ok(newest) => newest.head.clone(),
            Err(Miss::Off) => None,
            Err(Miss::Failed(_)) => last.as_ref().and_then(|last| last.pull.head.clone()),
        };
        let build = match &head {
            Some(head) => api::build(at, &id, head).await,
            None => Ok(None),
        };
        (newest, head, build)
    };
    let checks = at.call("getBitbucketRepoPullRequestMergeability", ids(&id));
    let (checks, (newest, head, build)) = tokio::join!(checks, commit);
    let last = last.map(|last| last.pull);
    let same_commit = last.filter(|last| last.head == head);
    let build = build.unwrap_or_else(|_| same_commit.and_then(|last| last.build));
    let last_target = || last.and_then(|last| last.target.clone());
    let (target, head_problem) = match newest {
        Ok(newest) => (newest.target, None),
        Err(Miss::Off) => (last_target(), None),
        Err(Miss::Failed(problem)) => (last_target(), Some(problem)),
    };
    let verdict = match checks.as_ref().ok().and_then(checks_in) {
        Some(checks) => Verdict::of(checks, &row.people, build),
        None => last.map_or_else(Verdict::unknown, Verdict::of_last),
    };
    let verdict = if row.is_draft {
        verdict.of_draft()
    } else {
        verdict
    };
    let pull = Pull {
        host: Bitbucket.id(),
        repo: row.repo,
        number: id.number,
        id,
        title: row.title,
        author: row.author,
        url: Some(row.url),
        updated_at: row.updated_at,
        mine: row.is_mine,
        head,
        merge: verdict.merge,
        reasons: verdict.reasons,
        said: verdict.said,
        build,
        can_approve: row.is_reviewer && !row.is_mine && !has_my_approval(&row.people),
        methods: vec![Method::Squash, Method::Merge, Method::Rebase],
        can_delete_branch: true,
        target,
        people: row.people,
    };
    Filled { pull, head_problem }
}

async fn has_branch(at: &HostCtx, id: &PullId, branch: &str) -> bool {
    let (workspace, repo) = id.full_name.split_once('/').unwrap_or_default();
    let args = json!({ "workspaceId": workspace, "repoId": repo, "branchName": branch });
    at.call("getBitbucketRepoBranch", args).await.is_ok()
}

fn is_missing(error: &CallError) -> bool {
    matches!(
        error,
        CallError::Refused {
            status: Some(404),
            ..
        }
    )
}

async fn open_row(at: &HostCtx, id: &PullId) -> Result<Option<Row>, HostError> {
    let data = match at.call(ONE_PULL, ids(id)).await {
        Err(error) if is_missing(&error) => return Ok(None),
        answer => answer.map_err(HostError::of_reading)?,
    };
    if needed(&data, "data", "/state", Value::as_str)? != OPEN {
        return Ok(None);
    }
    let me = my_id(at).await?;
    let (workspace, _) = id.full_name.split_once('/').unwrap_or_default();
    let rows = rows_of(at, workspace, &me).await?;
    Ok(rows.into_iter().find(|row| row.id == *id))
}

#[async_trait]
impl GitHost for Bitbucket {
    fn id(&self) -> &'static str {
        "bitbucket"
    }

    fn name(&self) -> &'static str {
        "Bitbucket"
    }

    fn list_url_domain(&self) -> &'static str {
        "bitbucket.org"
    }

    async fn list(&self, at: &HostCtx, before: &[Pull]) -> Result<Vec<Pull>, HostError> {
        let me = my_id(at).await?;
        let mut rows = Vec::new();
        for workspace in workspaces(at).await? {
            rows.extend(rows_of(at, &workspace, &me).await?);
        }
        let heads_read_at = at.memo.get(HEADS_READ_AT).unwrap_or_default();
        let fill = |row: Row| {
            let last = before
                .iter()
                .find(|pull| pull.id == row.id)
                .map(|pull| Last {
                    pull,
                    head_is_current: pull.updated_at == row.updated_at
                        && heads_read_at[pull.key()] == row.updated_at,
                });
            filled(at, row, last)
        };
        let filled: Vec<Filled> = stream::iter(rows)
            .map(fill)
            .buffered(PULLS_AT_ONCE)
            .collect()
            .await;
        let read = filled.iter().filter(|filled| filled.head_problem.is_none());
        let read = read.map(|filled| (filled.pull.key(), json!(filled.pull.updated_at)));
        at.memo.set(HEADS_READ_AT, Value::Object(read.collect()));
        let mut pulls: Vec<Pull> = filled.into_iter().map(|filled| filled.pull).collect();
        if api::is_off(at) {
            for pull in &mut pulls {
                pull.head = None;
                pull.build = None;
            }
        }
        Ok(pulls)
    }

    async fn one(&self, at: &HostCtx, id: &PullId) -> Result<Option<Pull>, HostError> {
        let Some(row) = open_row(at, id).await? else {
            return Ok(None);
        };
        let filled = filled(at, row, None).await;
        match filled.head_problem {
            Some(problem) => Err(problem),
            None => Ok(Some(filled.pull)),
        }
    }

    async fn details(&self, at: &HostCtx, pull: &Pull) -> Result<Details, HostError> {
        api::size(at, &pull.id).await
    }

    async fn merge(&self, at: &HostCtx, pull: &Pull, how: MergeHow) -> Result<Merged, HostError> {
        let mut args = ids(&pull.id);
        args["mergeStrategy"] = json!(match how.method {
            Method::Squash => "squash",
            Method::Merge => "merge_commit",
            Method::Rebase => "rebase_fast_forward",
        });
        args["closeSourceBranch"] = json!(how.delete_branch);
        let accepted = at.change("mergeBitbucketRepoPullRequest", args).await;
        accepted.map_err(HostError::of_changing)?;
        let Ok(after) = at.call(ONE_PULL, ids(&pull.id)).await else {
            return Ok(Merged::default());
        };
        if after["state"] == OPEN {
            return Err(HostError::Unknown);
        }
        let branch = after.pointer("/source/branch/name").and_then(Value::as_str);
        let was_kept = match branch.filter(|_| how.delete_branch) {
            Some(branch) => has_branch(at, &pull.id, branch).await,
            None => false,
        };
        let branch_problem = was_kept.then(|| format!("{} kept it.", self.name()));
        Ok(Merged { branch_problem })
    }

    async fn approve(&self, at: &HostCtx, pull: &Pull) -> Result<(), HostError> {
        let approved = at.change("approveBitbucketRepoPullRequest", ids(&pull.id));
        approved.await.map_err(HostError::of_changing)
    }
}

#[cfg(test)]
mod tests;
