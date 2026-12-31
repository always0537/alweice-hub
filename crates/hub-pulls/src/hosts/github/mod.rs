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
const PAGES: usize = 7;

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

fn add_rows(
    rows: &mut Vec<Row>,
    reply: &ask::Reply,
    name: &str,
    role: Role,
) -> Result<(), HostError> {
    for pull in reply
        .part(&format!("/{name}"))
        .into_iter()
        .flat_map(nodes_in)
    {
        let row = Row::read(pull, role)?;
        match rows.iter_mut().find(|known| known.id == row.id) {
            Some(known) => known.add(role),
            None => rows.push(row),
        }
    }
    Ok(())
}

fn next_page_in(reply: &ask::Reply, name: &str) -> Result<Option<Value>, HostError> {
    let Some(page) = reply.part(&format!("/{name}/pageInfo")) else {
        return Ok(None);
    };
    if page["hasNextPage"] != true {
        return Ok(None);
    }
    let cursor = needed(page, "data.pageInfo", "/endCursor", Value::as_str)?;
    Ok(Some(json!(cursor)))
}

fn first_pages() -> Value {
    let mut variables = with_searches(json!({}), "");
    for (name, _, _) in SEARCHES {
        variables[format!("{name}IsRead")] = json!(false);
    }
    variables
}

fn next_pages_in(reply: &ask::Reply) -> Result<Option<Value>, HostError> {
    let mut variables = first_pages();
    let mut has_more = false;
    for (name, _, _) in SEARCHES {
        match next_page_in(reply, name)? {
            Some(cursor) => {
                variables[format!("{name}After")] = cursor;
                has_more = true;
            }
            None => variables[format!("{name}IsRead")] = json!(true),
        }
    }
    Ok(has_more.then_some(variables))
}

fn has_every_page_of(reply: &ask::Reply, asked: &Value) -> bool {
    let mut names = SEARCHES.iter().map(|(name, _, _)| name);
    names.all(|name| {
        asked[format!("{name}IsRead")] == true || reply.part(&format!("/{name}")).is_some()
    })
}

async fn listed_rows(at: &HostCtx) -> Result<(Vec<Row>, String), HostError> {
    let mut reply = read(at, LIST, first_pages()).await?;
    let has_found = |(name, _, _): &(&str, _, _)| reply.part(&format!("/{name}")).is_some();
    if !SEARCHES.iter().any(has_found) {
        return Err(reply.problem());
    }
    let me = me_in(&reply)?;
    let mut rows = Vec::new();
    for page in 1..=PAGES {
        for (name, _, role) in SEARCHES {
            add_rows(&mut rows, &reply, name, role)?;
        }
        let Some(next) = next_pages_in(&reply)?.filter(|_| page < PAGES) else {
            break;
        };
        reply = read(at, LIST, next.clone()).await?;
        if !has_every_page_of(&reply, &next) {
            return Err(reply.problem());
        }
    }
    Ok((rows, me))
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
    rows.retain(Row::is_open);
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
        rows.retain(Row::is_open);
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
        let (rows, me) = listed_rows(at).await?;
        pulls_of(at, rows, &me).await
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
