use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::NoticeKind;
use crate::self_update::UpdateResult;

fn body(kind: &str, session: Option<&str>, title: &str) -> Vec<u8> {
    json!({ "v": 1, "kind": kind, "session": session, "title": title })
        .to_string()
        .into_bytes()
}

pub(crate) fn test() -> Vec<u8> {
    body("test", None, "")
}

pub(crate) fn notice(kind: NoticeKind, session: &str, title: &str) -> Vec<u8> {
    body(kind.as_str(), Some(session), title)
}

pub(crate) fn remote_notice(
    kind: NoticeKind,
    session: &str,
    title: &str,
    machine: &str,
    name: &str,
) -> Vec<u8> {
    json!({
        "v": 1,
        "kind": kind.as_str(),
        "session": session,
        "title": title,
        "machine": { "id": machine, "name": name },
    })
    .to_string()
    .into_bytes()
}

pub fn transfer_notice(
    event: &str,
    id: &str,
    name: &str,
    to: Option<&str>,
    failed: Option<u64>,
    wait: Option<Value>,
) -> Vec<u8> {
    let mut body = json!({
        "v": 1,
        "kind": "transfer",
        "event": event,
        "id": id,
        "name": name,
        "to": to,
    });
    if let Some(failed) = failed {
        body["failed"] = json!(failed);
    }
    if let Some(wait) = wait {
        body["wait"] = wait;
    }
    body.to_string().into_bytes()
}

const VERSION_CHARS: usize = 64;
const MESSAGE_CHARS: usize = 200;

pub(crate) fn update_notice(
    machine: Option<(&str, &str)>,
    result: &UpdateResult,
) -> Option<Vec<u8>> {
    let cut = |text: &str, most| text.chars().take(most).collect::<String>();
    let machine = machine.map(|(id, name)| json!({ "id": id, "name": name }));
    let mut body = json!({ "v": 1, "kind": "hub-update", "machine": machine });
    match result {
        UpdateResult::Done { to, .. } => {
            body["status"] = json!("done");
            body["version"] = json!(cut(to, VERSION_CHARS));
        }
        UpdateResult::Failed { message, .. } => {
            body["status"] = json!("failed");
            body["message"] = json!(cut(message, MESSAGE_CHARS));
        }
        _ => return None,
    }
    Some(body.to_string().into_bytes())
}

/// RFC 8030 allows a `Topic` of at most 32 base64url characters.
pub fn topic(session: &str) -> String {
    URL_SAFE_NO_PAD.encode(&Sha256::digest(session.as_bytes())[..24])
}

pub fn transfer_topic(id: &str) -> String {
    topic(&format!("transfer-{id}"))
}

pub(crate) fn remote_topic(machine: &str, session: &str) -> String {
    topic(&format!("{machine}:{session}"))
}
