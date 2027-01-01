use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub session: String,
    pub hub: String,
    pub title: String,
    pub machine: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    pub hub: String,
    pub held: bool,
    pub elsewhere: Vec<Member>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Reports {
    pub no: i64,
    pub read: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    Waiting,
    #[default]
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    Lead,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandedBy {
    Lead,
    Hub,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub request_id: String,
    pub to: WaitsFor,
    pub by: Option<HandedBy>,
    #[serde(default)]
    pub user_only: bool,
    pub note: Option<String>,
    pub request: Value,
    pub outcome: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub cwd: String,
    pub title: String,
    pub updated_at: i64,
    pub state: SessionState,
    pub turn_running: bool,
    pub background: usize,
    pub timers: usize,
    pub returning: bool,
    pub held_by_quota: bool,
    pub goes_on_later: bool,
    pub owner: Option<String>,
    pub lead: Option<Member>,
    pub team: Option<Team>,
    pub report: Option<Reports>,
    pub unread: BTreeMap<String, i64>,
    pub asks: Vec<Ask>,
}

fn read<T: for<'a> Deserialize<'a>>(value: &Value) -> Option<T> {
    T::deserialize(value).ok()
}

fn each<T: for<'a> Deserialize<'a>>(values: &Value) -> Vec<T> {
    let values = values.as_array().into_iter().flatten();
    values.filter_map(read).collect()
}

fn background_and_timers(items: &Value) -> (usize, usize) {
    let items: Vec<&Value> = items.as_array().into_iter().flatten().collect();
    let timers = items.iter().filter(|item| item["kind"] == "scheduled");
    let timers = timers.count();
    (items.len() - timers, timers)
}

fn says_quota(notes: &Value) -> bool {
    let mut notes = notes.as_array().into_iter().flatten();
    notes.any(|note| note["kind"] == "quota")
}

impl Session {
    pub fn read(view: &Value) -> Option<Session> {
        let mut session = Session {
            id: view["id"].as_str()?.to_string(),
            ..Session::default()
        };
        session.change(view);
        Some(session)
    }

    pub fn led_by(&self) -> Option<&str> {
        self.lead.as_ref().map(|lead| lead.session.as_str())
    }

    pub fn ask(&self, request: &str) -> Option<&Ask> {
        self.asks.iter().find(|ask| ask.request_id == request)
    }

    pub fn change(&mut self, fields: &Value) {
        let Some(fields) = fields.as_object() else {
            return;
        };
        for (key, value) in fields {
            match key.as_str() {
                "agentId" => self.agent_id = read(value).unwrap_or_default(),
                "agentName" => self.agent_name = read(value).unwrap_or_default(),
                "cwd" => self.cwd = read(value).unwrap_or_default(),
                "title" => self.title = read(value).unwrap_or_default(),
                "updatedAt" => self.updated_at = read(value).unwrap_or_default(),
                "state" => self.state = read(value).unwrap_or_default(),
                "turnRunning" => self.turn_running = read(value).unwrap_or_default(),
                "background" => {
                    (self.background, self.timers) = background_and_timers(value);
                }
                "returning" => self.returning = read(value).unwrap_or_default(),
                "goesOnLater" => self.goes_on_later = read(value).unwrap_or_default(),
                "returnNotes" => self.held_by_quota = says_quota(value),
                "owner" => self.owner = read(value),
                "lead" => self.lead = read(value),
                "team" => self.team = read(value),
                "report" => self.report = read(value),
                "unread" => self.unread = read(value).unwrap_or_default(),
                "asks" => self.asks = each(value),
                _ => {}
            }
        }
    }
}
