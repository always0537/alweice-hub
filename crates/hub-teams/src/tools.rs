//! An agent is known by the key of its launch, never by what it says.

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use hub_agent_base::agent_mcp::LIST_AGENTS;
use hub_live::tool::{AgentTool, ToolContext, ToolError, ToolOutcome, ToolPrep};
use hub_machines::messages::Messages;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

struct TeamTool {
    name: &'static str,
    description: &'static str,
    input_schema: Value,
    messages: Weak<Messages>,
}

pub(crate) fn given(is_on: bool, messages: &Weak<Messages>) -> Vec<Arc<dyn AgentTool>> {
    if !is_on {
        return Vec::new();
    }
    let tool = |name, description, input_schema| -> Arc<dyn AgentTool> {
        Arc::new(TeamTool {
            name,
            description,
            input_schema,
            messages: messages.clone(),
        })
    };
    vec![tool(
        LIST_AGENTS,
        "List the agents a worker can run on: every connected machine with its agents, by name and kind. \"default\": true marks the agent create_worker takes when you name none, \"usable\": false one that is not signed in, not installed, or held back by its quota.",
        json!({"type": "object", "properties": {}}),
    )]
}

#[async_trait]
impl AgentTool for TeamTool {
    fn name(&self) -> &'static str {
        self.name
    }

    fn description(&self) -> &'static str {
        self.description
    }

    fn input_schema(&self) -> Value {
        self.input_schema.clone()
    }

    fn auto_allow(&self) -> bool {
        true
    }

    fn prepare(&self, _ctx: &ToolContext) -> Result<ToolPrep, ToolError> {
        Ok(ToolPrep {
            extra_dirs: Vec::new(),
            guide: None,
        })
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> ToolOutcome {
        match self.messages.upgrade() {
            Some(messages) => messages.call(&ctx.session, self.name, args).await,
            None => ToolOutcome::Err("Alweice Hub is shutting down.".to_string()),
        }
    }
}
