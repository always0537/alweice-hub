use serde_json::Value;

use super::GitHub;
use super::verdict::{build_of, verdict};
use crate::hosts::answers::{needed, unix_seconds};
use crate::hosts::{GitHost, HostError};
use crate::pull::{Merge, Method, Person, PersonStatus, Pull, PullId, has_my_approval};

const PLACE: &str = "data.pull";

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Role {
    pub(super) is_author: bool,
    pub(super) is_reviewer: bool,
}

pub(super) struct Row {
    pub(super) id: PullId,
    pub(super) role: Role,
    pub(super) answer: Value,
}

impl Row {
    pub(super) fn read(answer: &Value, role: Role) -> Result<Row, HostError> {
        let full_name = needed(answer, PLACE, "/repository/nameWithOwner", Value::as_str)?;
        let id = PullId {
            full_name: full_name.to_string(),
            number: needed(answer, PLACE, "/number", Value::as_u64)?,
        };
        Ok(Row {
            id,
            role,
            answer: answer.clone(),
        })
    }

    pub(super) fn add(&mut self, role: Role) {
        self.role.is_author |= role.is_author;
        self.role.is_reviewer |= role.is_reviewer;
    }

    pub(super) fn is_open(&self) -> bool {
        self.answer["state"] == "OPEN"
    }

    pub(super) fn is_checking(&self) -> bool {
        verdict(&self.answer, &[]).0 == Merge::Checking
    }

    pub(super) fn pull(self, me: &str, required_checks: &[Value]) -> Result<Pull, HostError> {
        let answer = &self.answer;
        let text = |pointer: &str| {
            let text = needed(answer, PLACE, pointer, Value::as_str)?;
            Ok::<String, HostError>(text.to_string())
        };
        let (merge, reasons) = verdict(answer, required_checks);
        let people = people_of(answer, me);
        let Role {
            is_author,
            is_reviewer,
        } = self.role;
        Ok(Pull {
            host: GitHub.id(),
            repo: text("/repository/name")?,
            number: self.id.number,
            title: text("/title")?,
            author: login_in(answer).unwrap_or_default().to_string(),
            url: answer["url"].as_str().map(str::to_string),
            updated_at: needed(answer, PLACE, "/updatedAt", unix_seconds)?,
            mine: is_author,
            head: Some(text("/headRefOid")?),
            merge,
            reasons,
            said: None,
            build: build_of(&last_commit(answer)["statusCheckRollup"]["state"]),
            can_approve: is_reviewer && !is_author && !has_my_approval(&people),
            methods: methods_of(&answer["repository"]),
            can_delete_branch: answer["isCrossRepository"] == false,
            target: Some(text("/baseRefName")?),
            people,
            id: self.id,
        })
    }
}

pub(super) fn last_commit(pull: &Value) -> &Value {
    &pull["commits"]["nodes"][0]["commit"]
}

pub(super) fn nodes_in(list: &Value) -> impl Iterator<Item = &Value> {
    let nodes = list["nodes"].as_array().into_iter().flatten();
    nodes.filter(|node| !node.is_null())
}

fn login_in(written: &Value) -> Option<&str> {
    written["author"]["login"].as_str()
}

fn methods_of(repo: &Value) -> Vec<Method> {
    let methods = [
        ("squashMergeAllowed", Method::Squash),
        ("mergeCommitAllowed", Method::Merge),
        ("rebaseMergeAllowed", Method::Rebase),
    ];
    let allowed = methods.iter().filter(|(name, _)| repo[*name] == true);
    allowed.map(|(_, method)| *method).collect()
}

fn people_of(pull: &Value, me: &str) -> Vec<Person> {
    let person = |name: &str, status| Person {
        name: name.to_string(),
        status,
        me: name == me,
    };
    let asked = || nodes_in(&pull["reviewRequests"]).map(|request| &request["requestedReviewer"]);
    let is_asked_again = |review: &Value| {
        let login = &review["author"]["login"];
        asked().any(|asked| asked["login"] == *login)
    };
    let mut people: Vec<Person> = Vec::new();
    for review in nodes_in(&pull["latestOpinionatedReviews"]) {
        let status = match review["state"].as_str() {
            Some("APPROVED") if !is_asked_again(review) => PersonStatus::Approved,
            Some("CHANGES_REQUESTED") => PersonStatus::Changes,
            _ => continue,
        };
        people.extend(login_in(review).map(|login| person(login, status)));
    }
    let commented = nodes_in(&pull["latestReviews"]).filter_map(login_in);
    let asked_people = asked().filter_map(|asked| asked["login"].as_str());
    for login in commented.chain(asked_people) {
        let is_author = login_in(pull) == Some(login);
        if !is_author && !people.iter().any(|known| known.name == login) {
            people.push(person(login, PersonStatus::Waiting));
        }
    }
    let teams = asked().filter_map(|asked| asked["name"].as_str());
    people.extend(teams.map(|name| Person {
        name: name.to_string(),
        status: PersonStatus::Waiting,
        me: false,
    }));
    people
}
