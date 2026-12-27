//! A Claude session's title, found like the SDK finds it: by searching the first and last
//! 64 KiB of the file (a little more when [`read_head`] needs it) for a few keys, without parsing
//! the whole file.

use std::io::{self, BufRead, Read};

use hub_agent_base::session::title_as_written;
use serde_json::Value;

use super::transcript::{command_name, is_py_space, is_skipped_prompt, py_strip};

/// How much of the start and of the end of a file is searched.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py LITE_READ_BUF_SIZE
pub(super) const LITE_READ_BUF_SIZE: usize = 65536;

/// The first and last 64 KiB of a file, each decoded lossily (a character cut in two at the
/// edge becomes U+FFFD); a file of 64 KiB or less is its own tail.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _read_session_lite (the slicing;
/// the caller already holds the bytes)
pub(super) fn head_and_tail(bytes: &[u8]) -> (String, String) {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(LITE_READ_BUF_SIZE)]).into_owned();
    let tail_offset = bytes.len().saturating_sub(LITE_READ_BUF_SIZE);
    let tail = if tail_offset == 0 {
        head.clone()
    } else {
        String::from_utf8_lossy(&bytes[tail_offset..]).into_owned()
    };
    (head, tail)
}

/// The start of a session file, as the SDK reads it (its first 64 KiB); when no `cwd` is in
/// that, the line it cuts is read to its end.
///
/// Difference from claude-agent-sdk 0.2.190 _internal/sessions.py _read_session_lite, on purpose:
/// a message that starts a conversation with pictures is one line of up to tens of MB, its text
/// and `cwd` at the end. The SDK finds neither there: it takes the title from the tail and the
/// folder from the project, but the Hub lists only a conversation whose own `cwd` it has read.
pub(super) fn read_head(mut file: impl BufRead) -> io::Result<String> {
    let mut head = Vec::new();
    (&mut file)
        .take(LITE_READ_BUF_SIZE as u64)
        .read_to_end(&mut head)?;
    let has_cwd = extract_json_string_field(&String::from_utf8_lossy(&head), "cwd").is_some();
    if !has_cwd && !head.ends_with(b"\n") {
        file.read_until(b'\n', &mut head)?;
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

/// A JSON string's raw text with its escapes undone; the raw text when that fails.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _unescape_json_string (an escaped
/// lone surrogate such as `\ud800`, which Python decodes and Rust strings cannot hold, keeps
/// the raw text)
fn unescape_json_string(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    match serde_json::from_str::<Value>(&format!("\"{raw}\"")) {
        Ok(Value::String(s)) => s,
        _ => raw.to_string(),
    }
}

/// Where the string value starting at byte `start` of `text` ends (its closing quote), skipping
/// escaped characters. The bytes compared are ASCII, which never occur inside a multi-byte
/// character, so byte steps are safe; Python's `i += 2` over code points lands on the same
/// quote.
fn string_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

fn patterns(key: &str) -> [String; 2] {
    [format!("\"{key}\":\""), format!("\"{key}\": \"")]
}

/// The value of the first `"key":"…"` (or `"key": "…"`) in `text`; each spelling is tried in
/// turn.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _extract_json_string_field
pub(super) fn extract_json_string_field(text: &str, key: &str) -> Option<String> {
    for pattern in patterns(key) {
        let Some(idx) = text.find(&pattern) else {
            continue;
        };
        let start = idx + pattern.len();
        if let Some(end) = string_end(text, start) {
            return Some(unescape_json_string(&text[start..end]));
        }
    }
    None
}

/// Like [`extract_json_string_field`], but the last value: every match of the first spelling,
/// then of the second, the last one found wins.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _extract_last_json_string_field
pub(super) fn extract_last_json_string_field(text: &str, key: &str) -> Option<String> {
    let mut last = None;
    for pattern in patterns(key) {
        let mut from = 0;
        while from <= text.len() {
            let Some(idx) = text[from..].find(&pattern) else {
                break;
            };
            let start = from + idx + pattern.len();
            match string_end(text, start) {
                Some(end) => {
                    last = Some(unescape_json_string(&text[start..end]));
                    from = end + 1;
                }
                None => break,
            }
        }
    }
    last
}

/// The first prompt the user typed, from the start of a session file: the first user row's
/// first text that is not a command or a record written in the user's place, on one line,
/// cut to 200 characters with `…`. A slash command's name when there is nothing else; empty
/// when there is not even that.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _extract_first_prompt_from_head
pub(super) fn extract_first_prompt_from_head(head: &str) -> String {
    let mut command_fallback = String::new();
    for line in head.split('\n') {
        if !line.contains("\"type\":\"user\"") && !line.contains("\"type\": \"user\"") {
            continue;
        }
        if line.contains("\"tool_result\"")
            || line.contains("\"isMeta\":true")
            || line.contains("\"isMeta\": true")
            || line.contains("\"isCompactSummary\":true")
            || line.contains("\"isCompactSummary\": true")
        {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let Some(message) = entry.get("message").filter(|m| m.is_object()) else {
            continue;
        };
        let texts: Vec<&str> = match message.get("content") {
            Some(Value::String(s)) => vec![s.as_str()],
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect(),
            _ => Vec::new(),
        };
        for raw in texts {
            let flat = raw.replace('\n', " ");
            let result = py_strip(&flat);
            if result.is_empty() {
                continue;
            }
            if let Some(name) = command_name(result) {
                if command_fallback.is_empty() {
                    command_fallback = name.to_string();
                }
                continue;
            }
            if is_skipped_prompt(result) {
                continue;
            }
            if result.chars().count() > 200 {
                let cut: String = result.chars().take(200).collect();
                return format!("{}\u{2026}", cut.trim_end_matches(is_py_space));
            }
            return result.to_string();
        }
    }
    command_fallback
}

/// A non-empty string, like Python's `or` sees it.
fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.is_empty())
}

/// The name the user gave a session (`/rename`, or a rename from outside: `customTitle`), from
/// the start (`head`) and the end (`tail`) of its file: the last one in the tail, else in
/// the head. `None` when there is none; an empty value counts as none. The first step of
/// [`agent_title_of`] and [`title_of`], so a title is the user's own exactly when this gives one.
pub(super) fn custom_title_of(head: &str, tail: &str) -> Option<String> {
    non_empty(extract_last_json_string_field(tail, "customTitle"))
        .or_else(|| non_empty(extract_last_json_string_field(head, "customTitle")))
}

/// The title the user or Claude gave a session, from the start (`head`) and the end
/// (`tail`) of its file: the user's `/rename` (`customTitle`), else Claude's own title
/// (`aiTitle`), each the last one in the tail, else in the head. `None` when there is neither;
/// an empty value counts as none. The first steps of [`title_of`], without its fallbacks.
pub(super) fn agent_title_of(head: &str, tail: &str) -> Option<String> {
    custom_title_of(head, tail)
        .or_else(|| non_empty(extract_last_json_string_field(tail, "aiTitle")))
        .or_else(|| non_empty(extract_last_json_string_field(head, "aiTitle")))
}

/// A session's title from the start (`head`) and the end (`tail`) of its file, in this
/// order: the user's `/rename` (`customTitle`), Claude's own title (`aiTitle`), each the last
/// one in the tail, else in the head; the first prompt (from the head); the last `lastPrompt`,
/// then the last `summary`, in the tail. `None` when there is none; an empty value counts as
/// none.
///
/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _parse_session_info_from_lite
/// (the title part: where it searches, the keys, how values are read)
///
/// Difference, on purpose: the SDK takes `lastPrompt` and `summary` before the first prompt;
/// here the first prompt comes before them, the same as Claude Code's own `/resume` list and
/// the Hub's decision on titles. And what comes of a prompt is without what the Hub
/// added to it ([`title_as_written`]); a mail cut before its own text gives an empty one, so
/// that the conversation is still listed.
pub(super) fn title_of(head: &str, tail: &str) -> Option<String> {
    agent_title_of(head, tail).or_else(|| {
        non_empty(Some(extract_first_prompt_from_head(head)))
            .or_else(|| non_empty(extract_last_json_string_field(tail, "lastPrompt")))
            .or_else(|| non_empty(extract_last_json_string_field(tail, "summary")))
            .map(|prompt| title_as_written(&prompt))
    })
}
