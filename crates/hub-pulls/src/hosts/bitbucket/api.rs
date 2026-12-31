use serde_json::{Value, json};

use super::PAGES;
use crate::calls::CallError;
use crate::ctx::HostCtx;
use crate::hosts::{Details, HostError};
use crate::pull::{Build, PullId};

const OFF: &str = "apiIsOff";

pub(super) enum Miss {
    Off,
    Failed(HostError),
}

pub(super) struct Newest {
    pub(super) head: Option<String>,
    pub(super) target: Option<String>,
}

pub(super) fn is_off(at: &HostCtx) -> bool {
    at.memo.get(OFF).is_some()
}

async fn get(at: &HostCtx, path: &str) -> Result<Value, Miss> {
    if is_off(at) {
        return Err(Miss::Off);
    }
    match at.send(path, None).await {
        Ok(answer) if answer.is_object() => Ok(answer),
        Ok(_) => Err(unreadable()),
        Err(CallError::Refused {
            status: Some(401 | 403),
            ..
        }) => {
            at.memo.set(OFF, json!(true));
            Err(Miss::Off)
        }
        Err(error) => Err(Miss::Failed(HostError::of_reading(error))),
    }
}

fn unreadable() -> Miss {
    let why = "Its answer could not be read.".to_string();
    Miss::Failed(HostError::Unreachable(why))
}

fn values_in(answer: &Value) -> Result<&Vec<Value>, Miss> {
    answer["values"].as_array().ok_or_else(unreadable)
}

pub(super) async fn newest(at: &HostCtx, id: &PullId) -> Result<Newest, Miss> {
    let PullId { full_name, number } = id;
    let fields = "source.commit.hash,destination.branch.name";
    let path = format!("/repositories/{full_name}/pullrequests/{number}?fields={fields}");
    let answer = get(at, &path).await?;
    let text = |pointer| answer.pointer(pointer).and_then(Value::as_str);
    let is_hash =
        |hash: &&str| !hash.is_empty() && hash.chars().all(|digit| digit.is_ascii_hexdigit());
    Ok(Newest {
        head: text("/source/commit/hash")
            .filter(is_hash)
            .map(str::to_string),
        target: text("/destination/branch/name").map(str::to_string),
    })
}

pub(super) async fn build(at: &HostCtx, id: &PullId, head: &str) -> Result<Option<Build>, Miss> {
    let statuses = format!(
        "/repositories/{}/commit/{head}/statuses?pagelen=100",
        id.full_name
    );
    let mut states = Vec::new();
    for page in 1..=PAGES {
        let path = match page {
            1 => statuses.clone(),
            page => format!("{statuses}&page={page}"),
        };
        let answer = get(at, &path).await?;
        let page = values_in(&answer)?.iter();
        states.extend(page.map(|status| status["state"].as_str().unwrap_or_default().to_string()));
        if answer["next"].is_null() {
            break;
        }
    }
    Ok(build_of(&states))
}

pub(super) fn build_of(states: &[String]) -> Option<Build> {
    let has = |wanted: &[&str]| states.iter().any(|state| wanted.contains(&state.as_str()));
    if has(&["FAILED", "STOPPED"]) {
        Some(Build::Failed)
    } else if has(&["INPROGRESS"]) {
        Some(Build::Running)
    } else {
        let passed = !states.is_empty() && states.iter().all(|state| state == "SUCCESSFUL");
        passed.then_some(Build::Passed)
    }
}

pub(super) async fn size(at: &HostCtx, id: &PullId) -> Result<Details, HostError> {
    let PullId { full_name, number } = id;
    let path = format!("/repositories/{full_name}/pullrequests/{number}/diffstat?pagelen=500");
    let answer = get(at, &path).await;
    let read = answer.and_then(|answer| {
        let files = values_in(&answer)?;
        let is_whole = answer["next"].is_null();
        let count = is_whole.then_some(files.len() as u64);
        let lines = |name: &str| {
            let lines = files.iter().map(|file| file[name].as_u64());
            lines.sum::<Option<u64>>().filter(|_| is_whole)
        };
        Ok(Details {
            files: answer["size"].as_u64().or(count),
            added: lines("lines_added"),
            removed: lines("lines_removed"),
        })
    });
    read.map_err(|miss| match miss {
        Miss::Off => HostError::Unreachable("Its API refuses this sign-in.".to_string()),
        Miss::Failed(problem) => problem,
    })
}
