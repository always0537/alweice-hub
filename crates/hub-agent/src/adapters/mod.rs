use hub_agent_base::AgentKind;

#[cfg(test)]
mod tests;

pub static ALL: &[&dyn AgentKind] = &[
    &hub_agent_claude::Claude,
    &hub_agent_agy::Agy,
    &hub_agent_codex::Codex,
];

pub fn find(kind: &str) -> Option<&'static dyn AgentKind> {
    ALL.iter().copied().find(|k| k.kind() == kind)
}
