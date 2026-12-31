use serde_json::{Value, json};

use super::ask::{change, read};
use super::{PULL, place_of, repo_of};
use crate::ctx::HostCtx;
use crate::hosts::HostError;
use crate::hosts::answers::needed;
use crate::pull::{Method, Pull, PullId};

const NEWEST: &str = include_str!("queries/newest.graphql");
const MERGE: &str = include_str!("queries/merge.graphql");
const APPROVE: &str = include_str!("queries/approve.graphql");
const INTO_BRANCH: &str = include_str!("queries/into_branch.graphql");
const BRANCH: &str = include_str!("queries/branch.graphql");
const DELETE_BRANCH: &str = include_str!("queries/delete_branch.graphql");

const OTHERS_MERGE_INTO_IT: &str = "Other open pull requests merge into it.";
const NOT_CHECKED: &str = "Could not check whether other pull requests merge into it.";

async fn newest(at: &HostCtx, id: &PullId) -> Result<Value, HostError> {
    let reply = read(at, NEWEST, place_of(id)).await?;
    match reply.part(PULL) {
        Some(pull) => Ok(pull.clone()),
        None if reply.names_something_missing => Err(HostError::Gone),
        None => Err(reply.problem()),
    }
}

async fn change_what_was_seen(
    at: &HostCtx,
    pull: &Pull,
    mutation: &str,
    name: &str,
    mut input: Value,
) -> Result<Value, HostError> {
    let now = newest(at, &pull.id).await?;
    input["pullRequestId"] = json!(needed(&now, "data.pull", "/id", Value::as_str)?);
    match change(at, mutation, name, input).await {
        Err(HostError::Refused(said)) => Err(match newest(at, &pull.id).await {
            Ok(now) if now["headRefOid"] != json!(pull.head) => HostError::NewCommits,
            _ => HostError::Refused(said),
        }),
        answer => answer,
    }
}

pub(super) async fn merge(at: &HostCtx, pull: &Pull, method: Method) -> Result<Value, HostError> {
    let method = match method {
        Method::Squash => "SQUASH",
        Method::Merge => "MERGE",
        Method::Rebase => "REBASE",
    };
    let input = json!({ "expectedHeadOid": seen(pull)?, "mergeMethod": method });
    let done = change_what_was_seen(at, pull, MERGE, "mergePullRequest", input).await?;
    Ok(done["pullRequest"].clone())
}

pub(super) async fn approve(at: &HostCtx, pull: &Pull) -> Result<(), HostError> {
    let input = json!({ "commitOID": seen(pull)?, "event": "APPROVE" });
    let approved = change_what_was_seen(at, pull, APPROVE, "addPullRequestReview", input);
    approved.await.map(|_| ())
}

fn seen(pull: &Pull) -> Result<&str, HostError> {
    pull.head.as_deref().ok_or(HostError::NewCommits)
}

fn place_of_branch(id: &PullId, branch: String) -> Value {
    let mut place = repo_of(id);
    place["branch"] = json!(branch);
    place
}

async fn pulls_into(at: &HostCtx, id: &PullId, branch: &str) -> Option<u64> {
    let place = place_of_branch(id, branch.to_string());
    let reply = read(at, INTO_BRANCH, place).await.ok()?;
    let count = reply.part("/repository/pullRequests/totalCount")?;
    count.as_u64()
}

async fn is_gone(at: &HostCtx, id: &PullId, branch: &str) -> bool {
    let place = place_of_branch(id, format!("refs/heads/{branch}"));
    let reply = read(at, BRANCH, place).await;
    reply.is_ok_and(|reply| {
        reply.part("/repository").is_some() && reply.part("/repository/ref").is_none()
    })
}

pub(super) async fn delete_branch(at: &HostCtx, id: &PullId, merged: &Value) -> Option<String> {
    let Some(branch) = merged["headRefName"].as_str() else {
        return Some(NOT_CHECKED.to_string());
    };
    let branch_id = merged["headRef"]["id"].as_str()?;
    match pulls_into(at, id, branch).await {
        Some(0) => {}
        Some(_) => return Some(OTHERS_MERGE_INTO_IT.to_string()),
        None => return Some(NOT_CHECKED.to_string()),
    }
    let input = json!({ "refId": branch_id });
    let problem = change(at, DELETE_BRANCH, "deleteRef", input).await.err()?;
    if is_gone(at, id, branch).await {
        return None;
    }
    Some(problem.problem())
}
