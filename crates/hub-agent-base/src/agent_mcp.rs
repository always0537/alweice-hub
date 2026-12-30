use std::time::Duration;

pub const SERVER_NAME: &str = "alweice-hub";

pub const TOOL_TIMEOUT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub const RENDER_HTML: &str = "render_html";

pub const LIST_AGENTS: &str = "list_agents";
pub const CREATE_WORKER: &str = "create_worker";
pub const STOP_WORKER: &str = "stop_worker";
pub const END_WORKER: &str = "end_worker";
pub const ANSWER_WORKER: &str = "answer_worker";
pub const ASK_USER: &str = "ask_user";
pub const TEAM_TOOLS: [&str; 6] = [
    LIST_AGENTS,
    CREATE_WORKER,
    STOP_WORKER,
    END_WORKER,
    ANSWER_WORKER,
    ASK_USER,
];

const SHOWN_PREFIX: &str = "Shown in the conversation as picture ";
const SHOWN_SUFFIX: &str = ".";
const ID_CHARS: usize = 32;

/// Agents' own records hold this sentence: changing it takes the pictures from older conversations.
pub fn picture_shown(id: &str) -> String {
    format!("{SHOWN_PREFIX}{id}{SHOWN_SUFFIX}")
}

pub fn parse_picture_shown(text: &str) -> Option<&str> {
    let id = text
        .strip_prefix(SHOWN_PREFIX)?
        .strip_suffix(SHOWN_SUFFIX)?;
    let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    (id.len() == ID_CHARS && id.chars().all(hex)).then_some(id)
}

#[cfg(test)]
mod tests;
