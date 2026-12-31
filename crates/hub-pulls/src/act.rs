use std::time::Duration;

use axum::http::StatusCode;
use hub_base::error::ApiError;
use tokio::time::{Instant, sleep, timeout_at};

use crate::ctx::HostCtx;
use crate::hosts::{GitHost, HostError, MergeHow, Merged};
use crate::pull::{Pull, PullId};

const READ_AGAIN_UNTIL: Duration = Duration::from_secs(20);
const SEND_UNTIL: Duration = Duration::from_secs(60);
const FIND_OUT_UNTIL: Duration = Duration::from_secs(80);
const LOOKS: usize = 3;
const BETWEEN_LOOKS: Duration = Duration::from_secs(2);

const NO_REASON: &str = "It gave no reason.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Merge(MergeHow),
    Approve,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) head: Option<String>,
    pub(crate) updated_at: i64,
}

impl Seen {
    fn is_still(&self, now: &Pull) -> bool {
        match (&self.head, &now.head) {
            (Some(seen), Some(now)) => seen == now,
            _ => self.updated_at == now.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    Done(Merged),
    NewCommits(Option<Box<Pull>>),
    Gone,
    Busy,
    NoSuchMethod,
    Refused(String),
    Unreachable(&'static str, String),
    NotKnown,
}

impl Outcome {
    pub(crate) fn answer(self) -> Result<Merged, ApiError> {
        let failed = |code, message| ApiError::new(StatusCode::FAILED_DEPENDENCY, code, message);
        Err(match self {
            Outcome::Done(merged) => return Ok(merged),
            Outcome::NewCommits(_) => ApiError::new(
                StatusCode::CONFLICT,
                "NEW_COMMITS",
                "This PR has new commits. Check it again.",
            ),
            Outcome::Gone => ApiError::new(
                StatusCode::NOT_FOUND,
                "PULL_GONE",
                "This PR is no longer open.",
            ),
            Outcome::Busy => ApiError::new(
                StatusCode::CONFLICT,
                "BUSY",
                "This PR is being merged or approved.",
            ),
            Outcome::NoSuchMethod => {
                ApiError::bad_request("This PR cannot be merged with this \"method\".")
            }
            Outcome::Refused(said) if said.is_empty() => {
                failed("HOST_REFUSED", NO_REASON.to_string())
            }
            Outcome::Refused(said) => failed("HOST_REFUSED", said),
            Outcome::Unreachable(host, why) => {
                failed("HOST_UNREACHABLE", format!("Could not reach {host}: {why}"))
            }
            Outcome::NotKnown => failed(
                "NOT_KNOWN",
                "It is not known whether this was done. Check before trying again.".to_string(),
            ),
        })
    }
}

pub(crate) async fn carry_out(
    host: &(dyn GitHost + 'static),
    at: &HostCtx,
    id: &PullId,
    seen: &Seen,
    action: Action,
) -> Outcome {
    let started = Instant::now();
    let unreachable = |why| Outcome::Unreachable(host.name(), why);
    let newest = timeout_at(started + READ_AGAIN_UNTIL, host.one_to_show(at, id)).await;
    let pull = match newest {
        Ok(Ok(Some(pull))) => pull,
        Ok(Ok(None)) => return Outcome::Gone,
        Ok(Err(error)) => return unreachable(error.problem()),
        Err(_) => return unreachable("It did not answer in time.".to_string()),
    };
    if !seen.is_still(&pull) {
        return Outcome::NewCommits(Some(Box::new(pull)));
    }
    let send = async {
        match action {
            Action::Merge(how) => host.merge(at, &pull, how).await,
            Action::Approve => host.approve(at, &pull).await.map(|()| Merged::default()),
        }
    };
    let sent = timeout_at(started + SEND_UNTIL, send).await;
    match sent.unwrap_or(Err(HostError::Unknown)) {
        Ok(merged) => Outcome::Done(merged),
        Err(HostError::Refused(said)) => Outcome::Refused(said),
        Err(HostError::NewCommits) => Outcome::NewCommits(None),
        Err(HostError::Gone) => Outcome::Gone,
        Err(error @ (HostError::Unreachable(_) | HostError::TooMany)) => {
            unreachable(error.problem())
        }
        Err(HostError::Unknown) => {
            let look = find_out(host, at, id, action);
            let was_done = timeout_at(started + FIND_OUT_UNTIL, look).await;
            if was_done.unwrap_or(false) {
                Outcome::Done(Merged::default())
            } else {
                Outcome::NotKnown
            }
        }
    }
}

async fn find_out(host: &dyn GitHost, at: &HostCtx, id: &PullId, action: Action) -> bool {
    for look in 0..LOOKS {
        if look > 0 {
            sleep(BETWEEN_LOOKS).await;
        }
        let was_done = match (action, host.one(at, id).await) {
            (Action::Merge(_), Ok(pull)) => pull.is_none(),
            (Action::Approve, Ok(Some(pull))) => pull.has_my_approval(),
            (Action::Approve, Ok(None)) | (_, Err(_)) => false,
        };
        if was_done {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
