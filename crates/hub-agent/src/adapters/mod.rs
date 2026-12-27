//! One adapter per kind of agent. The only place that knows kinds by name.

use hub_agent_base::AgentKind;

#[cfg(test)]
mod tests;

/// Every kind, in the order they are offered. A new kind is a crate and one line here.
pub static ALL: &[&dyn AgentKind] = &[
    &hub_agent_claude::Claude,
    &hub_agent_agy::Agy,
    &hub_agent_codex::Codex,
];

/// The kind with this id.
pub fn find(kind: &str) -> Option<&'static dyn AgentKind> {
    ALL.iter().copied().find(|k| k.kind() == kind)
}
