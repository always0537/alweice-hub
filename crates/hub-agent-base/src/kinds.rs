use crate::AgentKind;

#[derive(Clone)]
pub struct Kinds(&'static [&'static dyn AgentKind]);

impl Kinds {
    pub fn new(kinds: &'static [&'static dyn AgentKind]) -> Kinds {
        Kinds(kinds)
    }

    pub fn find(&self, kind: &str) -> Option<&'static dyn AgentKind> {
        self.iter().find(|k| k.kind() == kind)
    }

    pub fn iter(&self) -> impl Iterator<Item = &'static dyn AgentKind> {
        self.0.iter().copied()
    }
}
