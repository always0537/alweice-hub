//! The MCP server the Hub gives the agents it starts, with its picture tool (ADR-24-7) and the tools
//! of a team: the server's name, the names of the tools, and the sentence the picture tool answers
//! with when it showed a picture.
//!
//! This is the only place outside `adapters/` where these names appear; the core, the agent
//! setup and the adapters all take them from here. The sentence is a contract (ADR-24-3): the
//! adapters find the picture of a tool card by reading it back from the agent's own record, so
//! changing it would leave the cards of older conversations without their pictures.

use std::time::Duration;

/// The name of the Hub's MCP server, as the agents know it.
pub const SERVER_NAME: &str = "alweice-hub";

/// How long an agent that takes a limit is told to wait for one call of the Hub's tools: the user
/// may be asked first, and may be away for days.
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The name of the tool that shows an HTML file as a picture in the conversation.
pub const RENDER_HTML: &str = "render_html";

pub const LIST_AGENTS: &str = "list_agents";
pub const CREATE_WORKER: &str = "create_worker";
pub const STOP_WORKER: &str = "stop_worker";
pub const END_WORKER: &str = "end_worker";
pub const ANSWER_WORKER: &str = "answer_worker";
pub const ASK_USER: &str = "ask_user";
/// The tools a session leads its team with; their cards are of a kind of their own.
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
/// How many characters a picture's id has (lowercase hexadecimal).
const ID_CHARS: usize = 32;

/// What [`RENDER_HTML`] answers when it showed the picture `id`:
/// `Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4e.`
pub fn picture_shown(id: &str) -> String {
    format!("{SHOWN_PREFIX}{id}{SHOWN_SUFFIX}")
}

/// The picture's id in a sentence made by [`picture_shown`]; `None` for any other text. The
/// text must be exactly the sentence (nothing before or after it, not even whitespace) and the
/// id exactly 32 lowercase hexadecimal characters, so what is read back can never be a path or
/// anything else.
pub fn parse_picture_shown(text: &str) -> Option<&str> {
    let id = text
        .strip_prefix(SHOWN_PREFIX)?
        .strip_suffix(SHOWN_SUFFIX)?;
    let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    (id.len() == ID_CHARS && id.chars().all(hex)).then_some(id)
}

#[cfg(test)]
mod tests;
