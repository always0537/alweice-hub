use hub_agent_base::quota::{MAIN_GROUP, MODEL_WINDOW, Quota};
use serde::Serialize;

#[cfg(test)]
mod tests;

/// Below 100 %: the agents tell how much is used only after a request, and several may be under
/// way.
pub(crate) const STOP_AT_BP: u64 = 9_500;

/// Two readings of one reset may differ by a second or so.
const SAME_RESET_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Pause {
    pub until: i64,
    pub spending: bool,
}

/// An account without extra usage stops by itself, at no cost. When a window that limits one
/// model is full, work with another model goes on.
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
