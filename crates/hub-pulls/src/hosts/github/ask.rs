use serde_json::{Value, json};

use crate::calls::CallError;
use crate::ctx::HostCtx;
use crate::hosts::HostError;
use crate::text::fit_to_show;

const PATH: &str = "/graphql";

const PAUSED_UNTIL: &str = "pausedUntil";
const PAUSE_SECS: i64 = 5 * 60;

pub(super) struct Reply {
    data: Value,
    said: Option<String>,
    pub(super) names_something_missing: bool,
}

impl Reply {
    pub(super) fn part(&self, pointer: &str) -> Option<&Value> {
        self.data.pointer(pointer).filter(|part| !part.is_null())
    }

    pub(super) fn problem(&self) -> HostError {
        match &self.said {
            Some(said) => HostError::Refused(said.clone()),
            None => HostError::Unreachable("Its answer could not be read.".to_string()),
        }
    }
}

fn too_often() -> CallError {
    CallError::Refused {
        status: Some(429),
        said: String::new(),
    }
}

fn is_paused(at: &HostCtx) -> bool {
    let until = at.memo.get(PAUSED_UNTIL);
    let until = until.and_then(|until| until.as_i64());
    until.is_some_and(|until| at.now() < until)
}

async fn post(at: &HostCtx, query: &str, variables: Value) -> Result<Reply, CallError> {
    if is_paused(at) {
        return Err(too_often());
    }
    let body = json!({ "query": query, "variables": variables });
    let mut answer = at.send(PATH, Some(body)).await?;
    let errors = answer["errors"].as_array().cloned().unwrap_or_default();
    let has_type = |wanted: &str| errors.iter().any(|error| error["type"] == wanted);
    if has_type("RATE_LIMITED") || has_type("RATE_LIMIT") {
        let until = at.now().saturating_add(PAUSE_SECS);
        at.memo.set(PAUSED_UNTIL, json!(until));
        return Err(too_often());
    }
    let messages = errors.iter().filter_map(|error| error["message"].as_str());
    let said = fit_to_show(&messages.collect::<Vec<_>>().join(" "));
    Ok(Reply {
        data: answer.get_mut("data").map(Value::take).unwrap_or_default(),
        said: (!errors.is_empty()).then_some(said),
        names_something_missing: has_type("NOT_FOUND"),
    })
}

pub(super) async fn read(at: &HostCtx, query: &str, variables: Value) -> Result<Reply, HostError> {
    let reply = post(at, query, variables).await;
    reply.map_err(HostError::of_reading)
}

pub(super) async fn change(
    at: &HostCtx,
    mutation: &str,
    name: &str,
    input: Value,
) -> Result<Value, HostError> {
    let reply = post(at, mutation, json!({ "input": input })).await;
    let reply = reply.map_err(HostError::of_changing)?;
    match (reply.part(&format!("/{name}")), &reply.said) {
        (Some(done), _) => Ok(done.clone()),
        (None, Some(said)) => Err(HostError::Refused(said.clone())),
        (None, None) => Err(HostError::Unknown),
    }
}
