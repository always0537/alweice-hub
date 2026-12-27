//! One adapter per kind of agent. The only place that knows kinds by name.

use crate::AgentKind;

mod agy;
mod claude;
mod codex;
mod jsonrpc;
mod plugins;
#[cfg_attr(not(test), expect(dead_code, unused_imports))]
mod project_files;
mod relative;
mod rfc3339;
mod sign_in;

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

/// Every kind, in the order they are offered. A new kind is one line here.
pub static ALL: &[&dyn AgentKind] = &[&claude::Claude, &agy::Agy, &codex::Codex];

/// The kind with this id.
pub fn find(kind: &str) -> Option<&'static dyn AgentKind> {
    ALL.iter().copied().find(|k| k.kind() == kind)
}
