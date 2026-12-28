//! Agents: the kinds Alweice Hub knows (one adapter each, in [`adapters`]), with everything of
//! [`hub_agent_base`] that other crates use.

pub mod adapters;

pub use hub_agent_base::{
    AgentEnv, AgentError, AgentKind, Candidate, ErrorClass, FoundCli, Kinds, MAX_NAME_CHARS,
    PromptFile, ScanResult, Status, agent_mcp, candidates, clean_name, cli_not_found_hint, dir_key,
    dir_missing_hint, dir_path, name_key, not_signed_in_hint, plugins, quota, registry,
    resolve_dir, scan, session, sign_in, status, status_with_cli, version_from_line,
};

#[cfg(test)]
#[path = "registry/tests.rs"]
mod registry_tests;
#[cfg(test)]
mod tests;
