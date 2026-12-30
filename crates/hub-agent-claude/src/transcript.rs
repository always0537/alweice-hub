//! A Claude session file turned into the items of a conversation. The record format has no
//! documentation; this follows the official Claude Agent SDK (Python), which reads the same
//! files. Where the Hub shows more or less than the SDK is said at [`transcript_items`] and
//! [`build_conversation_chain`]: the conversation before a compaction, `/compact` itself, and
//! what the user sent while a turn ran.

use std::collections::{HashMap, HashSet};

use hub_agent_base::session::{
    Folder, Item, SessionEvent, Trigger, ends_with_file, is_from_hub, may_hold_file, may_hold_mail,
    split_pictures,
};
use serde_json::Value;

use super::tool_details::{tool_call_event, tool_result_event};

/// Whether `c` is whitespace to Python's `str.strip()` and `\s`: Unicode `White_Space` plus the
/// four separators `\x1c`..`\x1f`, which Python counts and Rust does not.
pub(super) fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `s.strip()` as Python does it.
pub(super) fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// Python truthiness of an optional JSON value: missing, `null`, `false`, `0`, `""`, `[]` and
/// `{}` are false.
pub(super) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// A non-empty string field (the SDK's `if parent:` on a string).
fn non_empty_str<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// What the first group of `<command-name>(.*?)</command-name>` matches (`.` does not match
/// `\n`), searching like `re.search`.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _COMMAND_NAME_RE
pub(super) fn command_name(text: &str) -> Option<&str> {
    const OPEN: &str = "<command-name>";
    const CLOSE: &str = "</command-name>";
    let mut from = 0;
    while let Some(found) = text[from..].find(OPEN) {
        let start = from + found + OPEN.len();
        let rest = &text[start..];
        if let Some(close) = rest.find(CLOSE)
            && !rest[..close].contains('\n')
        {
            return Some(&rest[..close]);
        }
        from = from + found + 1;
    }
    None
}

/// What is between the first `<command-args>` and the first `</command-args>` after it (across
/// lines too), stripped as Python does it; `None` when there is none or it is blank.
///
/// The Hub's own rule (PRD-21): the SDK reads no command's arguments.
fn command_args(text: &str) -> Option<&str> {
    const OPEN: &str = "<command-args>";
    const CLOSE: &str = "</command-args>";
    let start = text.find(OPEN)? + OPEN.len();
    let rest = &text[start..];
    let args = py_strip(&rest[..rest.find(CLOSE)?]);
    (!args.is_empty()).then_some(args)
}

/// The user's bubble of a `/compact` record (a user entry whose text, `content` as a string or
/// its `text` blocks joined with `\n`, names the command `/compact`, compared like
/// [`is_skipped_user_text`] does): `/compact`, or `/compact <args>`. `None` for any other
/// entry.
///
/// The Hub's own rule (PRD-21): Claude Code writes the command the user ran as such a record;
/// the Hub shows its own `/compact` as the user's message, as it was sent.
fn compact_command_text(entry: &Value) -> Option<String> {
    if type_of(entry) != Some("user") {
        return None;
    }
    let text = match entry.get("message").and_then(|m| m.get("content"))? {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block_type(block) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    if command_name(&text.replace('\n', " ")) != Some("/compact") {
        return None;
    }
    Some(match command_args(&text) {
        Some(args) => format!("/compact {args}"),
        None => "/compact".to_string(),
    })
}

/// The trigger a `compact_boundary` names in `compactMetadata.trigger`: `Some(Manual)` for
/// `manual`, `Some(Auto)` for `auto` or a value not known, `None` when there is none.
fn boundary_trigger(entry: &Value) -> Option<Trigger> {
    match entry.get("compactMetadata")?.get("trigger")? {
        Value::Null => None,
        Value::String(t) if t == "manual" => Some(Trigger::Manual),
        _ => Some(Trigger::Auto),
    }
}

/// Adds a compaction that succeeded: `CompactStarted`, then `CompactEnded` ok, so the
/// [`Folder`] makes the item as it does live.
fn push_compaction(folder: &mut Folder, trigger: Trigger) {
    folder.push_event(&SessionEvent::CompactStarted { trigger });
    folder.push_event(&SessionEvent::CompactEnded { ok: true });
}

/// Whether `text` is one of the records Claude Code writes in the user's place, which are not
/// the user's words. `re.match` semantics: anchored at the start only; only the two IDE
/// alternatives are anchored at the end.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _SKIP_FIRST_PROMPT_PATTERN
pub(super) fn is_skipped_prompt(text: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "<local-command-stdout>",
        "<session-start-hook>",
        "<tick>",
        "<goal>",
    ];
    if PREFIXES.iter().any(|p| text.starts_with(p)) {
        return true;
    }
    // \[Request interrupted by user[^\]]*\]
    if let Some(rest) = text.strip_prefix("[Request interrupted by user")
        && rest.contains(']')
    {
        return true;
    }
    // \s*<tag>[\s\S]*</tag>\s*$
    let wrapped = |tag: &str| {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        let inner = text.trim_start_matches(is_py_space);
        let inner = inner.trim_end_matches(is_py_space);
        inner.len() >= open.len() + close.len()
            && inner.starts_with(&open)
            && inner.ends_with(&close)
    };
    wrapped("ide_opened_file") || wrapped("ide_selection")
}

/// Whether one user text block is left out of the conversation: blank, a slash or local
/// command (`<command-name>`), or a record matching [`is_skipped_prompt`]. Compared like
/// `_extract_first_prompt_from_head` does, with `\n` made a space and the ends stripped.
///
/// Difference from the SDK, on purpose: the SDK skips these only when it picks a session's
/// first prompt, and returns them as messages; they are not what the user said, so the Hub's
/// conversation leaves them out too.
fn is_skipped_user_text(text: &str) -> bool {
    let flat = text.replace('\n', " ");
    let flat = py_strip(&flat);
    flat.is_empty() || command_name(flat).is_some() || is_skipped_prompt(flat)
}

/// Record types that carry `uuid` and `parentUuid` links.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _TRANSCRIPT_ENTRY_TYPES
const TRANSCRIPT_ENTRY_TYPES: &[&str] = &["user", "assistant", "progress", "system", "attachment"];

/// The lines of a session file that are conversation records with a `uuid`; lines that are
/// blank, not JSON or not an object are skipped.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _parse_transcript_entries
/// (Python's `json.loads` also accepts `NaN` and `Infinity`, which `serde_json` refuses; Claude
/// Code writes JSON with JavaScript's `JSON.stringify`, which never writes them)
fn parse_transcript_entries(content: &str) -> Vec<Value> {
    content
        .split('\n')
        .map(py_strip)
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| {
            entry.is_object()
                && entry
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| TRANSCRIPT_ENTRY_TYPES.contains(&t))
                && entry.get("uuid").is_some_and(Value::is_string)
        })
        .collect()
}

fn uuid_of(entry: &Value) -> &str {
    entry["uuid"].as_str().unwrap_or_default()
}

fn type_of(entry: &Value) -> Option<&str> {
    entry.get("type").and_then(Value::as_str)
}

/// The entries by uuid as a Python dict holds them: the last entry with a uuid wins, in the
/// order each uuid was first seen.
struct ByUuid {
    order: Vec<String>,
    index: HashMap<String, usize>,
}

impl ByUuid {
    fn new(entries: &[Value]) -> ByUuid {
        let mut order = Vec::new();
        let mut index = HashMap::new();
        for (i, entry) in entries.iter().enumerate() {
            let uuid = uuid_of(entry).to_string();
            if index.insert(uuid.clone(), i).is_none() {
                order.push(uuid);
            }
        }
        ByUuid { order, index }
    }

    fn get(&self, uuid: &str) -> Option<usize> {
        self.index.get(uuid).copied()
    }

    /// The entries, one per uuid, in dict order (`by_uuid.values()`).
    fn values(&self) -> impl Iterator<Item = usize> + '_ {
        self.order.iter().map(|u| self.index[u])
    }
}

fn is_compact_boundary(entry: &Value) -> bool {
    type_of(entry) == Some("system")
        && entry.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
}

/// The entries of the conversation, oldest first: the latest leaf on the main chain, walked
/// back to the root through `parentUuid`, with the parallel tool calls and results the walk
/// missed put back. Returns indexes into `entries`.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _build_conversation_chain
///
/// Difference, on purpose: at a `compact_boundary` (which has no `parentUuid`) the walk goes on
/// through its `logicalParentUuid`, back into the conversation before the compaction. The SDK
/// stops there and keeps only the compaction summary; the Hub shows the whole conversation,
/// from the first prompt to the last (and leaves the summary out, see [`transcript_items`]).
///
/// Another one: the leaf is a `user` or `assistant` entry, and the messages the user sent
/// mid-turn that hang below it ([`mid_turn_text`]) are added after it. The SDK leaves out what
/// follows the leaf, and every such message with it; without this one the agent read and never
/// got to answer would be lost.
fn build_conversation_chain(entries: &[Value]) -> Vec<usize> {
    if entries.is_empty() {
        return Vec::new();
    }
    let by_uuid = ByUuid::new(entries);
    // The SDK's `entry_index` is also last-wins, which is what `by_uuid` holds.
    let position = |uuid: &str| by_uuid.get(uuid).map_or(-1, |i| i as i64);

    let parent_uuids: HashSet<&str> = entries
        .iter()
        .filter_map(|e| non_empty_str(e, "parentUuid"))
        .collect();

    let mut leaves: Vec<usize> = Vec::new();
    for (terminal, _) in entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !parent_uuids.contains(uuid_of(e)))
    {
        let mut cur = Some(terminal);
        let mut seen: HashSet<&str> = HashSet::new();
        while let Some(i) = cur {
            let entry = &entries[i];
            if !seen.insert(uuid_of(entry)) {
                break;
            }
            if matches!(type_of(entry), Some("user" | "assistant")) {
                leaves.push(i);
                break;
            }
            cur = non_empty_str(entry, "parentUuid").and_then(|p| by_uuid.get(p));
        }
    }
    if leaves.is_empty() {
        return Vec::new();
    }

    let main_leaves: Vec<usize> = leaves
        .iter()
        .copied()
        .filter(|&i| {
            let e = &entries[i];
            !truthy(e.get("isSidechain")) && !truthy(e.get("teamName")) && !truthy(e.get("isMeta"))
        })
        .collect();
    let pick_best = |candidates: &[usize]| {
        let mut best = candidates[0];
        let mut best_idx = position(uuid_of(&entries[best]));
        for &cur in &candidates[1..] {
            let cur_idx = position(uuid_of(&entries[cur]));
            if cur_idx > best_idx {
                best = cur;
                best_idx = cur_idx;
            }
        }
        best
    };
    let leaf = if main_leaves.is_empty() {
        pick_best(&leaves)
    } else {
        pick_best(&main_leaves)
    };

    let mut chain = Vec::new();
    let mut chain_seen: HashSet<String> = HashSet::new();
    let mut cur = Some(leaf);
    while let Some(i) = cur {
        let entry = &entries[i];
        if !chain_seen.insert(uuid_of(entry).to_string()) {
            break;
        }
        chain.push(i);
        let mut parent = non_empty_str(entry, "parentUuid");
        if parent.is_none() && is_compact_boundary(entry) {
            parent = non_empty_str(entry, "logicalParentUuid");
        }
        cur = parent.and_then(|p| by_uuid.get(p));
    }
    chain.reverse();
    let mut chain =
        recover_orphaned_parallel_tool_results(entries, &by_uuid, chain, &mut chain_seen);
    chain.extend(mid_turn_messages_below(entries, &by_uuid, leaf));
    chain
}

/// The user's mid-turn messages between `leaf` and the last entry of the file that descends from
/// it with no other `user` or `assistant` entry between, oldest first.
fn mid_turn_messages_below(entries: &[Value], by_uuid: &ByUuid, leaf: usize) -> Vec<usize> {
    for last in (0..entries.len()).rev() {
        let mut below = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut cur = Some(last);
        while let Some(i) = cur {
            let entry = &entries[i];
            if i == leaf {
                below.reverse();
                return below;
            }
            if matches!(type_of(entry), Some("user" | "assistant")) || !seen.insert(uuid_of(entry))
            {
                break;
            }
            if mid_turn_text(entry).is_some() {
                below.push(i);
            }
            cur = non_empty_str(entry, "parentUuid").and_then(|p| by_uuid.get(p));
        }
    }
    Vec::new()
}

/// The text of a message the user sent while a turn ran, which Claude Code writes as an
/// `attachment` entry of type `queued_command` where the agent read it. `None` for any other
/// entry, and for what else comes that way: a sub-agent's report (`isMeta`, its `origin` a
/// `peer`), a notice of background work (`commandMode` `task-notification`), and text that is
/// not the user's words ([`is_skipped_user_text`]).
///
/// The Hub's own rule (PRD-49): the SDK (0.2.205) shows no `attachment` entries. The fields are
/// those of Claude Code 2.1.356's files.
fn mid_turn_text(entry: &Value) -> Option<String> {
    let attachment = entry.get("attachment")?;
    let field = |key: &str| attachment.get(key).and_then(Value::as_str);
    let from_user = match attachment.get("origin") {
        None | Some(Value::Null) => true,
        Some(origin) => origin.get("kind").and_then(Value::as_str) == Some("human"),
    };
    if type_of(entry) != Some("attachment")
        || field("type") != Some("queued_command")
        || field("commandMode") != Some("prompt")
        || !from_user
        || truthy(attachment.get("isMeta"))
        || truthy(entry.get("isMeta"))
        || truthy(entry.get("isSidechain"))
        || truthy(entry.get("teamName"))
    {
        return None;
    }
    let texts: Vec<&str> = match attachment.get("prompt")? {
        Value::String(text) => vec![text],
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block_type(block) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect(),
        _ => return None,
    };
    let kept: Vec<&str> = texts
        .into_iter()
        .filter(|text| !is_skipped_user_text(text))
        .collect();
    (!kept.is_empty()).then(|| kept.join("\n"))
}

/// The API `message.id` of an assistant entry.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _assistant_message_id
fn assistant_message_id(entry: &Value) -> Option<&str> {
    if type_of(entry) != Some("assistant") {
        return None;
    }
    entry
        .get("message")
        .filter(|m| m.is_object())
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

fn content_blocks(entry: &Value) -> &[Value] {
    entry
        .get("message")
        .filter(|m| m.is_object())
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn block_type(block: &Value) -> Option<&str> {
    block.get("type").and_then(Value::as_str)
}

/// `id_field` of each `block_type` block of an entry.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _content_block_ids
fn content_block_ids<'a>(entry: &'a Value, kind: &str, id_field: &str) -> Vec<&'a str> {
    content_blocks(entry)
        .iter()
        .filter(|b| block_type(b) == Some(kind))
        .filter_map(|b| b.get(id_field).and_then(Value::as_str))
        .collect()
}

/// A user entry with a parent that carries a `tool_result`.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _is_tool_result_entry
fn is_tool_result_entry(entry: &Value) -> bool {
    type_of(entry) == Some("user")
        && non_empty_str(entry, "parentUuid").is_some()
        && content_blocks(entry)
            .iter()
            .any(|b| block_type(b) == Some("tool_result"))
}

/// Whether two entries were written by the same (sub)agent. A missing `agentId` and `null`
/// are the same, as `dict.get` sees them.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _same_writer
fn same_writer(a: &Value, b: &Value) -> bool {
    let agent = |e: &Value| e.get("agentId").filter(|v| !v.is_null()).cloned();
    truthy(a.get("isSidechain")) == truthy(b.get("isSidechain")) && agent(a) == agent(b)
}

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _timestamp_sort_key
fn timestamp_sort_key(entry: &Value) -> &str {
    entry
        .get("timestamp")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// Puts back the tool calls and results that a turn running its tools in parallel left off
/// the chain: Claude Code writes one assistant entry per content block, and each result's
/// parent is its own call, so the walk keeps only the branch the next turn continued from.
/// The missed entries of each response go right after its last entry on the chain.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py
/// _recover_orphaned_parallel_tool_results
fn recover_orphaned_parallel_tool_results(
    entries: &[Value],
    by_uuid: &ByUuid,
    chain: Vec<usize>,
    seen: &mut HashSet<String>,
) -> Vec<usize> {
    let chain_assistants: Vec<usize> = chain
        .iter()
        .copied()
        .filter(|&i| type_of(&entries[i]) == Some("assistant"))
        .collect();
    if chain_assistants.is_empty() {
        return chain;
    }

    let mut anchor_by_message_id: HashMap<&str, usize> = HashMap::new();
    for &i in &chain_assistants {
        if let Some(id) = assistant_message_id(&entries[i]) {
            anchor_by_message_id.insert(id, i);
        }
    }
    if anchor_by_message_id.is_empty() {
        return chain;
    }

    let mut siblings_by_message_id: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut call_owner: HashMap<&str, Option<usize>> = HashMap::new();
    let mut tool_result_entries: Vec<usize> = Vec::new();
    for i in by_uuid.values() {
        let entry = &entries[i];
        if let Some(message_id) = assistant_message_id(entry) {
            siblings_by_message_id
                .entry(message_id)
                .or_default()
                .push(i);
            for call_id in content_block_ids(entry, "tool_use", "id") {
                match call_owner.get(call_id) {
                    None => {
                        call_owner.insert(call_id, Some(i));
                    }
                    Some(owner) => {
                        let same_response = owner
                            .is_some_and(|o| assistant_message_id(&entries[o]) == Some(message_id));
                        call_owner.insert(call_id, same_response.then_some(i));
                    }
                }
            }
        } else if is_tool_result_entry(entry) {
            tool_result_entries.push(i);
        }
    }

    let mut results_by_assistant: HashMap<&str, Vec<usize>> = HashMap::new();
    for &r in &tool_result_entries {
        let result = &entries[r];
        let parent = non_empty_str(result, "parentUuid").unwrap_or_default();
        results_by_assistant.entry(parent).or_default().push(r);
        if let Some(source) = result
            .get("sourceToolAssistantUUID")
            .and_then(Value::as_str)
            && let Some(s) = by_uuid.get(source)
            && same_writer(result, &entries[s])
        {
            results_by_assistant.entry(source).or_default().push(r);
        }
        for call_id in content_block_ids(result, "tool_result", "tool_use_id") {
            if let Some(Some(owner)) = call_owner.get(call_id)
                && same_writer(result, &entries[*owner])
            {
                results_by_assistant
                    .entry(uuid_of(&entries[*owner]))
                    .or_default()
                    .push(r);
            }
        }
    }

    // Built on first use, from the chain as the walk left it.
    let mut answered_on_chain: Option<HashSet<&str>> = None;
    let file_position: HashMap<&str, usize> = by_uuid
        .order
        .iter()
        .enumerate()
        .map(|(i, u)| (u.as_str(), i))
        .collect();

    let mut processed: HashSet<&str> = HashSet::new();
    let mut inserts: HashMap<&str, Vec<usize>> = HashMap::new();
    for &assistant in &chain_assistants {
        let Some(message_id) = assistant_message_id(&entries[assistant]) else {
            continue;
        };
        if !processed.insert(message_id) {
            continue;
        }

        let group: Vec<usize> = siblings_by_message_id
            .get(message_id)
            .cloned()
            .unwrap_or_else(|| vec![assistant]);
        let member_uuids: HashSet<&str> = group.iter().map(|&m| uuid_of(&entries[m])).collect();
        let mut orphaned_siblings: Vec<usize> = group
            .iter()
            .copied()
            .filter(|&m| !seen.contains(uuid_of(&entries[m])))
            .collect();
        let mut orphaned_results: Vec<usize> = Vec::new();
        let mut strays: Vec<usize> = Vec::new();
        let mut collected: HashSet<&str> = HashSet::new();
        for &member in &group {
            let Some(results) = results_by_assistant.get(uuid_of(&entries[member])) else {
                continue;
            };
            for &r in results {
                let uuid = uuid_of(&entries[r]);
                if seen.contains(uuid) || !collected.insert(uuid) {
                    continue;
                }
                let parent = non_empty_str(&entries[r], "parentUuid").unwrap_or_default();
                if member_uuids.contains(parent) {
                    orphaned_results.push(r);
                } else {
                    strays.push(r);
                }
            }
        }

        if !strays.is_empty() {
            let on_chain = answered_on_chain.get_or_insert_with(|| {
                chain
                    .iter()
                    .flat_map(|&i| content_block_ids(&entries[i], "tool_result", "tool_use_id"))
                    .collect()
            });
            let mut answered: HashSet<&str> = on_chain.clone();
            for &r in &orphaned_results {
                answered.extend(content_block_ids(&entries[r], "tool_result", "tool_use_id"));
            }
            strays.sort_by_key(|&r| file_position[uuid_of(&entries[r])]);
            for r in strays {
                let call_ids = content_block_ids(&entries[r], "tool_result", "tool_use_id");
                let answers_open_call = call_ids.iter().any(|call_id| {
                    !answered.contains(call_id)
                        && matches!(call_owner.get(call_id), Some(Some(owner))
                            if member_uuids.contains(uuid_of(&entries[*owner])))
                });
                if !answers_open_call {
                    continue;
                }
                answered.extend(call_ids);
                orphaned_results.push(r);
            }
        }

        if orphaned_siblings.is_empty() && orphaned_results.is_empty() {
            continue;
        }
        // Stable sorts, like Python's `list.sort`.
        orphaned_siblings
            .sort_by(|&a, &b| timestamp_sort_key(&entries[a]).cmp(timestamp_sort_key(&entries[b])));
        orphaned_results
            .sort_by(|&a, &b| timestamp_sort_key(&entries[a]).cmp(timestamp_sort_key(&entries[b])));
        let mut recovered = orphaned_siblings;
        recovered.extend(orphaned_results);
        for &r in &recovered {
            seen.insert(uuid_of(&entries[r]).to_string());
        }
        inserts.insert(
            uuid_of(&entries[anchor_by_message_id[message_id]]),
            recovered,
        );
    }

    if inserts.is_empty() {
        return chain;
    }
    let mut result_chain = Vec::with_capacity(chain.len());
    for i in chain {
        result_chain.push(i);
        if let Some(recovered) = inserts.get(uuid_of(&entries[i])) {
            result_chain.extend(recovered);
        }
    }
    result_chain
}

/// Whether an entry is one of the conversation's messages.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _is_visible_message
fn is_visible_message(entry: &Value) -> bool {
    matches!(type_of(entry), Some("user" | "assistant"))
        && !truthy(entry.get("isMeta"))
        && !truthy(entry.get("isSidechain"))
        && !truthy(entry.get("teamName"))
}

/// Adds the items of one user entry: each `tool_result` sets the result of its tool card
/// (`is_error` true: failed), with its tool's name from `names` (the calls seen so far) and the
/// entry's structured result (`toolUseResult`) when it is the only `tool_result` (with more,
/// whose it is cannot be told: ADR-11-1); the text blocks that are the user's words are one
/// user item, joined with `\n` (but see [`push_user_texts`]). Images are shown only when the text names them ([`Folder`]);
/// other blocks are not shown.
fn push_user_entry(
    folder: &mut Folder,
    names: &HashMap<String, String>,
    sent: &[String],
    entry: &Value,
) {
    let content = entry.get("message").and_then(|m| m.get("content"));
    let mut texts: Vec<&str> = Vec::new();
    match content {
        Some(Value::String(text)) => match split_merged(text, entry, sent) {
            Some(messages) => return push_messages(folder, &messages),
            None => texts.push(text),
        },
        Some(Value::Array(blocks)) => {
            let results = blocks
                .iter()
                .filter(|block| block_type(block) == Some("tool_result"))
                .count();
            let structured = match results {
                1 => entry.get("toolUseResult"),
                _ => None,
            };
            for block in blocks {
                match block_type(block) {
                    Some("text") => {
                        if let Some(text) = block.get("text").and_then(Value::as_str) {
                            texts.push(text);
                        }
                    }
                    Some("tool_result") => {
                        let name = block
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .and_then(|id| names.get(id))
                            .map(String::as_str);
                        if let Some(result) = tool_result_event(block, name, structured) {
                            folder.push_event(&result);
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    let kept: Vec<&str> = texts
        .into_iter()
        .filter(|t| !is_skipped_user_text(t))
        .collect();
    push_user_texts(folder, &kept);
}

/// Adds the user's words of one entry. Claude Code writes the messages still unread when a turn
/// ends as one entry, a text block for each, all but the last with a `\n` added (only strings
/// become one string: [`split_merged`]). When one [`stands_alone`] they are the messages they were
/// again, as live. Without, they stay one item, joined with `\n`. The SDK knows neither; both are
/// the Hub's own.
fn push_user_texts(folder: &mut Folder, texts: &[&str]) {
    let messages: Vec<&str> = match texts {
        [text] => vec![text],
        _ => texts
            .iter()
            .map(|text| text.strip_suffix('\n').unwrap_or(text))
            .collect(),
    };
    if messages.iter().any(|text| stands_alone(text)) {
        push_messages(folder, &messages);
    } else if !texts.is_empty() {
        folder.push_user(&texts.join("\n"), true);
    }
}

/// Whether a message has files or pictures, is a mail or has notes before it. They are only known
/// by where it ends or starts, so it is not joined with another.
fn stands_alone(text: &str) -> bool {
    ends_with_file(text) || !split_pictures(text).1.is_empty() || is_from_hub(text)
}

/// Whether a message that [`stands_alone`] may be in a `text` of several: a cheap look before a
/// dear one. One with pictures never is, as it is sent in blocks.
fn may_stand_alone(text: &str) -> bool {
    may_hold_mail(text) || may_hold_file(text)
}

/// Adds messages the agent read together: the first starts the turn, the others were read in it.
fn push_messages(folder: &mut Folder, messages: &[&str]) {
    for (n, message) in messages.iter().enumerate() {
        if n == 0 {
            folder.push_user(message, true);
        } else {
            folder.push_mid_turn_user(message);
        }
    }
}

/// The messages of a `text` that holds a mail or names files and was several messages when they
/// were sent; `None` for any other text, and when they cannot be told apart for certain.
///
/// The Hub's own rule (PRD-57, PRD-70), for a record the SDK does not split either: Claude Code
/// 2.1.358 joins messages that are strings with `\n` into one string, with nothing in it to tell a
/// mail from what the user typed after it, or the line of a file at the end of a message from one
/// typed further up. The entry says how many it joined (`mergedSendUuids`: all but one), and `sent`
/// has the text of each ([`sent_texts`]).
fn split_merged<'a>(text: &str, entry: &Value, sent: &'a [String]) -> Option<Vec<&'a str>> {
    if !may_stand_alone(text) {
        return None;
    }
    let count = entry.get("mergedSendUuids")?.as_array()?.len() + 1;
    if count < 2 {
        return None;
    }
    let messages = (0..sent.len()).find_map(|first| {
        let mut rest = text;
        let mut messages = Vec::new();
        // Others may have been queued between them, read earlier or taken back.
        for message in &sent[first..] {
            let Some(after) = rest.strip_prefix(message.as_str()) else {
                continue;
            };
            if after.is_empty() {
                messages.push(message.as_str());
                return (messages.len() == count).then_some(messages);
            }
            if let Some(after) = after.strip_prefix('\n') {
                messages.push(message.as_str());
                rest = after;
            }
        }
        None
    })?;
    messages
        .iter()
        .any(|message| stands_alone(message))
        .then_some(messages)
}

/// The text of every message as it was handed to Claude Code, in order: the `enqueue` records.
fn sent_texts(content: &str) -> Vec<String> {
    content
        .lines()
        .filter(|line| line.contains("\"queue-operation\""))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| {
            type_of(record) == Some("queue-operation")
                && record.get("operation").and_then(Value::as_str) == Some("enqueue")
        })
        .filter_map(|record| non_empty_str(&record, "content").map(str::to_string))
        .collect()
}

/// Adds the items of one assistant entry: text joins the assistant item of the same
/// `message.id`; each `tool_use` is a tool card with no result yet. Thinking is not shown.
fn push_assistant_entry(folder: &mut Folder, names: &mut HashMap<String, String>, entry: &Value) {
    // Every assistant record Claude Code writes has `message.id`; without one, the entry's own
    // uuid keeps its text from joining another message's.
    let message_id = assistant_message_id(entry).unwrap_or_else(|| uuid_of(entry));
    let text = |delta: &str| SessionEvent::Text {
        message_id: message_id.to_string(),
        delta: delta.to_string(),
    };
    match entry.get("message").and_then(|m| m.get("content")) {
        Some(Value::String(delta)) => folder.push_event(&text(delta)),
        Some(Value::Array(blocks)) => {
            for block in blocks {
                match block_type(block) {
                    Some("text") => {
                        if let Some(delta) = block.get("text").and_then(Value::as_str) {
                            folder.push_event(&text(delta));
                        }
                    }
                    Some("tool_use") => {
                        let Some(id) = block.get("id").and_then(Value::as_str) else {
                            continue;
                        };
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        names.insert(id.to_string(), name.to_string());
                        let input = block.get("input").unwrap_or(&Value::Null);
                        folder.push_event(&tool_call_event(id, name, input));
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// The items of a session file's conversation: the chain the SDK picks
/// ([`build_conversation_chain`]), its visible messages ([`is_visible_message`]), each turned
/// into items through a [`Folder`].
///
/// Difference from the SDK, on purpose: compaction summaries (`isCompactSummary`) are left out.
/// The SDK keeps them because it drops what came before a compaction; the Hub shows that part
/// itself (see [`build_conversation_chain`]), so the summary would repeat it.
///
/// Also the Hub's own (PRD-21): a `/compact` record is a user item, `/compact` or
/// `/compact <args>` ([`compact_command_text`]; other commands stay left out), and each
/// `compact_boundary` a compaction item that succeeded (failed and cancelled ones write no
/// boundary). A manual compaction writes its boundary, the summary and the caveat before its
/// `/compact` record, so a boundary whose trigger is `manual` or missing waits: when the next
/// visible entry is a `/compact` record, the item follows its bubble, as manual; else it goes
/// where the boundary is, before that entry (or at the end), as its trigger says (missing:
/// automatic). An automatic one (`auto`, or a trigger not known) goes where its boundary is:
/// after the user's message and before the answer, as live.
///
/// And (PRD-49): what the user sent while a turn ran ([`mid_turn_text`]) is a user item with
/// `mid_turn`, where the agent read it.
pub(super) fn transcript_items(content: &str) -> Vec<Item> {
    let entries = parse_transcript_entries(content);
    let sent = if may_stand_alone(content) {
        sent_texts(content)
    } else {
        Vec::new()
    };
    let mut folder = Folder::new();
    // The tool of each call seen so far, by its id: a result is read by its tool (ADR-11-1).
    let mut names = HashMap::new();
    // A boundary waiting for its `/compact` record: the trigger it gets without one.
    let mut waiting: Option<Trigger> = None;
    for i in build_conversation_chain(&entries) {
        let entry = &entries[i];
        if is_compact_boundary(entry) {
            if let Some(trigger) = waiting.take() {
                push_compaction(&mut folder, trigger);
            }
            match boundary_trigger(entry) {
                Some(Trigger::Manual) => waiting = Some(Trigger::Manual),
                None => waiting = Some(Trigger::Auto),
                Some(Trigger::Auto) => push_compaction(&mut folder, Trigger::Auto),
            }
        }
        if let Some(text) = mid_turn_text(entry) {
            if let Some(trigger) = waiting.take() {
                push_compaction(&mut folder, trigger);
            }
            folder.push_mid_turn_user(&text);
            continue;
        }
        if !is_visible_message(entry) || truthy(entry.get("isCompactSummary")) {
            continue;
        }
        if let Some(text) = compact_command_text(entry) {
            folder.push_user(&text, true);
            if waiting.take().is_some() {
                push_compaction(&mut folder, Trigger::Manual);
            }
            continue;
        }
        if let Some(trigger) = waiting.take() {
            push_compaction(&mut folder, trigger);
        }
        match type_of(entry) {
            Some("user") => push_user_entry(&mut folder, &names, &sent, entry),
            Some("assistant") => push_assistant_entry(&mut folder, &mut names, entry),
            _ => {}
        }
    }
    if let Some(trigger) = waiting {
        push_compaction(&mut folder, trigger);
    }
    folder.items()
}
