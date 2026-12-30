//! Keeping what is known of each service up to date: its tools, whose account it is and where.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value};
use tokio::time::Instant;

use crate::errors::{ServiceError, sentence};
use crate::mcp::McpResult;
use crate::names::{Tool, Unusable, named};
use crate::service::{Lookup, Service};
use crate::services::{Services, Slot, lock};
use crate::store::SignIn;

const LOGGED_CHARS: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct ServiceTools {
    pub id: String,
    pub name: String,
    /// As the service describes them; empty until they were read.
    pub tools: Arc<Vec<Value>>,
}

/// Whether the tools of a service are being read.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    under_way: bool,
    /// Someone asked meanwhile: what comes may be older than that.
    again: bool,
}

/// What the lookups of a service gave.
#[derive(Default)]
struct Shown {
    sites: Option<Vec<String>>,
    account: Option<String>,
}

impl Services {
    /// The services somebody signed in to, also when the sign-in no longer works, with their last
    /// list of tools. Asks none of them.
    pub fn catalog(&self) -> Vec<ServiceTools> {
        let tools = |slot: &Arc<Slot>| {
            Some(ServiceTools {
                tools: slot.sign_in()?.tools.unwrap_or_default(),
                id: slot.service.id.clone(),
                name: slot.service.name.clone(),
            })
        };
        self.0.slots.iter().filter_map(tools).collect()
    }

    /// Reads the tools of every connected service again, in the background.
    pub fn refresh(&self) {
        self.0.slots.iter().for_each(|slot| self.read_again(slot));
    }

    /// Only one read of a service runs at a time. Whoever asks during one gets another after it, one
    /// for all of them.
    pub(crate) fn read_again(&self, slot: &Arc<Slot>) {
        if slot.sign_in().is_none_or(|s| s.access_token.is_none()) {
            return;
        }
        let mut reading = lock(&slot.reading);
        if reading.under_way {
            reading.again = true;
            return;
        }
        reading.under_way = true;
        let (services, slot) = (self.clone(), slot.clone());
        self.0.runtime.spawn(async move {
            loop {
                services.read(&slot).await;
                let mut reading = lock(&slot.reading);
                if !reading.again {
                    reading.under_way = false;
                    return;
                }
                reading.again = false;
            }
        });
    }

    async fn read(&self, slot: &Arc<Slot>) {
        let Some(sign_in) = slot.sign_in() else {
            return;
        };
        let deadline = Instant::now() + self.0.limits.list;
        let read = match self.tools_by(slot, deadline).await {
            Ok(tools) => Ok((tools, self.look(slot, &sign_in, deadline).await)),
            Err(ServiceError::Unreachable(reason)) => Err(reason.to_string()),
            Err(ServiceError::Refused(why)) => Err(format!("It refused: {}", sentence(&why))),
            // The sign-in itself says what is wrong.
            Err(_) => return,
        };
        let (services, now) = (self.clone(), self.0.clock.now());
        let service = slot.service.clone();
        let kept = self.change(slot, move |_, current| {
            // Another sign-in may be another account's, and once the Hub stops the next one may
            // have the database.
            let ours = |current: &SignIn| current.number == sign_in.number;
            Ok(match current {
                Some(current) if ours(&current) && !services.is_stopping() => Some(match read {
                    Ok((tools, shown)) => {
                        let old = current.tools.unwrap_or_default();
                        services.note_unusable(&service, &old, &tools);
                        SignIn {
                            tools: Some(Arc::new(tools)),
                            listed_at: Some(now),
                            list_problem: None,
                            sites: shown.sites.or(current.sites),
                            account: shown.account.or(current.account),
                            ..current
                        }
                    }
                    Err(problem) => SignIn {
                        list_problem: Some(problem),
                        ..current
                    },
                }),
                current => current,
            })
        });
        if let Err(e) = kept.await {
            self.internal(e);
        }
    }

    fn note_unusable(&self, service: &Service, old: &[Value], new: &[Value]) {
        let prefix = service.agent_prefix();
        let old = named(prefix, old);
        for tool in named(prefix, new) {
            let is_same = |o: &Tool| o.own_name == tool.own_name && o.unusable == tool.unusable;
            let Some(why) = tool.unusable.filter(|_| !old.iter().any(is_same)) else {
                continue;
            };
            let why = match why {
                Unusable::BadName => "is too long or has a character that is not allowed",
                Unusable::SameName => "is the same as another's",
            };
            // Quoted, and no longer than it needs to be known by: it comes from outside.
            let name: String = tool.own_name.chars().take(LOGGED_CHARS).collect();
            let log = &self.0.log;
            log.info(&format!(
                "service {}: the agents do not get the tool {name:?}: its name {why}",
                service.id
            ));
        }
    }

    /// Looks up what is not known yet. What cannot be read is only not shown.
    async fn look(&self, slot: &Arc<Slot>, sign_in: &SignIn, deadline: Instant) -> Shown {
        let mut shown = Shown::default();
        let mut kept = BTreeMap::new();
        let service = &slot.service;
        if sign_in.sites.is_some() && sign_in.account.is_some() {
            return shown;
        }
        // The account may need what the sites keep, also when those are known.
        if let Some(lookup) = &service.sites {
            let sites = self.look_up(slot, lookup, &mut kept, deadline).await;
            let bare = |site: String| site.trim_start_matches("https://").to_string();
            let sites: Vec<_> = sites.into_iter().map(bare).collect();
            shown.sites = (!sites.is_empty()).then_some(sites);
        }
        if let Some(lookup) = &service.account
            && sign_in.account.is_none()
        {
            let accounts = self.look_up(slot, lookup, &mut kept, deadline).await;
            shown.account = accounts.iter().find_map(|account| first_line(account));
        }
        shown
    }

    /// The texts `lookup` shows; adds what it keeps to `kept`.
    async fn look_up(
        &self,
        slot: &Arc<Slot>,
        lookup: &Lookup,
        kept: &mut BTreeMap<String, Value>,
        deadline: Instant,
    ) -> Vec<String> {
        let Some(args) = filled(&lookup.args, kept) else {
            return Vec::new();
        };
        let answer = self.call_by(slot, &lookup.tool, args, deadline).await;
        let Some(answer) = answer.ok().as_ref().and_then(data) else {
            return Vec::new();
        };
        for (name, pointer) in &lookup.keep {
            if let Some(value) = pick(&answer, pointer).first() {
                kept.insert(name.clone(), (*value).clone());
            }
        }
        let shown = pick(&answer, &lookup.show).into_iter();
        shown
            .filter_map(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .collect()
    }
}

fn first_line(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|line| !line.is_empty()).map(str::to_string)
}

/// The arguments with what was kept in place of each `{name}`; `None` when one was not.
fn filled(args: &Map<String, Value>, kept: &BTreeMap<String, Value>) -> Option<Value> {
    let fill = |value: &Value| {
        let text = value.as_str().unwrap_or_default();
        match text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
            Some(name) => kept.get(name).cloned(),
            None => Some(value.clone()),
        }
    };
    let args = args
        .iter()
        .map(|(name, value)| Some((name.clone(), fill(value)?)));
    args.collect::<Option<Map<_, _>>>().map(Value::Object)
}

/// The JSON in the text of an answer.
fn data(answer: &McpResult) -> Option<Value> {
    let texts = answer
        .content
        .iter()
        .filter_map(|part| part["text"].as_str());
    let mut data = texts.filter_map(|text| serde_json::from_str(text).ok());
    data.next().filter(|_| !answer.is_error)
}

/// Everything at `pointer`, a JSON pointer in which `*` is every item of an array.
fn pick<'a>(value: &'a Value, pointer: &str) -> Vec<&'a Value> {
    match pointer.split_once("/*") {
        None => value.pointer(pointer).into_iter().collect(),
        Some((array, rest)) => {
            let items = value.pointer(array).and_then(Value::as_array);
            let items = items.into_iter().flatten();
            items.flat_map(|item| pick(item, rest)).collect()
        }
    }
}

#[cfg(test)]
mod tests;
