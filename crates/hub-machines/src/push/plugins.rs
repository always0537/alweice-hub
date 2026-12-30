//! Another machine's Hub is not trusted: only the fields known here go on.

use serde_json::{Value, json};

use super::crypto::MAX_PAYLOAD;
use super::payload;

#[cfg(test)]
mod tests;

const NAME_CHARS: usize = 64;

const REASON_CHARS: usize = 200;

const DETAILS: usize = 5;

const TOO_MANY: usize = MAX_PAYLOAD / 20;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PluginNotice {
    id: String,
    event: &'static str,
    of: &'static str,
    items: Vec<Value>,
    more: usize,
}

impl PluginNotice {
    pub(crate) fn read(data: &Value) -> Option<PluginNotice> {
        let id = word(&data["id"])?;
        let (event, of, mut items) = match data["event"].as_str()? {
            "updated" => ("updated", "plugins", list(&data["plugins"], plugin)?),
            "failed" => ("failed", "problems", list(&data["problems"], problem)?),
            _ => return None,
        };
        let count = items.len();
        if count == 0 {
            return None;
        }
        items.truncate(TOO_MANY);
        if count > 1 {
            for item in items.iter_mut().filter_map(Value::as_object_mut) {
                item.remove("why");
            }
        }
        Some(PluginNotice {
            id,
            event,
            of,
            more: count - items.len(),
            items,
        })
    }

    pub(crate) fn push(mut self, machine: Option<(&str, &str)>) -> (Vec<u8>, String) {
        let topic = payload::topic(&format!("plugins-{}", self.id));
        loop {
            let body = self.body(machine);
            // Measured as it is sent: JSON can take six bytes for a character.
            if body.len() <= MAX_PAYLOAD || !self.shorten() {
                return (body, topic);
            }
        }
    }

    fn body(&self, machine: Option<(&str, &str)>) -> Vec<u8> {
        let mut body = json!({
            "v": 1,
            "kind": "plugins",
            "id": self.id,
            "event": self.event,
            "more": self.more,
        });
        body[self.of] = json!(self.items);
        if let Some((id, name)) = machine {
            body["machine"] = json!({ "id": id, "name": cut(name, NAME_CHARS) });
        }
        body.to_string().into_bytes()
    }

    fn shorten(&mut self) -> bool {
        if self.items.len() > 1 {
            self.items.pop();
            self.more += 1;
            return true;
        }
        let Some(item) = self.items.first_mut() else {
            return false;
        };
        for details in ["/why/failures", "/why/extras", "/off"] {
            if let Some(Value::Array(details)) = item.pointer_mut(details)
                && details.len() > 1
            {
                details.pop();
                return true;
            }
        }
        let len = |reason: &&str| {
            let reason = item.pointer(reason).and_then(Value::as_str);
            reason.map_or(0, str::len)
        };
        let reasons = ["/why/message", "/why/failures/0/message"];
        let longest = reasons.into_iter().max_by_key(len);
        match longest.and_then(|reason| item.pointer_mut(reason)) {
            Some(Value::String(reason)) => reason.pop().is_some(),
            _ => false,
        }
    }
}

fn plugin(plugin: &Value) -> Option<Value> {
    let version = match plugin.get("version")? {
        Value::Null => None,
        version => Some(name(version)?),
    };
    Some(json!({
        "name": name(&plugin["name"])?,
        "version": version,
        "off": details(&plugin["off"], name)?,
    }))
}

fn problem(problem: &Value) -> Option<Value> {
    let kind = problem["kind"].as_str()?;
    if !["update", "check"].contains(&kind) {
        return None;
    }
    let why = &problem["why"];
    let code = word(&why["code"])?;
    let mut said = json!({ "code": code, "message": reason(&why["message"])? });
    match code.as_str() {
        "CANT_INSTALL" if kind == "update" => {
            said["blocked"] = json!(name(&why["blocked"])?);
            said["extras"] = json!(details(&why["extras"], name)?);
        }
        "AGENTS_FAILED" if kind == "update" => {
            let failures = details(&why["failures"], failure)?;
            if failures.is_empty() {
                return None;
            }
            said["failures"] = json!(failures);
        }
        _ => {}
    }
    Some(json!({ "kind": kind, "name": name(&problem["name"])?, "why": said }))
}

fn failure(failure: &Value) -> Option<Value> {
    let (agent, message) = (name(&failure["agent"])?, reason(&failure["message"])?);
    Some(json!({ "agent": agent, "message": message }))
}

fn list<T>(items: &Value, read: fn(&Value) -> Option<T>) -> Option<Vec<T>> {
    items.as_array()?.iter().map(read).collect()
}

fn details<T>(items: &Value, read: fn(&Value) -> Option<T>) -> Option<Vec<T>> {
    let mut items = list(items, read)?;
    items.truncate(DETAILS);
    Some(items)
}

fn name(name: &Value) -> Option<String> {
    Some(cut(name.as_str()?, NAME_CHARS))
}

fn reason(reason: &Value) -> Option<String> {
    Some(cut(reason.as_str()?, REASON_CHARS))
}

fn word(word: &Value) -> Option<String> {
    let word = word.as_str()?;
    (word.chars().count() <= NAME_CHARS).then(|| word.to_string())
}

fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}
