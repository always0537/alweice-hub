//! Codex's rate limits as Hub's quota windows.

// Used by the quota reader and the live session added next; until then only tests call it.
#![cfg_attr(not(test), allow(dead_code))]

use serde_json::Value;

use crate::quota::QuotaWindow;

/// The windows Hub shows, by their length in minutes, in the order they are returned.
const WINDOWS: [(u64, &str); 2] = [(300, "5h"), (10080, "7d")];

/// The windows in the `result` of `account/rateLimits/read` or the `params` of
/// `account/rateLimits/updated` (the same shape). Only `rateLimits` is read: the `codex` limit,
/// the one the other per-limit entries repeat. A window is matched by its length, not by being
/// `primary` or `secondary`, which is not relied on to say its length; a window of another
/// length is left out, and of two with the same length the first (`primary`) is kept.
pub(super) fn windows(value: &Value) -> Vec<QuotaWindow> {
    let limits = value.get("rateLimits");
    let reported: Vec<&Value> = ["primary", "secondary"]
        .iter()
        .filter_map(|key| limits.and_then(|l| l.get(*key)))
        .collect();
    WINDOWS
        .iter()
        .filter_map(|(minutes, label)| {
            reported
                .iter()
                .find(|w| w.get("windowDurationMins").and_then(Value::as_u64) == Some(*minutes))
                .and_then(|w| window(w, label))
        })
        .collect()
}

/// One window; `None` when its `usedPercent` is not a number at least 0.
fn window(value: &Value, label: &str) -> Option<QuotaWindow> {
    let percent = value.get("usedPercent").and_then(Value::as_f64)?;
    if percent < 0.0 {
        return None;
    }
    Some(QuotaWindow {
        id: label.to_string(),
        label: label.to_string(),
        used_bp: (percent * 100.0).round() as u64,
        resets_at: value.get("resetsAt").and_then(Value::as_i64),
    })
}

#[cfg(test)]
mod tests;
