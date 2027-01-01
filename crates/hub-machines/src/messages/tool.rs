//! An agent is known by the key of its launch, never by what it says.

use std::sync::Arc;

use hub_live::tool::{AgentTool, ToolContext, ToolError, ToolOutcome, ToolPrep};
use serde_json::{Value, json};

use super::{LIST_SESSIONS, Messages, NO_ANSWER, SEND_MESSAGE, UNKNOWN};

const NOTHING: ToolPrep = ToolPrep {
    extra_dirs: Vec::new(),
    guide: None,
};

pub struct ListSessions(pub Arc<Messages>);

pub struct SendMessage(pub Arc<Messages>);

#[async_trait::async_trait]
impl AgentTool for ListSessions {
    fn name(&self) -> &'static str {
        LIST_SESSIONS
    }

    fn description(&self) -> &'static str {
        "List the Alweice Hub sessions you can send a message to with send_message: id, title, agent, machine, folder and state. \"you\": true marks this session. An ended session is started again when you send it a message. The machine of an \"offline\" session is connected first when you send it a message."
    }

    fn input_schema(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }

    fn auto_allow(&self) -> bool {
        true
    }

    fn prepare(&self, _ctx: &ToolContext) -> Result<ToolPrep, ToolError> {
        Ok(NOTHING)
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> ToolOutcome {
        self.0
            .call(&ctx.session, LIST_SESSIONS, args, NO_ANSWER)
            .await
    }
}

#[async_trait::async_trait]
impl AgentTool for SendMessage {
    fn name(&self) -> &'static str {
        SEND_MESSAGE
    }

    fn description(&self) -> &'static str {
        "Send a message to another Alweice Hub session. \"session\" is an id from list_sessions, \"text\" is the message. The other agent sees who sent it and may answer with its own send_message. Success only means the message was handed to that agent, not that it has read or done anything."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "session": {"type": "string", "description": "The id of the session to send to"},
                "text": {"type": "string", "description": "The message, at most 64 KB"},
            },
            "required": ["session", "text"],
        })
    }

    fn auto_allow(&self) -> bool {
        true
    }

    fn prepare(&self, _ctx: &ToolContext) -> Result<ToolPrep, ToolError> {
        Ok(NOTHING)
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> ToolOutcome {
        self.0.call(&ctx.session, SEND_MESSAGE, args, UNKNOWN).await
    }
}
