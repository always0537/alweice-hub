//! When an agent's work is held back so that it does not spend its account's extra usage
//! (PRD-58): a window of the plan is nearly full, or extra usage is being used already, and the
//! user did not say to go on.

use hub_agent_base::quota::{MAIN_GROUP, MODEL_WINDOW, Quota};
use serde::Serialize;

#[cfg(test)]
mod tests;

/// How full a window of the plan may get, in basis points. Below 100 %: the agents tell how much
/// is used only after a request, and several may be under way.
pub(crate) const STOP_AT_BP: u64 = 9_500;

/// Two readings of one reset may differ by a second or so.
const SAME_RESET_SECS: i64 = 60;

/// Why an agent's work is held back. JSON: `{"until":1796979600,"spending":false}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Pause {
    /// When the plan can be used again (unix seconds).
    pub until: i64,
    /// Extra usage was already being used.
    pub spending: bool,
}

/// Whether an agent with `quota` is held back at `now`; `allowed_until` is up to which reset the
/// user let it go on. Only an account that has extra usage is: any other stops by itself, at no
/// cost. A window that limits one model does not count, since work with another model goes on;
/// once such a model spends extra usage, that does.
pub(crate) fn pause_at(quota: &Quota, allowed_until: Option<i64>, now: i64) -> Option<Pause> {
    let extra = quota.extra.filter(|extra| extra.available)?;
    let spending = extra.spending_until.filter(|until| *until > now);
    let full = quota
        .groups
        .iter()
        .filter(|group| group.id == MAIN_GROUP)
        .flat_map(|group| &group.windows)
        .filter(|w| w.used_bp >= STOP_AT_BP && !w.id.starts_with(MODEL_WINDOW))
        .filter_map(|w| w.resets_at)
        .filter(|until| *until > now)
        .max();
    let until = full.max(spending)?;
    let allowed = allowed_until.is_some_and(|allowed| until <= allowed + SAME_RESET_SECS);
    (!allowed).then_some(Pause {
        until,
        spending: spending.is_some(),
    })
}
