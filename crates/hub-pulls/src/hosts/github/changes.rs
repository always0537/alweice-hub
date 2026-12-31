use serde_json::{Value, json};

use super::ask::{change, read};
use super::row::nodes_in;
use super::{PULL, place_of, repo_of};
use crate::ctx::HostCtx;
use crate::hosts::HostError;
use crate::hosts::answers::needed;
use crate::pull::{Method, Pull, PullId};

const NEWEST: &str = include_str!("queries/newest.graphql");
const MERGE: &str = include_str!("queries/merge.graphql");
const APPROVE: &str = include_str!("queries/approve.graphql");
const USES_OF_BRANCH: &str = include_str!("queries/uses_of_branch.graphql");
const BRANCH: &str = include_str!("queries/branch.graphql");
const DELETE_BRANCH: &str = include_str!("queries/delete_branch.graphql");

const OTHERS_MERGE_INTO_IT: &str = "Other open pull requests merge into it.";
const OTHERS_COME_FROM_IT: &str = "Other open pull requests come from it.";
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
            Ok(now) if now["state"] == "MERGED" => HostError::Unknown,
            Ok(now) if now["state"] == "CLOSED" => HostError::Gone,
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

enum Branch {
    Gone,
    Unused { id: String },
    Used(&'static str),
}

async fn branch_after(at: &HostCtx, place: &Value, merged: &Value) -> Option<Branch> {
    let reply = read(at, USES_OF_BRANCH, place.clone()).await.ok()?;
    let repo = reply.part("/repository")?;
    let branch = &repo["ref"];
    if branch.is_null() {
        return Some(Branch::Gone);
    }
    let into = repo["pullRequests"]["totalCount"].as_u64()?;
    let from = &branch["associatedPullRequests"];
    from["nodes"].as_array()?;
    Some(if into > 0 {
        Branch::Used(OTHERS_MERGE_INTO_IT)
    } else if nodes_in(from).any(|pull| pull["id"] != merged["id"]) {
        Branch::Used(OTHERS_COME_FROM_IT)
    } else {
        let id = branch["id"].as_str()?.to_string();
        Branch::Unused { id }
    })
}

async fn is_gone(at: &HostCtx, place: Value) -> bool {
    let reply = read(at, BRANCH, place).await;
    reply.is_ok_and(|reply| {
        reply.part("/repository").is_some() && reply.part("/repository/ref").is_none()
    })
}

pub(super) async fn delete_branch(at: &HostCtx, id: &PullId, merged: &Value) -> Option<String> {
    let Some(name) = merged["headRefName"].as_str() else {
        return Some(NOT_CHECKED.to_string());
    };
    let mut place = repo_of(id);
    place["ref"] = json!(format!("refs/heads/{name}"));
    let mut uses = place.clone();
    uses["branch"] = json!(name);
    let branch_id = match branch_after(at, &uses, merged).await {
        Some(Branch::Gone) => return None,
        Some(Branch::Unused { id }) => id,
        Some(Branch::Used(why)) => return Some(why.to_string()),
        None => return Some(NOT_CHECKED.to_string()),
    };
    let input = json!({ "refId": branch_id });
    let error = change(at, DELETE_BRANCH, "deleteRef", input).await.err()?;
    if is_gone(at, place).await {
        return None;
    }
    Some(error.problem())
}
