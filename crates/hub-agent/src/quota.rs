//! The types of an account's quota, shared by every kind of agent (DESIGN-17).
//!
//! A share of a quota is always an integer in basis points: 1 bp = 0.01 %, 10000 = 100 %. An
//! integer keeps [`crate::session::SessionEvent`] `Eq` and leaves no floating-point error to
//! round the wrong way; a fraction is turned into basis points once, rounded to the nearest.

use serde::{Deserialize, Serialize};

/// One quota window of an account: how much of it is used, in basis points (1 bp = 0.01 %,
/// 10000 = 100 %, more than 10000 when over the limit), and when it resets (unix seconds,
/// `None` when unknown). JSON: `{"id":"5h","label":"5h","usedBp":1500,"resetsAt":1796979600}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub used_bp: u64,
    pub resets_at: Option<i64>,
}
