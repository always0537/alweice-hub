use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StillWorking {
    pub id: String,
    pub title: String,
    pub agent: String,
    pub needs_you: bool,
    pub turn: bool,
    pub background: usize,
}
