use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use super::Bitbucket;
use crate::calls::CallError;
use crate::hosts::GitHost;
use crate::hosts::contract::Stage;
use crate::pull::PullId;
use crate::rig::Rig;
use crate::testing::{Asked, FakeCalls, answer_with, refusal};

pub(super) const CHECKS: &str = "getBitbucketRepoPullRequestMergeability";
pub(super) const TO_REVIEW: &str = "listMyBitbucketReviewRequests";
pub(super) const MINE: &str = "listMyBitbucketPullRequests";
pub(super) const ONE_PULL: &str = "getBitbucketRepoPullRequest";
pub(super) const MERGE: &str = "mergeBitbucketRepoPullRequest";
pub(super) const APPROVE: &str = "approveBitbucketRepoPullRequest";
pub(super) const BRANCH: &str = "getBitbucketRepoBranch";

const HEAD_COMMIT: &str = "5842fd26aaaa";
const TARGET_COMMIT: &str = "0a1b2c3d4e5f";

#[derive(Default)]
pub(super) struct World {
    pub(super) workspaces: Vec<&'static str>,
    pub(super) to_review: Vec<Value>,
    pub(super) mine: Vec<Value>,
    pub(super) page_size: Option<usize>,
    pub(super) checks: HashMap<u64, Value>,
    pub(super) heads: HashMap<u64, Value>,
    pub(super) statuses: Vec<&'static str>,
    pub(super) diffstat: Value,
    pub(super) closed: HashSet<u64>,
    pub(super) keeps_branches: bool,
    pub(super) instead: HashMap<&'static str, Result<Value, CallError>>,
    pub(super) once_done: HashMap<&'static str, Result<Value, CallError>>,
}

#[derive(Clone)]
pub(super) struct Fake {
    pub(super) calls: FakeCalls,
    world: Arc<Mutex<World>>,
}

pub(super) fn row(repo: &str, number: u64) -> Value {
    json!({
        "id": number,
        "title": format!("Change {number}"),
        "state": "OPEN",
        "draft": false,
        "created_on": "2026-12-29T09:00:00.123456+00:00",
        "updated_on": format!("2026-12-30T10:00:{number:02}.123456+00:00"),
        "author": user("Ann", "ann"),
        "reviewers": [user("Me", "me")],
        "participants": [participant("Me", "me", "REVIEWER", Value::Null)],
        "source": {},
        "destination": {},
        "links": {
            "html": { "href": format!("https://bitbucket.org/{repo}/pull-requests/{number}") }
        },
    })
}

pub(super) fn user(name: &str, id: &str) -> Value {
    json!({ "uuid": format!("{{{id}}}"), "account_id": id, "display_name": name })
}

pub(super) fn participant(name: &str, id: &str, role: &str, state: Value) -> Value {
    json!({ "user": user(name, id), "role": role, "approved": state == "approved", "state": state })
}

pub(super) fn blocking(kind: &str) -> Value {
    json!({ "type": "standard_merge_check", "blocking": true, "check": { "kind": kind } })
}

fn passed() -> Value {
    let check = |kind: &str| json!({ "type": kind, "status": "PASSED", "blocking": false });
    let mut state = check("pullrequest_state_check");
    state["state"] = json!("OPEN");
    json!([
        state,
        check("current_user_permission_check"),
        check("git_mergeability_check")
    ])
}

fn number_in(path: &str) -> u64 {
    let (_, rest) = path.split_once("/pullrequests/").unwrap();
    rest.split(['?', '/']).next().unwrap().parse().unwrap()
}

fn fields_of(pull: &Value, path: &str) -> Value {
    let (_, fields) = path.split_once("?fields=").unwrap();
    let mut answer = json!({});
    for field in fields.split(',') {
        let names: Vec<&str> = field.split('.').collect();
        let [side, part, name] = names[..] else {
            panic!("{field}");
        };
        answer[side][part][name] = pull[side][part][name].clone();
    }
    answer
}

fn page_in(path: &str) -> usize {
    path.split_once("&page=")
        .map_or(1, |(_, page)| page.parse().unwrap())
}

impl World {
    fn page(&self, values: &[Value], page: usize, asked: usize) -> Value {
        let size = self.page_size.unwrap_or(asked);
        let from = values.len().min((page - 1) * size);
        let to = values.len().min(from + size);
        let mut answer = json!({ "values": values[from..to], "page": page, "pagelen": size });
        if to < values.len() {
            answer["next"] = json!("https://api.bitbucket.org/next");
        }
        answer
    }

    fn rows_in(&self, rows: &[Value], asked: &Asked) -> Result<Value, CallError> {
        let pagelen = asked.args["pagelen"].as_u64().unwrap() as usize;
        if pagelen > 50 {
            return Err(refusal(400, "Invalid pagelen"));
        }
        let page = asked
            .args
            .get("page")
            .map_or(1, |page| page.as_u64().unwrap());
        let workspace = asked.args["workspaceId"].as_str().unwrap();
        let others = self.workspaces.iter().filter(|other| **other != workspace);
        let others: Vec<String> = others.map(|o| format!("//bitbucket.org/{o}/")).collect();
        let is_there = |row: &&Value| {
            let url = row["links"]["html"]["href"].as_str().unwrap_or_default();
            !others.iter().any(|other| url.contains(other))
        };
        let rows: Vec<Value> = rows.iter().filter(is_there).cloned().collect();
        Ok(self.page(&rows, page as usize, pagelen))
    }

    fn row(&self, number: u64) -> Option<&Value> {
        let mut rows = self.to_review.iter().chain(&self.mine);
        rows.find(|row| row["id"] == number)
    }

    fn merge(&mut self, number: u64) {
        self.closed.insert(number);
        for rows in [&mut self.to_review, &mut self.mine] {
            rows.retain(|row| row["id"] != number);
        }
    }

    fn approve(&mut self, number: u64) {
        let rows = self.to_review.iter_mut().filter(|row| row["id"] == number);
        for row in rows {
            row["participants"] = json!([participant("Me", "me", "REVIEWER", json!("approved"))]);
        }
    }

    fn answer(&mut self, asked: &Asked) -> Result<Value, CallError> {
        let what = asked.what.as_str();
        let mut instead = self.instead.iter();
        let is_tool = !what.starts_with('/');
        let found = instead.find(|(name, _)| {
            if is_tool {
                what == **name
            } else {
                what.contains(**name)
            }
        });
        if let Some((_, answer)) = found {
            return answer.clone();
        }
        let missing = || refusal(404, "Failed to execute GET request: Not Found");
        let number = || asked.args["prId"].as_u64().unwrap();
        Ok(answer_with(match what {
            "atlassianUserInfo" => json!({ "accountId": "me" }),
            "listBitbucketWorkspaces" => {
                assert_eq!(asked.args, json!({}));
                let slug = |slug: &&str| json!({ "uuid": "{1}", "slug": slug });
                let values: Vec<Value> = self.workspaces.iter().map(slug).collect();
                self.page(&values, 1, 25)
            }
            TO_REVIEW => self.rows_in(&self.to_review, asked)?,
            MINE => self.rows_in(&self.mine, asked)?,
            CHECKS => {
                let checks = self.checks.get(&number()).cloned().unwrap_or(passed());
                json!({ "size": checks.as_array().unwrap().len(), "values": checks })
            }
            ONE_PULL => {
                let number = number();
                let is_closed = self.closed.contains(&number);
                if !is_closed && self.row(number).is_none() {
                    return Err(missing());
                }
                json!({
                    "id": number,
                    "state": if is_closed { "MERGED" } else { "OPEN" },
                    "source": { "branch": { "name": format!("change-{number}") } },
                    "destination": { "branch": { "name": "master" } },
                })
            }
            MERGE | APPROVE => {
                if what == MERGE {
                    self.merge(number());
                } else {
                    self.approve(number());
                }
                let done = json!({ "content": [], "isError": false });
                return self.once_done.get(what).cloned().unwrap_or(Ok(done));
            }
            BRANCH if self.keeps_branches => json!({ "name": asked.args["branchName"] }),
            path if path.contains("/pullrequests/") && path.contains("/diffstat") => {
                let elsewhere = "It sent the Hub to another address.".to_string();
                return Err(CallError::Unreachable(elsewhere));
            }
            path if path.contains("/diffstat/") => {
                let query = format!("..{TARGET_COMMIT}?topic=true&pagelen=500");
                if !path.ends_with(&query) {
                    return Err(missing());
                }
                return Ok(self.diffstat.clone());
            }
            path if path.contains("/statuses") => {
                let status = |state: &&str| json!({ "state": state, "name": "ci" });
                let statuses: Vec<Value> = self.statuses.iter().map(status).collect();
                return Ok(self.page(&statuses, page_in(path), 100));
            }
            path if path.contains("/pullrequests/") => {
                let head = self.heads.get(&number_in(path));
                let head = head.cloned().unwrap_or(json!(HEAD_COMMIT));
                let target = json!({
                    "branch": { "name": "master" },
                    "commit": { "hash": TARGET_COMMIT },
                });
                let pull = json!({
                    "source": { "commit": { "hash": head } },
                    "destination": target,
                });
                return Ok(fields_of(&pull, path));
            }
            _ => return Err(missing()),
        }))
    }
}

impl Fake {
    pub(super) fn new() -> Fake {
        let world = World {
            workspaces: vec!["acme"],
            diffstat: json!({ "values": [], "size": 0 }),
            ..World::default()
        };
        let world = Arc::new(Mutex::new(world));
        let calls = FakeCalls::default();
        calls.set_sign_in(Bitbucket.id(), Some(1));
        let answering = world.clone();
        calls.respond(move |asked| {
            let mut world = answering.lock().unwrap_or_else(PoisonError::into_inner);
            world.answer(asked)
        });
        Fake { calls, world }
    }

    pub(super) fn with(to_review: &[Value]) -> Fake {
        let fake = Fake::new();
        fake.world().to_review = to_review.to_vec();
        fake
    }

    pub(super) fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn instead(&self, what: &'static str, answer: Result<Value, CallError>) {
        self.world().instead.insert(what, answer);
    }

    pub(super) fn as_usual(&self, what: &str) {
        self.world().instead.remove(what);
    }

    pub(super) fn rig(&self) -> Rig {
        Rig::new(&[&Bitbucket], self.calls.clone())
    }

    pub(super) fn asked(&self, what: &str) -> Vec<Asked> {
        let mut asked = self.calls.asked();
        let is_path = what.contains(['/', '?']);
        asked.retain(|asked| asked.what == what || is_path && asked.what.contains(what));
        asked
    }
}

pub(crate) fn stage() -> Box<dyn Stage> {
    Box::new(Fake::with(&[row("acme/web-app", 7)]))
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
        let mut world = self.world();
        world.heads.insert(7, json!("77c1aa3b9d2e"));
        world.to_review[0]["updated_on"] = json!("2026-12-30T11:00:00+00:00");
    }

    fn close(&self) {
        let mut world = self.world();
        world.closed.insert(7);
        world.to_review.clear();
        world.mine.push(row("acme/other", 7));
    }

    fn refuse_reading(&self, said: &str) {
        self.instead(TO_REVIEW, Err(refusal(403, said)));
    }

    fn stop_answering_reads(&self) {
        self.instead(TO_REVIEW, Err(CallError::Unknown));
    }

    fn keep_branches(&self) {
        self.world().keeps_branches = true;
    }

    fn refuse_changes(&self, said: &str) {
        for change in [MERGE, APPROVE] {
            self.instead(change, Err(refusal(409, said)));
        }
    }

    fn lose_answers_to_changes(&self) {
        for change in [MERGE, APPROVE] {
            self.instead(change, Err(CallError::Unknown));
        }
    }
}
