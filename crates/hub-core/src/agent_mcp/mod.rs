//! The MCP endpoint the Hub gives the agents it starts: the one way in for every core ability an
//! agent may use (PRD-24 decision 25). The endpoint owns the protocol, the keys, the tool list
//! and the guide; each ability is an [`AgentTool`] (ADR-24-9).

mod tool;

pub use tool::{AgentTool, ToolContext, ToolError, ToolOutcome, ToolPrep};
