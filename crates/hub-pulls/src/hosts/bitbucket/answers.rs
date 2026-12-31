use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::List;
use crate::hosts::HostError;
use crate::pull::{Person, PersonStatus, PullId};

pub(super) const OPEN: &str = "OPEN";

const LISTED: &str = "data.values[]";

pub(super) fn needed<'a, T>(
    answer: &'a Value,
    place: &str,
    pointer: &str,
    read: impl FnOnce(&'a Value) -> Option<T>,
) -> Result<T, HostError> {
    let found = answer.pointer(pointer).and_then(read);
    found.ok_or_else(|| {
        let path = pointer.replace('/', ".");
        HostError::Unreachable(format!("the answer has no {place}{path}"))
    })
}

pub(super) struct Row {
    pub(super) id: PullId,
    pub(super) repo: String,
    pub(super) title: String,
    pub(super) author: String,
    pub(super) url: String,
    pub(super) updated_at: i64,
    pub(super) is_open: bool,
    pub(super) is_draft: bool,
    pub(super) is_mine: bool,
    pub(super) is_reviewer: bool,
    pub(super) people: Vec<Person>,
}

impl Row {
    pub(super) fn read(value: &Value, me: &str, list: List) -> Result<Row, HostError> {
        let number = needed(value, LISTED, "/id", Value::as_u64)?;
        let title = needed(value, LISTED, "/title", Value::as_str)?;
        let updated_at = needed(value, LISTED, "/updated_on", unix_seconds)?;
        let link = |url: &'_ Value| {
            let url = url.as_str()?;
            Some((url.to_string(), repo_in(url)?))
        };
        let (url, (workspace, repo)) = needed(value, LISTED, "/links/html/href", link)?;
        let author = &value["author"];
        let is_mine = match author["account_id"].as_str() {
            Some(author) => author == me,
            None => list == List::Mine,
        };
        let asked = value["reviewers"].as_array().into_iter().flatten();
        let is_reviewer = list == List::ToReview || asked.clone().any(|asked| is(asked, me));
        Ok(Row {
            id: PullId {
                full_name: format!("{workspace}/{repo}"),
                number,
            },
            repo,
            title: title.to_string(),
            author: name_of(author),
            url,
            updated_at,
            is_open: value["state"].as_str().is_none_or(|state| state == OPEN),
            is_draft: value["draft"] == true,
            is_mine,
            is_reviewer,
            people: people_of(value, asked, me),
        })
    }

    pub(super) fn add(&mut self, other: &Row) {
        self.is_mine |= other.is_mine;
        self.is_reviewer |= other.is_reviewer;
    }
}

fn unix_seconds(time: &Value) -> Option<i64> {
    let time = OffsetDateTime::parse(time.as_str()?, &Rfc3339).ok()?;
    Some(time.unix_timestamp())
}

fn repo_in(url: &str) -> Option<(String, String)> {
    let (_, address) = url.split_once("://")?;
    let mut parts = address.split('/').skip(1);
    let (workspace, repo) = (parts.next()?, parts.next()?);
    let is_pull = parts.next()? == "pull-requests";
    let is_name = |name: &str| {
        let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        !name.trim_matches('.').is_empty() && name.chars().all(known)
    };
    let is_good = is_pull && is_name(workspace) && is_name(repo);
    is_good.then(|| (workspace.to_string(), repo.to_string()))
}

fn is(user: &Value, me: &str) -> bool {
    user["account_id"] == me
}

fn name_of(user: &Value) -> String {
    user["display_name"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn people_of<'a>(
    value: &'a Value,
    asked: impl Iterator<Item = &'a Value>,
    me: &str,
) -> Vec<Person> {
    let person = |user: &Value, status| Person {
        name: name_of(user),
        status,
        me: is(user, me),
    };
    let mut known = Vec::new();
    let mut people = Vec::new();
    let participants = value["participants"].as_array().into_iter().flatten();
    for participant in participants {
        let status = match participant["state"].as_str() {
            Some("approved") => PersonStatus::Approved,
            Some("changes_requested") => PersonStatus::Changes,
            _ if participant["role"] == "REVIEWER" => PersonStatus::Waiting,
            _ => continue,
        };
        let user = &participant["user"];
        known.push(&user["account_id"]);
        people.push(person(user, status));
    }
    let waiting = asked.filter(|asked| !known.contains(&&asked["account_id"]));
    people.extend(waiting.map(|asked| person(asked, PersonStatus::Waiting)));
    people
}

pub(super) fn has_my_approval(people: &[Person]) -> bool {
    let is_mine = |person: &Person| person.me && person.status == PersonStatus::Approved;
    people.iter().any(is_mine)
}
