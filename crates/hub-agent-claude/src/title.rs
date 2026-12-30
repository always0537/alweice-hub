use std::io::{self, BufRead, Read};

use hub_agent_base::session::title_as_written;
use serde_json::Value;

use super::transcript::{command_name, is_py_space, is_skipped_prompt, py_strip};

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py LITE_READ_BUF_SIZE
pub(super) const LITE_READ_BUF_SIZE: usize = 65536;

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _read_session_lite (the slicing)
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

/// Difference from claude-agent-sdk 0.2.190 _internal/sessions.py _read_session_lite, on purpose:
/// when no `cwd` is in the first 64 KiB, the line cut there is read to its end. A message that
/// starts a conversation with pictures is one line of up to tens of MB, its text and `cwd` at the
/// end, and the Hub lists only a conversation whose own `cwd` it has read.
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

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _unescape_json_string (a lone
/// surrogate such as `\ud800`, which Rust strings cannot hold, keeps the raw text)
fn unescape_json_string(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    match serde_json::from_str::<Value>(&format!("\"{raw}\"")) {
        Ok(Value::String(s)) => s,
        _ => raw.to_string(),
    }
}

/// ASCII bytes never occur inside a multi-byte character, so byte steps are safe.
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

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.is_empty())
}

pub(super) fn custom_title_of(head: &str, tail: &str) -> Option<String> {
    non_empty(extract_last_json_string_field(tail, "customTitle"))
        .or_else(|| non_empty(extract_last_json_string_field(head, "customTitle")))
}

pub(super) fn agent_title_of(head: &str, tail: &str) -> Option<String> {
    custom_title_of(head, tail)
        .or_else(|| non_empty(extract_last_json_string_field(tail, "aiTitle")))
        .or_else(|| non_empty(extract_last_json_string_field(head, "aiTitle")))
}

/// ported from claude-agent-sdk 0.2.190 _internal/sessions.py _parse_session_info_from_lite (the
/// title part)
///
/// Differences, on purpose:
/// - The first prompt comes before `lastPrompt` and `summary`, as in Claude Code's own `/resume`
///   list; the SDK takes it after them.
/// - What comes of a prompt is without what the Hub added to it. A mail cut before its own text
///   gives an empty title, so that the conversation is still listed.
pub(super) fn title_of(head: &str, tail: &str) -> Option<String> {
    agent_title_of(head, tail).or_else(|| {
        non_empty(Some(extract_first_prompt_from_head(head)))
            .or_else(|| non_empty(extract_last_json_string_field(tail, "lastPrompt")))
            .or_else(|| non_empty(extract_last_json_string_field(tail, "summary")))
            .map(|prompt| title_as_written(&prompt))
    })
}
