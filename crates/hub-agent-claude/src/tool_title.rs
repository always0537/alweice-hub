//! The title of a Claude tool card: a verb and what the tool acts on (`Run cargo test`,
//! `Read src/main.rs`). The Hub's own rule; the SDK has no tool card titles.

use serde_json::Value;

/// The most characters of one value a title takes.
const MAX_VALUE_CHARS: usize = 80;

/// A value as a title shows it: up to the first `\n` (without a trailing `\r`), at most 80
/// characters, no ellipsis. `None` when nothing is left.
fn shown(value: &str) -> Option<String> {
    let line = value.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    let cut: String = line.chars().take(MAX_VALUE_CHARS).collect();
    (!cut.is_empty()).then_some(cut)
}

/// The shown value of the string field `key` of `input`.
fn field(input: &Value, key: &str) -> Option<String> {
    input.get(key).and_then(Value::as_str).and_then(shown)
}

/// The first string field of `input` as `show` shows it: of the fields whose key comes first
/// in alphabetical order (serde_json's `Map` is sorted, `preserve_order` is not on), the first
/// that is a string `show` makes something of. `None` when there is none, or `input` is not an
/// object.
pub(super) fn first_string_field(
    input: &Value,
    show: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    input
        .as_object()
        .and_then(|map| map.values().find_map(|v| v.as_str().and_then(&show)))
}

/// The tool card title of a call to the tool `name` with `input`:
///
/// | Tool | Title |
/// | :--- | :--- |
/// | `Bash`, `PowerShell` | `Run <command>` |
/// | `Read`, `Write`, `Edit` | `<name> <file_path>` |
/// | `NotebookEdit` | `NotebookEdit <notebook_path>` |
/// | `Grep`, `Glob` | `Search <pattern>` |
/// | `WebFetch` | `Fetch <url>` |
/// | `WebSearch` | `Search web <query>` |
/// | `Task`, `Agent` | `<description>` |
/// | any other, or the field above is missing or empty | `<name> <first string field>` |
///
/// Every value is shown by [`shown`]. The first string field is the one whose key comes first
/// in alphabetical order (serde_json's `Map` is sorted, `preserve_order` is not on) and whose
/// shown value is not empty; with none, the title is the name alone.
pub(super) fn tool_title(name: &str, input: &Value) -> String {
    let known = match name {
        "Bash" | "PowerShell" => field(input, "command").map(|v| format!("Run {v}")),
        "Read" | "Write" | "Edit" => field(input, "file_path").map(|v| format!("{name} {v}")),
        "NotebookEdit" => field(input, "notebook_path").map(|v| format!("{name} {v}")),
        "Grep" | "Glob" => field(input, "pattern").map(|v| format!("Search {v}")),
        "WebFetch" => field(input, "url").map(|v| format!("Fetch {v}")),
        "WebSearch" => field(input, "query").map(|v| format!("Search web {v}")),
        "Task" | "Agent" => field(input, "description"),
        _ => None,
    };
    if let Some(title) = known {
        return title;
    }
    match first_string_field(input, shown) {
        Some(v) => format!("{name} {v}"),
        None => name.to_string(),
    }
}
