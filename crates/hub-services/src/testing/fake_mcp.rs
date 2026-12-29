//! The MCP endpoint of [`FakeService`](super::FakeService).

use hub_base::random_secret;
use serde_json::{Value, json};

use super::fake_service::{Out, Seen, State, Step};

/// What the tools and their answers look like to an agent.
pub(super) struct Mcp {
    pub(super) tools: Vec<Value>,
    pub(super) page_size: usize,
    /// Answers come in event streams.
    pub(super) sse: bool,
    pub(super) account: String,
    pub(super) site: String,
    sessions: Vec<String>,
}

const SITES: &str = "getAccessibleAtlassianResources";
const ACCOUNT: &str = "getJiraCurrentUser";
const CLOUD_ID: &str = "11111111-2222-3333-4444-555555555555";

/// One call of a tool, by an agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    pub args: Value,
    /// The access token it came with.
    pub token: String,
}

/// A tool as `tools/list` has it.
pub fn tool(name: &str) -> Value {
    json!({
        "name": name,
        "description": format!("What {name} does."),
        "inputSchema": { "type": "object" },
    })
}

impl Default for Mcp {
    fn default() -> Mcp {
        Mcp {
            tools: [SITES, ACCOUNT, "getJiraIssue", "createJiraIssue"]
                .map(tool)
                .to_vec(),
            page_size: 100,
            sse: false,
            account: "Mei Lin".to_string(),
            site: "https://example.atlassian.net".to_string(),
            sessions: Vec::new(),
        }
    }
}

/// What a request with a token is for.
pub(super) fn step_of(message: &Value) -> Option<Step> {
    let tool = message["params"]["name"].as_str();
    match message["method"].as_str()? {
        "initialize" => Some(Step::Initialize),
        "notifications/initialized" => Some(Step::Initialized),
        "tools/list" => Some(Step::List),
        "tools/call" if matches!(tool, Some(SITES | ACCOUNT)) => Some(Step::Account),
        "tools/call" => Some(Step::Call),
        _ => None,
    }
}

pub(super) fn token_of(seen: &Seen) -> Option<&str> {
    seen.header("authorization")?.strip_prefix("Bearer ")
}

/// The JSON-RPC message that answers `seen`: `answer` is its result or its error.
pub(super) fn message(seen: &Seen, kind: &str, answer: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": seen.body["id"], kind: answer })
}

fn text(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

impl State {
    pub(super) fn mcp_answer(&mut self, step: Step, seen: &Seen) -> Out {
        if !token_of(seen).is_some_and(|token| self.is_valid(token)) {
            return Out::Challenge(None);
        }
        let mcp = &mut self.mcp;
        if step != Step::Initialize {
            let session = seen.header("mcp-session-id").unwrap_or_default();
            if !mcp.sessions.iter().any(|known| known == session) {
                return Out::Text(404, "");
            }
            if seen.header("mcp-protocol-version") != Some("2025-06-18") {
                return Out::Text(400, "");
            }
        }
        let params = &seen.body["params"];
        let result = match step {
            Step::Initialize => {
                let session = random_secret();
                mcp.sessions.push(session.clone());
                let result = json!({
                    "protocolVersion": params["protocolVersion"],
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "fake", "version": "1" },
                });
                return Out::Session(session, message(seen, "result", result));
            }
            Step::Initialized => return Out::Text(202, ""),
            Step::List => {
                let from = params["cursor"]
                    .as_str()
                    .map_or(0, |at| at.parse().unwrap());
                let to = mcp.tools.len().min(from + mcp.page_size);
                let mut page = json!({ "tools": mcp.tools[from..to] });
                if to < mcp.tools.len() {
                    page["nextCursor"] = json!(to.to_string());
                }
                page
            }
            Step::Account if params["name"] == SITES => {
                let products = [json!({ "id": "jira", "access": "read-write" })];
                let site = json!({ "cloudId": CLOUD_ID, "url": mcp.site, "products": products });
                text(&json!({ "data": { "resources": [site] } }).to_string())
            }
            Step::Account if params["arguments"]["cloudId"] == CLOUD_ID => {
                let user = json!({
                    "accountId": "1",
                    "accountType": "atlassian",
                    "displayName": mcp.account,
                    "emailAddress": "me@example.com",
                    "active": true,
                });
                text(&json!({ "data": user }).to_string())
            }
            Step::Account => text("{\"error\":true}"),
            _ => text("done"),
        };
        Out::Message(message(seen, "result", result))
    }
}
