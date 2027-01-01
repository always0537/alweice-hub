use serde_json::{Value, json};

use super::payload::{self, NAME_CHARS, cut};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScheduleNotice {
    schedule: String,
    name: String,
}

impl ScheduleNotice {
    pub(crate) fn read(data: &Value) -> Option<ScheduleNotice> {
        Some(ScheduleNotice {
            schedule: data["schedule"].as_str()?.to_string(),
            name: cut(data["name"].as_str()?, NAME_CHARS),
        })
    }

    pub(crate) fn push(&self) -> (Vec<u8>, String) {
        let ScheduleNotice { schedule, name } = self;
        let body = json!({ "v": 1, "kind": "schedule", "schedule": schedule, "name": name });
        let topic = payload::topic(&format!("schedule-{schedule}"));
        (body.to_string().into_bytes(), topic)
    }
}
