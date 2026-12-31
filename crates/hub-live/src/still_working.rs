use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StillWorking {
    pub id: String,
    pub title: String,
    pub agent: String,
    pub needs_you: bool,
    pub turn: bool,
    pub background: usize,
}
