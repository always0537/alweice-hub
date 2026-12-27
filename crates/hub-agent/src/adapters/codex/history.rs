//! A conversation's content so far, from the items Codex saved of it (`thread/items/list`,
//! ADR-50-1): the items a live session gets, with the same ids, made into the same cards.
//! Codex's own record of a conversation is never opened: its format is internal and changes.

use std::collections::HashSet;
use std::path::Path;

use hub_agent_base::adapters::jsonrpc::RpcClient;
use hub_agent_base::session::{DriverError, Folder, Item, SessionEvent, Trigger};
use serde_json::{Value, json};

use super::items::{tool_call, tool_result};
use super::server::call;

/// The `historyMode` of a conversation whose items Codex can list.
const PAGINATED: &str = "paginated";
/// How many items one `thread/items/list` asks for. Codex 0.180.0 gives at most 100, whatever
/// is asked.
const PAGE_SIZE: u64 = 100;

/// One entry of `thread/items/list`.
#[derive(Debug)]
struct Saved {
    turn_id: String,
    item_type: String,
    item: Value,
    /// When the item started, in unix milliseconds. Codex 0.149.1 did not save it.
    started_at: Option<i64>,
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn unexpected(what: &str) -> DriverError {
    DriverError::Protocol(format!("thread/items/list result has {what}"))
}

/// The content of `thread` (as `thread/read` or `thread/resume` gave it), its paths shown
/// relative to `cwd`: all of it or an error, never a part. `HistoryMissing` for a conversation
/// saved the old way, and for one whose items are gone. Keeps no timer: the caller bounds the
/// wait.
pub(super) async fn read(
    client: &mut RpcClient,
    thread: &Value,
    cwd: &Path,
) -> Result<Vec<Item>, DriverError> {
    let id = str_field(thread, "id")
        .ok_or_else(|| DriverError::Protocol("the thread has no id".to_string()))?;
    if str_field(thread, "historyMode") != Some(PAGINATED) {
        return Err(DriverError::HistoryMissing);
    }
    let saved = list(client, id).await?;
    // With its database gone Codex lists nothing and reports no error, but still knows the
    // conversation's first message. Shown as empty, the conversation would look erased.
    if saved.is_empty() && str_field(thread, "preview").is_some_and(|p| !p.is_empty()) {
        return Err(DriverError::HistoryMissing);
    }
    Ok(content(saved, cwd))
}

/// Every page of `thread/items/list`.
async fn list(client: &mut RpcClient, thread_id: &str) -> Result<Vec<Saved>, DriverError> {
    let mut saved = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut params = json!({"threadId": thread_id, "limit": PAGE_SIZE});
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let (page, next) = page(call(client, "thread/items/list", params).await?)?;
        saved.extend(page);
        if next.is_none() {
            return Ok(saved);
        }
        // It would ask for the same page for ever.
        if next == cursor {
            return Err(unexpected("the cursor it was asked with"));
        }
        cursor = next;
    }
}

/// The entries of one page, and the cursor of the next.
fn page(mut result: Value) -> Result<(Vec<Saved>, Option<String>), DriverError> {
    let Some(Value::Array(data)) = result.get_mut("data").map(Value::take) else {
        return Err(unexpected("no data list"));
    };
    let next = match result.get("nextCursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(next)) => Some(next.clone()),
        Some(_) => return Err(unexpected("a cursor that is not a string")),
    };
    let saved = data.into_iter().map(entry).collect::<Result<_, _>>()?;
    Ok((saved, next))
}

fn entry(mut entry: Value) -> Result<Saved, DriverError> {
    let turn_id = str_field(&entry, "turnId")
        .ok_or_else(|| unexpected("an entry without a turn id"))?
        .to_string();
    let started_at = entry.get("startedAtMs").and_then(Value::as_i64);
    let item = entry
        .get_mut("item")
        .map(Value::take)
        .ok_or_else(|| unexpected("an entry without an item"))?;
    let item_type = str_field(&item, "type")
        .ok_or_else(|| unexpected("an item without a type"))?
        .to_string();
    Ok(Saved {
        turn_id,
        item_type,
        item,
        started_at,
    })
}

/// Codex lists items in the order they ended; a live session shows them in the order they
/// started. An item without a time stays behind the one listed before it.
fn sort_by_start(saved: &mut [Saved]) {
    let mut last = None;
    for one in saved.iter_mut() {
        one.started_at = one.started_at.or(last);
        last = one.started_at;
    }
    saved.sort_by_key(|one| one.started_at);
}

/// The texts of a `userMessage`, one per line; empty when it holds only pictures.
fn user_text(item: &Value) -> String {
    let texts: Vec<&str> = item
        .get("content")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(|part| str_field(part, "type") == Some("text"))
        .filter_map(|part| str_field(part, "text"))
        .collect();
    texts.join("\n")
}

/// Entries in the order Codex lists them, as the items of a conversation.
fn content(mut saved: Vec<Saved>, cwd: &Path) -> Vec<Item> {
    sort_by_start(&mut saved);
    // A compaction is a turn of its own when the user asked for it (`/compact`); in a turn the
    // user started, Codex did it by itself.
    let prompted: HashSet<&str> = saved
        .iter()
        .filter(|one| one.item_type == "userMessage")
        .map(|one| one.turn_id.as_str())
        .collect();
    // The turns that have shown a message of the user's. One of only pictures is not shown and
    // does not count: the next would be `mid_turn` and join the turn before.
    let mut shown: HashSet<&str> = HashSet::new();
    let mut folder = Folder::new();
    for one in &saved {
        let (turn, item) = (one.turn_id.as_str(), &one.item);
        match one.item_type.as_str() {
            "userMessage" => {
                let text = user_text(item);
                if text.is_empty() {
                    continue;
                }
                if shown.insert(turn) {
                    folder.push_user(&text, true);
                } else {
                    folder.push_mid_turn_user(&text);
                }
            }
            "agentMessage" | "plan" => {
                let text = str_field(item, "text").unwrap_or_default();
                if !text.is_empty() {
                    folder.push_event(&SessionEvent::Text {
                        message_id: str_field(item, "id").unwrap_or_default().to_string(),
                        delta: text.to_string(),
                    });
                }
            }
            "contextCompaction" => {
                let trigger = if prompted.contains(turn) {
                    Trigger::Auto
                } else {
                    Trigger::Manual
                };
                folder.push_event(&SessionEvent::CompactStarted { trigger });
                folder.push_event(&SessionEvent::CompactEnded { ok: true });
            }
            // Everything else is a card or, like `reasoning`, nothing.
            _ => {
                for event in [tool_call(item, cwd), tool_result(item, cwd)]
                    .into_iter()
                    .flatten()
                {
                    folder.push_event(&event);
                }
            }
        }
    }
    folder.items()
}

#[cfg(test)]
mod tests;
