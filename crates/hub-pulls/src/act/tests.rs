use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use hub_base::clock::ManualClock;
use hub_base::testing::START;

use super::*;
use crate::ctx::Memo;
use crate::hosts::Details;
use crate::pull::Method;
use crate::testing::{FakeCalls, ONE};

const NEVER: Duration = Duration::from_secs(3600);
const NOW: Duration = Duration::ZERO;

struct Scripted {
    read: Duration,
    send: Duration,
    look: Duration,
    asked: Mutex<Vec<(&'static str, Duration)>>,
    started: Instant,
}

impl Scripted {
    fn new(read: Duration, send: Duration, look: Duration) -> Scripted {
        Scripted {
            read,
            send,
            look,
            asked: Mutex::default(),
            started: Instant::now(),
        }
    }

    fn note(&self, what: &'static str) -> usize {
        let mut asked = self.asked.lock().unwrap();
        asked.push((what, self.started.elapsed()));
        asked.iter().filter(|(known, _)| *known == what).count()
    }

    fn asked(&self) -> Vec<(&'static str, u64)> {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .map(|(what, at)| (*what, at.as_secs()))
            .collect()
    }
}

#[async_trait]
impl GitHost for Scripted {
    fn id(&self) -> &'static str {
        ONE.id()
    }

    fn name(&self) -> &'static str {
        ONE.name()
    }

    fn list_url_domain(&self) -> &'static str {
        ONE.list_url_domain()
    }

    async fn list(&self, _: &HostCtx, _: &[Pull]) -> Result<Vec<Pull>, HostError> {
        unreachable!("nothing here lists")
    }

    async fn one(&self, _: &HostCtx, id: &PullId) -> Result<Option<Pull>, HostError> {
        let is_first = self.note("read") == 1;
        sleep(if is_first { self.read } else { self.look }).await;
        Ok(Some(ONE.pull(id.number, 10)))
    }

    async fn details(&self, _: &HostCtx, _: &Pull) -> Result<Details, HostError> {
        unreachable!("nothing here asks for the size")
    }

    async fn merge(&self, _: &HostCtx, _: &Pull, _: MergeHow) -> Result<Merged, HostError> {
        self.note("send");
        sleep(self.send).await;
        Err(HostError::Unknown)
    }

    async fn approve(&self, _: &HostCtx, _: &Pull) -> Result<(), HostError> {
        self.note("send");
        sleep(self.send).await;
        Err(HostError::Unknown)
    }
}

#[tokio::test(start_paused = true)]
async fn the_deadlines() {
    let merge = Action::Merge(MergeHow {
        method: Method::Squash,
        delete_branch: false,
    });
    let seen = Seen {
        head: None,
        updated_at: 10,
    };
    let too_late = Outcome::Unreachable("One", "It did not answer in time.".to_string());
    let used_up = Duration::from_secs(19);
    for (read, send, look, outcome, asked, over) in [
        (NEVER, NOW, NOW, too_late, vec![("read", 0)], 20),
        (
            used_up,
            NEVER,
            NEVER,
            Outcome::NotKnown,
            vec![("read", 0), ("send", 19), ("read", 60)],
            80,
        ),
        (
            NOW,
            NOW,
            NOW,
            Outcome::NotKnown,
            vec![
                ("read", 0),
                ("send", 0),
                ("read", 0),
                ("read", 2),
                ("read", 4),
            ],
            4,
        ),
    ] {
        for action in [merge, Action::Approve] {
            let host = Scripted::new(read, send, look);
            let clock = Arc::new(ManualClock::new(START));
            let calls = Arc::new(FakeCalls::default());
            let at = HostCtx::new("one", calls, clock, Memo::default(), false);
            let id = ONE.pull(1, 10).id;
            assert_eq!(carry_out(&host, &at, &id, &seen, action).await, outcome);
            assert_eq!(host.asked(), asked);
            assert_eq!(host.started.elapsed().as_secs(), over);
        }
    }
}

#[test]
fn what_the_page_is_told() {
    let branch_problem = Some("One kept it.".to_string());
    let merged = Outcome::Done(Merged { branch_problem }).answer().unwrap();
    let json = serde_json::to_value(merged).unwrap();
    assert_eq!(json, serde_json::json!({ "branchProblem": "One kept it." }));
    let json = serde_json::to_value(Merged::default()).unwrap();
    assert_eq!(json, serde_json::json!({ "branchProblem": null }));

    let new_commits = "This PR has new commits. Check it again.";
    let refused = "Two approvals are missing.";
    for (outcome, status, code, message) in [
        (Outcome::NewCommits(None), 409, "NEW_COMMITS", new_commits),
        (
            Outcome::Gone,
            404,
            "PULL_GONE",
            "This PR is no longer open.",
        ),
        (
            Outcome::Busy,
            409,
            "BUSY",
            "This PR is being merged or approved.",
        ),
        (
            Outcome::NoSuchMethod,
            400,
            "BAD_REQUEST",
            "This PR cannot be merged with this \"method\".",
        ),
        (
            Outcome::Refused(refused.to_string()),
            424,
            "HOST_REFUSED",
            refused,
        ),
        (
            Outcome::Refused(String::new()),
            424,
            "HOST_REFUSED",
            "It gave no reason.",
        ),
        (
            Outcome::Unreachable("One", "The connection failed.".to_string()),
            424,
            "HOST_UNREACHABLE",
            "Could not reach One: The connection failed.",
        ),
        (
            Outcome::NotKnown,
            424,
            "NOT_KNOWN",
            "It is not known whether this was done. Check before trying again.",
        ),
    ] {
        let error = outcome.answer().unwrap_err();
        let told = (error.status.as_u16(), error.code, error.message.as_str());
        assert_eq!(told, (status, code, message));
    }
}
