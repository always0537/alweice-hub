use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use super::GitHub;
use crate::calls::CallError;
use crate::hosts::GitHost;
use crate::hosts::contract::Stage;
use crate::pull::PullId;
use crate::rig::Rig;
use crate::testing::{Asked, FakeCalls};

pub(super) const HEAD: &str = "5842fd26aaaa5842fd26aaaa5842fd26aaaa5842";
pub(super) const PUSHED: &str = "77c1aa3b9d2e77c1aa3b9d2e77c1aa3b9d2e77c1";

type Answer = Result<Value, CallError>;

#[derive(Default)]
pub(super) struct World {
    pub(super) pulls: Vec<Value>,
    pub(super) mine: Vec<u64>,
    pub(super) asked: Vec<u64>,
    pub(super) reviewed: Vec<u64>,
    pub(super) later_states: HashMap<u64, Vec<&'static str>>,
    pub(super) checks: Value,
    pub(super) search_is_behind: bool,
    pub(super) fails_after: Option<(&'static str, Answer)>,
    pub(super) pulls_into_branch: u64,
    pub(super) pulls_from_branch: Vec<&'static str>,
    pub(super) has_no_branch: bool,
    pub(super) pushed_before_changes: bool,
    pub(super) state_after_changes: Option<&'static str>,
    pub(super) is_silent_after_changes: bool,
    pub(super) instead: HashMap<&'static str, Answer>,
}

#[derive(Clone)]
pub(super) struct Fake {
    pub(super) calls: FakeCalls,
    world: Arc<Mutex<World>>,
}

pub(super) fn pull(number: u64) -> Value {
    json!({
        "id": format!("PR_{number}"),
        "state": "OPEN",
        "number": number,
        "title": format!("Change {number}"),
        "url": format!("https://github.com/acme/web-app/pull/{number}"),
        "updatedAt": format!("2026-12-30T10:{:02}:{:02}Z", number / 60, number % 60),
        "isDraft": false,
        "isCrossRepository": false,
        "headRefOid": HEAD,
        "headRefName": format!("change-{number}"),
        "baseRefName": "main",
        "mergeable": "MERGEABLE",
        "mergeStateStatus": "CLEAN",
        "reviewDecision": null,
        "author": { "login": "ann" },
        "repository": {
            "name": "web-app",
            "nameWithOwner": "acme/web-app",
            "viewerPermission": "WRITE",
            "squashMergeAllowed": true,
            "mergeCommitAllowed": true,
            "rebaseMergeAllowed": true,
        },
        "commits": { "nodes": [{ "commit": { "statusCheckRollup": null } }] },
        "latestOpinionatedReviews": { "nodes": [] },
        "latestReviews": { "nodes": [] },
        "reviewRequests": { "nodes": [asked_person("me")] },
        "changedFiles": 3,
        "additions": 120,
        "deletions": 34,
    })
}

pub(super) fn asked_person(login: &str) -> Value {
    json!({ "requestedReviewer": { "login": login } })
}

pub(super) fn asked_team(name: &str) -> Value {
    json!({ "requestedReviewer": { "name": name } })
}

pub(super) fn review(login: &str, state: &str) -> Value {
    json!({ "state": state, "author": { "login": login } })
}

pub(super) fn error(kind: &str, message: &str) -> Value {
    json!({ "type": kind, "path": ["x"], "message": message })
}

pub(super) fn refused(message: &str) -> Answer {
    Ok(json!({ "data": null, "errors": [error("UNPROCESSABLE", message)] }))
}

pub(super) fn operation(asked: &Asked) -> &str {
    let query = asked.args["query"].as_str().unwrap();
    query.split([' ', '(']).nth(1).unwrap()
}

fn page_size(asked: &Asked) -> usize {
    let query = asked.args["query"].as_str().unwrap();
    let (_, size) = query.split_once("first: ").unwrap();
    size.split(',').next().unwrap().parse().unwrap()
}

impl World {
    pub(super) fn change(&mut self, number: u64, field: &str, value: Value) {
        let mut pulls = self.pulls.iter_mut();
        let pull = pulls.find(|pull| pull["number"] == number).unwrap();
        pull[field] = value;
    }

    fn pull(&self, number: u64) -> Option<&Value> {
        self.pulls.iter().find(|pull| pull["number"] == number)
    }

    fn found(&self, asked: &Asked) -> Value {
        let variables = &asked.args["variables"];
        let size = page_size(asked);
        let lists = [
            ("mine", "author:@me", &self.mine),
            ("asked", "review-requested:@me", &self.asked),
            ("reviewed", "reviewed-by:@me", &self.reviewed),
        ];
        let mut found = json!({ "viewer": { "login": "me" } });
        for (name, whose, numbers) in lists {
            let is_read = &variables[format!("{name}IsRead")];
            if operation(asked) == "List" && is_read.as_bool().unwrap() {
                continue;
            }
            let query = variables[name].as_str().unwrap();
            let start = format!("is:pr is:open {whose}");
            let repo = query.strip_prefix(&start).unwrap().strip_prefix(" repo:");
            let pulls = numbers.iter().filter_map(|number| self.pull(*number));
            let nodes = pulls.filter(|pull| {
                let full_name = pull["repository"]["nameWithOwner"].as_str();
                (self.search_is_behind || pull["state"] == "OPEN")
                    && (repo.is_none() || repo == full_name)
            });
            let nodes: Vec<&Value> = nodes.collect();
            let after = variables[format!("{name}After")].as_str();
            let from = after.map_or(0, |after| after.parse().unwrap());
            let to = nodes.len().min(from + size);
            let more = json!({ "hasNextPage": to < nodes.len(), "endCursor": to.to_string() });
            found[name] = json!({ "nodes": nodes[from..to], "pageInfo": more });
        }
        found
    }

    fn look_again(&mut self, number: u64) {
        let states = self.later_states.get_mut(&number);
        if let Some(state) = states.map(|states| states.remove(0)) {
            self.change(number, "mergeStateStatus", json!(state));
            self.change(number, "mergeable", json!("MERGEABLE"));
        }
    }

    fn meanwhile(&mut self) {
        if self.pushed_before_changes {
            for pull in &mut self.pulls {
                pull["headRefOid"] = json!(PUSHED);
            }
        }
        if let Some(state) = self.state_after_changes {
            for pull in &mut self.pulls {
                pull["state"] = json!(state);
            }
        }
        if self.is_silent_after_changes {
            self.instead.insert("Newest", Err(CallError::Unknown));
        }
    }

    fn merge(&mut self, input: &Value) -> Value {
        let number = self.number_of(&input["pullRequestId"]);
        self.change(number, "state", json!("MERGED"));
        json!({ "mergePullRequest": { "pullRequest": self.pull(number) } })
    }

    fn approve(&mut self, input: &Value) -> Value {
        let number = self.number_of(&input["pullRequestId"]);
        let reviews = json!({ "nodes": [review("me", "APPROVED")] });
        self.change(number, "latestOpinionatedReviews", reviews);
        self.change(number, "reviewRequests", json!({ "nodes": [] }));
        let review = json!({ "state": "APPROVED" });
        json!({ "addPullRequestReview": { "pullRequestReview": review } })
    }

    fn number_of(&self, id: &Value) -> u64 {
        let pull = self.pulls.iter().find(|pull| pull["id"] == *id);
        pull.unwrap()["number"].as_u64().unwrap()
    }

    fn repository(&self) -> Value {
        let from_branch = self.pulls_from_branch.iter().map(|id| json!({ "id": id }));
        let from_branch = json!({ "nodes": from_branch.collect::<Vec<_>>() });
        let branch = json!({ "id": "REF", "associatedPullRequests": from_branch });
        let branch = (!self.has_no_branch).then_some(branch);
        let into_branch = json!({ "totalCount": self.pulls_into_branch });
        json!({ "repository": { "ref": branch, "pullRequests": into_branch } })
    }

    fn answer(&mut self, asked: &Asked) -> Answer {
        assert_eq!(asked.what, "/graphql");
        let operation = operation(asked);
        if ["Merge", "Approve"].contains(&operation) {
            self.meanwhile();
        }
        if let Some(answer) = self.instead.get(operation) {
            return answer.clone();
        }
        let variables = &asked.args["variables"];
        if let Some((cursor, answer)) = &self.fails_after
            && variables["askedAfter"] == *cursor
        {
            return answer.clone();
        }
        let data = match operation {
            "List" => Some(self.found(asked)),
            "Merge" => Some(self.merge(&variables["input"])),
            "Approve" => Some(self.approve(&variables["input"])),
            "DeleteBranch" => Some(json!({ "deleteRef": { "clientMutationId": null } })),
            "UsesOfBranch" | "Branch" => Some(self.repository()),
            _ => None,
        };
        if let Some(data) = data {
            return Ok(json!({ "data": data }));
        }
        let number = variables["number"].as_u64().unwrap();
        if operation == "Again" {
            self.look_again(number);
        }
        let Some(pull) = self.pull(number) else {
            let missing = error("NOT_FOUND", "Could not resolve to a PullRequest.");
            let data = json!({ "repository": { "pullRequest": null } });
            return Ok(json!({ "data": data, "errors": [missing] }));
        };
        let mut data = match operation {
            "One" => self.found(asked),
            _ => json!({}),
        };
        data["repository"] = json!({ "pullRequest": pull });
        if operation == "RequiredChecks" {
            let rollup = json!({ "contexts": { "nodes": self.checks } });
            let commit = json!({ "statusCheckRollup": rollup });
            data["repository"]["pullRequest"]["commits"]["nodes"][0]["commit"] = commit;
        }
        Ok(json!({ "data": data }))
    }
}

impl Fake {
    pub(super) fn asking_me(pulls: &[Value]) -> Fake {
        let numbers = pulls.iter().map(|pull| pull["number"].as_u64().unwrap());
        let world = World {
            asked: numbers.collect(),
            pulls: pulls.to_vec(),
            checks: json!([]),
            ..World::default()
        };
        let world = Arc::new(Mutex::new(world));
        let calls = FakeCalls::default();
        calls.set_sign_in(GitHub.id(), Some(1));
        let answering = world.clone();
        calls.respond(move |asked| {
            let mut world = answering.lock().unwrap_or_else(PoisonError::into_inner);
            world.answer(asked)
        });
        Fake { calls, world }
    }

    pub(super) fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn instead(&self, operation: &'static str, answer: Answer) {
        self.world().instead.insert(operation, answer);
    }

    pub(super) fn as_usual(&self, operation: &str) {
        self.world().instead.remove(operation);
    }

    pub(super) fn rig(&self) -> Rig {
        Rig::new(&[&GitHub], self.calls.clone())
    }

    pub(super) fn operations(&self) -> Vec<String> {
        let asked = self.calls.asked();
        let names = asked.iter().map(|asked| operation(asked).to_string());
        names.collect()
    }

    pub(super) fn variables_of(&self, wanted: &str) -> Vec<Value> {
        let mut asked = self.calls.asked();
        asked.retain(|asked| operation(asked) == wanted);
        let variables = asked.iter().map(|asked| asked.args["variables"].clone());
        variables.collect()
    }
}

pub(crate) fn stage() -> Box<dyn Stage> {
    Box::new(Fake::asking_me(&[pull(7)]))
}

impl Stage for Fake {
    fn calls(&self) -> FakeCalls {
        self.calls.clone()
    }

    fn pull(&self) -> PullId {
        PullId {
            full_name: "acme/web-app".to_string(),
            number: 7,
        }
    }

    fn push_a_commit(&self) {
        self.world().change(7, "headRefOid", json!(PUSHED));
    }

    fn close(&self) {
        self.world().change(7, "state", json!("MERGED"));
    }

    fn refuse_reading(&self, said: &str) {
        self.instead("List", refused(said));
    }

    fn stop_answering_reads(&self) {
        self.instead("List", Err(CallError::Unknown));
    }

    fn keep_branches(&self) {
        self.instead("DeleteBranch", refused("GitHub kept it."));
    }

    fn refuse_changes(&self, said: &str) {
        for change in ["Merge", "Approve"] {
            self.instead(change, refused(said));
        }
    }

    fn lose_answers_to_changes(&self) {
        for change in ["Merge", "Approve"] {
            self.instead(change, Err(CallError::Unknown));
        }
    }
}
