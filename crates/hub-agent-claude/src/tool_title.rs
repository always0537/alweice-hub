use serde_json::Value;

const MAX_VALUE_CHARS: usize = 80;

fn shown(value: &str) -> Option<String> {
    let line = value.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    let cut: String = line.chars().take(MAX_VALUE_CHARS).collect();
    (!cut.is_empty()).then_some(cut)
}

fn field(input: &Value, key: &str) -> Option<String> {
    input.get(key).and_then(Value::as_str).and_then(shown)
}

pub(super) fn first_string_field(
    input: &Value,
    show: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    input
        .as_object()
        .and_then(|map| map.values().find_map(|v| v.as_str().and_then(&show)))
}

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
