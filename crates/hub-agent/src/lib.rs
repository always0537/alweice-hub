//! Agents: the kinds Alweice Hub knows (one adapter each, in [`adapters`]), the agents registry
//! and the scan for agents, with everything of [`hub_agent_base`] that other crates use.

pub mod adapters;
pub mod registry;
mod scan;

pub use hub_agent_base::{
    AgentEnv, AgentError, AgentKind, ErrorClass, Kinds, MAX_NAME_CHARS, PromptFile, Status,
    agent_mcp, clean_name, cli_not_found_hint, dir_key, dir_missing_hint, dir_path, name_key,
    not_signed_in_hint, plugins, quota, resolve_dir, session, sign_in, status, status_with_cli,
};
pub use scan::{Candidate, FoundCli, ScanResult, candidates, scan, version_from_line};

#[cfg(test)]
mod tests;
