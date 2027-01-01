use serde_json::{Value, json};

use super::payload::{self, NAME_CHARS, cut};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScheduleNotice {
    schedule: String,
    name: String,
    waits_for: Option<String>,
}

impl ScheduleNotice {
    pub(crate) fn read(data: &Value) -> Option<ScheduleNotice> {
        Some(ScheduleNotice {
            schedule: data["schedule"].as_str()?.to_string(),
            name: cut(data["name"].as_str()?, NAME_CHARS),
            waits_for: data["waitsFor"].as_str().map(|name| cut(name, NAME_CHARS)),
        })
    }

    pub(crate) fn push(&self) -> (Vec<u8>, String) {
        let ScheduleNotice {
            schedule,
            name,
            waits_for,
        } = self;
        let mut body = json!({ "v": 1, "kind": "schedule", "schedule": schedule, "name": name });
        if let Some(machine) = waits_for {
            body["waitsFor"] = json!(machine);
        }
        let topic = payload::topic(&format!("schedule-{schedule}"));
        (body.to_string().into_bytes(), topic)
    }
}
