use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use tokio::sync::OnceCell;

use crate::ctx::Memo;
use crate::hosts::{Details, GitHost, HostError};
use crate::pull::Pull;

const TOO_MANY_PAUSE_SECS: i64 = 5 * 60;

pub(crate) struct Board {
    columns: Vec<Column>,
}

struct Column {
    host: &'static dyn GitHost,
    signed_in: Option<SignedIn>,
}

struct SignedIn {
    number: u64,
    memo: Memo,
    pulls: Vec<Pull>,
    read_at: Option<i64>,
    problem: Option<String>,
    updating: bool,
    started_at: Option<i64>,
    paused_until: Option<i64>,
    details: HashMap<String, DetailsOfCommit>,
}

struct DetailsOfCommit {
    commit: (Option<String>, Option<i64>),
    read: Arc<OnceCell<Details>>,
}

pub(crate) struct Visit {
    pub(crate) host: &'static dyn GitHost,
    pub(crate) sign_in: u64,
    pub(crate) memo: Memo,
    pub(crate) is_paused: bool,
}

pub(crate) struct Update {
    pub(crate) visit: Visit,
    pub(crate) before: Vec<Pull>,
}

pub(crate) struct DetailsWanted {
    pub(crate) visit: Visit,
    pub(crate) pull: Pull,
    pub(crate) read: Arc<OnceCell<Details>>,
}

impl Column {
    fn visit(&self, now: i64) -> Option<Visit> {
        let signed_in = self.signed_in.as_ref()?;
        Some(Visit {
            host: self.host,
            sign_in: signed_in.number,
            memo: signed_in.memo.clone(),
            is_paused: signed_in.is_paused(now),
        })
    }

    fn start(&mut self, now: i64) -> Option<Update> {
        let visit = self.visit(now)?;
        let signed_in = self.signed_in.as_mut()?;
        signed_in.updating = true;
        signed_in.started_at = Some(now);
        Some(Update {
            visit,
            before: signed_in.pulls.clone(),
        })
    }
}

impl SignedIn {
    fn new(number: u64) -> SignedIn {
        SignedIn {
            number,
            memo: Memo::default(),
            pulls: Vec::new(),
            read_at: None,
            problem: None,
            updating: false,
            started_at: None,
            paused_until: None,
            details: HashMap::new(),
        }
    }

    fn is_paused(&self, now: i64) -> bool {
        self.paused_until.is_some_and(|until| now < until)
    }

    fn pause(&mut self, now: i64) {
        self.paused_until = Some(now.saturating_add(TOO_MANY_PAUSE_SECS));
        self.problem = Some(HostError::TooMany.problem());
    }

    fn may_start(&self, max_age: i64, now: i64) -> bool {
        let is_recent = |at: i64| (at..at.saturating_add(max_age)).contains(&now);
        !self.updating && !self.is_paused(now) && !self.started_at.is_some_and(is_recent)
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct View {
    updating: bool,
    hosts: Vec<HostView>,
    pulls: Vec<PullView>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct HostView {
    id: &'static str,
    name: &'static str,
    read_at: Option<i64>,
    problem: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
struct PullView {
    key: String,
    #[serde(flatten)]
    pull: Pull,
}

impl View {
    pub(crate) fn shows_the_same(&self, other: &View) -> bool {
        let same_host = |(a, b): (&HostView, &HostView)| {
            (a.id, &a.problem, a.read_at.is_some()) == (b.id, &b.problem, b.read_at.is_some())
        };
        self.pulls == other.pulls
            && self.hosts.len() == other.hosts.len()
            && self.hosts.iter().zip(&other.hosts).all(same_host)
    }
}

impl Board {
    pub(crate) fn new(
        hosts: Vec<&'static dyn GitHost>,
        number_of: impl Fn(&str) -> Option<u64>,
    ) -> Board {
        let column = |host: &'static dyn GitHost| Column {
            host,
            signed_in: number_of(host.id()).map(SignedIn::new),
        };
        Board {
            columns: hosts.into_iter().map(column).collect(),
        }
    }

    pub(crate) fn follow_sign_ins(
        &mut self,
        number_of: impl Fn(&str) -> Option<u64>,
        now: i64,
    ) -> Vec<Update> {
        let mut updates = Vec::new();
        for column in &mut self.columns {
            let number = number_of(column.host.id());
            if number != column.signed_in.as_ref().map(|s| s.number) {
                column.signed_in = number.map(SignedIn::new);
                updates.extend(column.start(now));
            }
        }
        updates
    }

    pub(crate) fn start_older_than(&mut self, max_age: i64, now: i64) -> Vec<Update> {
        let may_start = |column: &&mut Column| {
            let signed_in = column.signed_in.as_ref();
            signed_in.is_some_and(|s| s.may_start(max_age, now))
        };
        let columns = self.columns.iter_mut().filter(may_start);
        columns.filter_map(|column| column.start(now)).collect()
    }

    pub(crate) fn finish(
        &mut self,
        update: &Update,
        sign_in_now: Option<u64>,
        read: Result<Vec<Pull>, HostError>,
        now: i64,
    ) {
        let Some(signed_in) = self.signed_in_as(&update.visit) else {
            return;
        };
        signed_in.updating = false;
        if sign_in_now != Some(update.visit.sign_in) {
            return;
        }
        match read {
            Ok(pulls) => {
                signed_in.pulls = pulls;
                let pulls = signed_in.pulls.iter();
                let keys: Vec<String> = pulls.map(Pull::key).collect();
                signed_in.details.retain(|key, _| keys.contains(key));
                signed_in.read_at = Some(now);
                signed_in.problem = None;
            }
            Err(error) => signed_in.problem = Some(error.problem()),
        }
    }

    pub(crate) fn pause(&mut self, visit: &Visit, now: i64) {
        if let Some(signed_in) = self.signed_in_as(visit) {
            signed_in.pause(now);
        }
    }

    fn signed_in_as(&mut self, visit: &Visit) -> Option<&mut SignedIn> {
        let mut columns = self.columns.iter_mut();
        let column = columns.find(|column| column.host.id() == visit.host.id())?;
        let signed_in = column.signed_in.as_mut();
        signed_in.filter(|signed_in| signed_in.number == visit.sign_in)
    }

    pub(crate) fn details_of(&mut self, key: &str, now: i64) -> Option<DetailsWanted> {
        self.columns.iter_mut().find_map(|column| {
            let visit = column.visit(now)?;
            let signed_in = column.signed_in.as_mut()?;
            let pull = signed_in
                .pulls
                .iter()
                .find(|pull| pull.key() == key)?
                .clone();
            let head = pull.head.clone();
            let updated_at = head.is_none().then_some(pull.updated_at);
            let commit = (head, updated_at);
            let known = signed_in.details.get(key);
            let read = match known.filter(|known| known.commit == commit) {
                Some(known) => known.read.clone(),
                None => {
                    let read = Arc::<OnceCell<Details>>::default();
                    let details = DetailsOfCommit {
                        commit,
                        read: read.clone(),
                    };
                    signed_in.details.insert(key.to_string(), details);
                    read
                }
            };
            Some(DetailsWanted { visit, pull, read })
        })
    }

    pub(crate) fn view(&self) -> View {
        let mut view = View {
            updating: false,
            hosts: Vec::new(),
            pulls: Vec::new(),
        };
        for column in &self.columns {
            let Some(signed_in) = &column.signed_in else {
                continue;
            };
            view.updating |= signed_in.updating;
            view.hosts.push(HostView {
                id: column.host.id(),
                name: column.host.name(),
                read_at: signed_in.read_at,
                problem: signed_in.problem.clone(),
            });
            view.pulls
                .extend(signed_in.pulls.iter().map(|pull| PullView {
                    key: pull.key(),
                    pull: pull.clone(),
                }));
        }
        let newest_first = |a: &PullView, b: &PullView| {
            let order = |view: &PullView| Reverse(view.pull.updated_at);
            (order(a), &a.key).cmp(&(order(b), &b.key))
        };
        view.pulls.sort_by(newest_first);
        view
    }
}

#[cfg(test)]
mod tests;
