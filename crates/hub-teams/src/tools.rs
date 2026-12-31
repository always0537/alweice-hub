use std::sync::{Arc, Weak};

use async_trait::async_trait;
use hub_agent_base::agent_mcp::{
    ANSWER_WORKER, ASK_USER, CREATE_WORKER, END_WORKER, LIST_AGENTS, STOP_WORKER,
};
use hub_live::tool::{AgentTool, ToolContext, ToolError, ToolOutcome, ToolPrep};
use hub_machines::messages::{Messages, NO_ANSWER};
use serde_json::{Value, json};

use crate::answers::MAY_BE_DECIDED;
use crate::open::MAY_BE_STARTING;

#[cfg(test)]
mod tests;

pub(crate) const MAY_BE_DONE: &str =
    "It is not known whether that was done. Check list_sessions before you try again.";

struct TeamTool {
    name: &'static str,
    description: &'static str,
    input_schema: Value,
    if_unanswered: &'static str,
    messages: Weak<Messages>,
}

pub(crate) fn given(is_on: bool, messages: &Weak<Messages>) -> Vec<Arc<dyn AgentTool>> {
    let mut given: Vec<Arc<dyn AgentTool>> = Vec::new();
    if is_on {
        for tool in all(messages) {
            given.push(Arc::new(tool));
        }
    }
    given
}

fn all(messages: &Weak<Messages>) -> [TeamTool; 6] {
    let of_one_worker = json!({
        "type": "object",
        "properties": {
            "worker": {"type": "string", "description": "The id of the worker, from create_worker or list_sessions"},
        },
        "required": ["worker"],
    });
    [
        TeamTool {
            name: LIST_AGENTS,
            description: "List the agents a worker can run on: every connected machine with its agents, by name and kind. \"default\": true marks the agent create_worker takes when you name none, \"usable\": false one that is not signed in, not installed, or held back by its quota.",
            input_schema: json!({"type": "object", "properties": {}}),
            if_unanswered: NO_ANSWER,
            messages: messages.clone(),
        },
        TeamTool {
            name: CREATE_WORKER,
            description: "Open a new Alweice Hub session as a worker of your team and give it a task. It works on its own, in its own conversation: put everything it needs to know into the task. Each time it stops, the Hub sends you a report with its last reply by itself, so do not wait for it or check on it. Give it more work with send_message, stop its turn with stop_worker, end it with end_worker. list_sessions marks your workers with \"worker\": true. When you are a worker yourself, the new one works for your lead, which also gets the reports.",
            input_schema: json!({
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
            if_unanswered: MAY_BE_STARTING,
            messages: messages.clone(),
        },
        TeamTool {
            name: STOP_WORKER,
            description: "Stop the turn one of your workers is running, for example when its work is no longer needed or goes the wrong way. The session stays open: give it more work with send_message. You get no report of a turn you stopped; if it had just finished by itself, its report comes as usual. Only a lead can do this, and only with its own workers.",
            input_schema: of_one_worker.clone(),
            if_unanswered: MAY_BE_DONE,
            messages: messages.clone(),
        },
        TeamTool {
            name: END_WORKER,
            description: "End the session of one of your workers when you need nothing more from it. Its conversation stays in the list, and send_message starts it again. You get no report of it. Only a lead can do this, and only with its own workers.",
            input_schema: of_one_worker,
            if_unanswered: MAY_BE_DONE,
            messages: messages.clone(),
        },
        TeamTool {
            name: ANSWER_WORKER,
            description: "Answer a request one of your workers waits for. The Hub sends you each request as a report with \"state\": \"asks\". For a permission or a plan, give \"decision\": with \"allow\" it happens this one time, with \"deny\" it does not, and the worker reads your reason and goes on. For a question, give \"answers\" with the options you pick; you cannot write an answer of your own, so if none fits, use \"decision\": \"deny\" and say in \"reason\" what you want instead. If the user has to decide, use ask_user. Only a lead can do this, and only with its own workers.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "worker": {"type": "string", "description": "The id of the worker, from the report"},
                    "request": {"type": "string", "description": "The requestId of the request, from the report"},
                    "decision": {"type": "string", "enum": ["allow", "deny"], "description": "Give this or \"answers\", not both"},
                    "answers": {
                        "type": "object",
                        "additionalProperties": {"type": "array", "items": {"type": "string"}},
                        "description": "For a question: the id of each question with the ids of the options you pick, like {\"0\":[\"1\"]}",
                    },
                    "reason": {"type": "string", "description": "With \"deny\": what the worker is told, at most 64 KB"},
                },
                "required": ["worker", "request"],
            }),
            if_unanswered: MAY_BE_DECIDED,
            messages: messages.clone(),
        },
        TeamTool {
            name: ASK_USER,
            description: "Hand a request one of your workers waits for to the user, when it is not yours to decide. The user is notified and sees the request with your note, and the answer goes straight to the worker; you are told the outcome. You can still answer it yourself with answer_worker: the first answer counts. Only a lead can do this, and only with its own workers.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "worker": {"type": "string", "description": "The id of the worker, from the report"},
                    "request": {"type": "string", "description": "The requestId of the request, from the report"},
                    "note": {"type": "string", "description": "What the user should know to decide, at most 64 KB"},
                },
                "required": ["worker", "request"],
            }),
            if_unanswered: MAY_BE_DECIDED,
            messages: messages.clone(),
        },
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
            Some(messages) => {
                let asked = messages.call(&ctx.session, self.name, args, self.if_unanswered);
                asked.await
            }
            None => ToolOutcome::Err("Alweice Hub is shutting down.".to_string()),
        }
    }
}
