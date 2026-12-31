mod ask;
mod changes;
#[cfg(test)]
pub(crate) mod fake;
mod row;
mod verdict;

use std::time::Duration;

use async_trait::async_trait;
use futures_util::{StreamExt, TryStreamExt, stream};
use serde_json::{Value, json};
use tokio::time::sleep;

use super::answers::needed;
use super::{Details, GitHost, HostError, MergeHow, Merged};
use crate::ctx::HostCtx;
use crate::pull::{Pull, PullId};

use ask::read;
use row::{Role, Row, last_commit, nodes_in};
use verdict::is_blocked;

const PULLS_AT_ONCE: usize = 4;

const LOOKS_AGAIN: usize = 2;
const BEFORE_LOOKING_AGAIN: Duration = Duration::from_secs(3);

const LIST: &str = concat!(
    include_str!("queries/list.graphql"),
    include_str!("queries/pull_fields.graphql")
);
const ONE: &str = concat!(
    include_str!("queries/one.graphql"),
    include_str!("queries/pull_fields.graphql")
);
const AGAIN: &str = concat!(
    include_str!("queries/again.graphql"),
    include_str!("queries/pull_fields.graphql")
);
const REQUIRED_CHECKS: &str = include_str!("queries/required_checks.graphql");
const DETAILS: &str = include_str!("queries/details.graphql");

const PULL: &str = "/repository/pullRequest";

const AUTHOR: Role = Role {
    is_author: true,
    is_reviewer: false,
};
const REVIEWER: Role = Role {
    is_author: false,
    is_reviewer: true,
};
const SEARCHES: [(&str, &str, Role); 3] = [
    ("mine", "author:@me", AUTHOR),
    ("asked", "review-requested:@me", REVIEWER),
    ("reviewed", "reviewed-by:@me", REVIEWER),
];

pub struct GitHub;

fn repo_of(id: &PullId) -> Value {
    let (owner, repo) = id.full_name.split_once('/').unwrap_or_default();
    json!({ "owner": owner, "repo": repo })
}

fn place_of(id: &PullId) -> Value {
    let mut place = repo_of(id);
    place["number"] = json!(id.number);
    place
}

fn with_searches(mut variables: Value, scope: &str) -> Value {
    for (name, whose, _) in SEARCHES {
        variables[name] = json!(format!("is:pr is:open {whose}{scope}"));
    }
    variables
}

fn me_in(reply: &ask::Reply) -> Result<String, HostError> {
    let me = reply.part("/viewer/login").and_then(Value::as_str);
    me.map(str::to_string).ok_or_else(|| reply.problem())
}

fn rows_in(reply: &ask::Reply) -> Result<Vec<Row>, HostError> {
    let mut rows: Vec<Row> = Vec::new();
    let mut nothing_was_read = true;
    for (name, _, role) in SEARCHES {
        let Some(found) = reply.part(&format!("/{name}")) else {
            continue;
        };
        nothing_was_read = false;
        for pull in nodes_in(found) {
            let row = Row::read(pull, role)?;
            match rows.iter_mut().find(|known| known.id == row.id) {
                Some(known) => known.add(role),
                None => rows.push(row),
            }
        }
    }
    if nothing_was_read {
        return Err(reply.problem());
    }
    Ok(rows)
}

fn role_in(reply: &ask::Reply, number: u64) -> Result<Option<Role>, HostError> {
    let mut mine: Option<Role> = None;
    for (name, _, role) in SEARCHES {
        let found = reply.part(&format!("/{name}"));
        let found = found.ok_or_else(|| reply.problem())?;
        if nodes_in(found).any(|pull| pull["number"] == number) {
            let mine = mine.get_or_insert_default();
            mine.is_author |= role.is_author;
            mine.is_reviewer |= role.is_reviewer;
        }
    }
    Ok(mine)
}

async fn looked_at_again(at: &HostCtx, mut row: Row) -> Row {
    if row.is_checking()
        && let Ok(reply) = read(at, AGAIN, place_of(&row.id)).await
        && let Some(pull) = reply.part(PULL)
    {
        row.answer = pull.clone();
    }
    row
}

async fn required_checks(at: &HostCtx, id: &PullId) -> Vec<Value> {
    let Ok(reply) = read(at, REQUIRED_CHECKS, place_of(id)).await else {
        return Vec::new();
    };
    let Some(pull) = reply.part(PULL) else {
        return Vec::new();
    };
    let checks = &last_commit(pull)["statusCheckRollup"]["contexts"];
    nodes_in(checks).cloned().collect()
}

async fn finished(at: &HostCtx, row: Row, me: &str) -> Result<Pull, HostError> {
    let checks = if is_blocked(&row.answer) {
        required_checks(at, &row.id).await
    } else {
        Vec::new()
    };
    row.pull(me, &checks)
}

async fn pulls_of(at: &HostCtx, mut rows: Vec<Row>, me: &str) -> Result<Vec<Pull>, HostError> {
    for _ in 0..LOOKS_AGAIN {
        if !rows.iter().any(Row::is_checking) {
            break;
        }
        sleep(BEFORE_LOOKING_AGAIN).await;
        rows = stream::iter(rows)
            .map(|row| looked_at_again(at, row))
            .buffered(PULLS_AT_ONCE)
            .collect()
            .await;
    }
    stream::iter(rows)
        .map(|row| finished(at, row, me))
        .buffered(PULLS_AT_ONCE)
        .try_collect()
        .await
}

#[async_trait]
impl GitHost for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    fn name(&self) -> &'static str {
        "GitHub"
    }

    fn list_url_domain(&self) -> &'static str {
        "github.com"
    }

    async fn list(&self, at: &HostCtx, _before: &[Pull]) -> Result<Vec<Pull>, HostError> {
        let reply = read(at, LIST, with_searches(json!({}), "")).await?;
        let rows = rows_in(&reply)?;
        pulls_of(at, rows, &me_in(&reply)?).await
    }

    async fn one(&self, at: &HostCtx, id: &PullId) -> Result<Option<Pull>, HostError> {
        let scope = format!(" repo:{}", id.full_name);
        let reply = read(at, ONE, with_searches(place_of(id), &scope)).await?;
        let Some(answer) = reply.part(PULL) else {
            let is_gone = reply.names_something_missing;
            return if is_gone {
                Ok(None)
            } else {
                Err(reply.problem())
            };
        };
        if needed(answer, "data.pull", "/state", Value::as_str)? != "OPEN" {
            return Ok(None);
        }
        let Some(role) = role_in(&reply, id.number)? else {
            return Ok(None);
        };
        let row = Row::read(answer, role)?;
        let mut pulls = pulls_of(at, vec![row], &me_in(&reply)?).await?;
        Ok(pulls.pop())
    }

    async fn details(&self, at: &HostCtx, pull: &Pull) -> Result<Details, HostError> {
        let reply = read(at, DETAILS, place_of(&pull.id)).await?;
        let size = reply.part(PULL).ok_or_else(|| reply.problem())?;
        Ok(Details {
            files: size["changedFiles"].as_u64(),
            added: size["additions"].as_u64(),
            removed: size["deletions"].as_u64(),
        })
    }

    async fn merge(&self, at: &HostCtx, pull: &Pull, how: MergeHow) -> Result<Merged, HostError> {
        let merged = changes::merge(at, pull, how.method).await?;
        let branch_problem = if how.delete_branch && pull.can_delete_branch {
            changes::delete_branch(at, &pull.id, &merged).await
        } else {
            None
        };
        Ok(Merged { branch_problem })
    }

    async fn approve(&self, at: &HostCtx, pull: &Pull) -> Result<(), HostError> {
        changes::approve(at, pull).await
    }
}

#[cfg(test)]
mod tests;
