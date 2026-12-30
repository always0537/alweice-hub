use hub_agent_base::quota::{ExtraUsage, QuotaWindow};
use serde_json::Value;

const WINDOWS: [(u64, &str); 2] = [(300, "5h"), (10080, "7d")];

/// `rateLimits` is the `codex` limit, the one the other per-limit entries repeat.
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

pub(super) fn extra(value: &Value) -> Option<ExtraUsage> {
    let credits = value.get("rateLimits")?.get("credits")?.as_object()?;
    let flag = |name: &str| credits.get(name).and_then(Value::as_bool);
    Some(ExtraUsage {
        available: flag("hasCredits")? || flag("unlimited") == Some(true),
        spending_until: None,
    })
}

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
