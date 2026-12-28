use crate::AgentKind;

/// The kinds of agent there are, in the order they are offered. This crate knows none of them:
/// what needs the list is given one, made from `hub_agent::adapters::ALL`.
#[derive(Clone)]
pub struct Kinds(&'static [&'static dyn AgentKind]);

impl Kinds {
    pub fn new(kinds: &'static [&'static dyn AgentKind]) -> Kinds {
        Kinds(kinds)
    }

    /// The kind with this id.
    pub fn find(&self, kind: &str) -> Option<&'static dyn AgentKind> {
        self.iter().find(|k| k.kind() == kind)
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static dyn AgentKind> {
        self.0.iter().copied()
    }
}
