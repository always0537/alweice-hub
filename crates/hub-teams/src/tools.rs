use std::sync::{Arc, Weak};

use async_trait::async_trait;
use hub_agent_base::agent_mcp::{CREATE_WORKER, LIST_AGENTS};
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
    vec![
        tool(
            LIST_AGENTS,
            "List the agents a worker can run on: every connected machine with its agents, by name and kind. \"default\": true marks the agent create_worker takes when you name none, \"usable\": false one that is not signed in, not installed, or held back by its quota.",
            json!({"type": "object", "properties": {}}),
        ),
        tool(
            CREATE_WORKER,
            "Open a new Alweice Hub session as a worker of your team and give it a task. It works on its own, in its own conversation: put everything it needs to know into the task. Each time it stops, the Hub sends you a report with its last reply by itself, so do not wait for it or check on it. Give it more work with send_message, stop its turn with stop_worker, end it with end_worker. When you are a worker yourself, the new one works for your lead, which also gets the reports.",
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string", "description": "What the worker is to do, at most 64 KB"},
                    "agent": {"type": "string", "description": "The name of an agent from list_agents. Without it: the default agent of the machine"},
                    "machine": {"type": "string", "description": "The name of a machine from list_agents. Without it: the machine of this session"},
                    "folder": {"type": "string", "description": "The absolute path of the folder to work in. Without it: the folder of this session. Needed on another machine"},
                    "title": {"type": "string", "description": "A short name for the session"},
                    "model": {"type": "string", "description": "A model of that agent, by id or name. Without it: the one a new session gets"},
                },
                "required": ["task"],
            }),
        ),
    ]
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
