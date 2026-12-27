//! Codex's rate limits as quota windows.

use std::path::Path;

use hub_agent_base::quota::QuotaWindow;
use serde_json::{Value, json};

use super::{extra, windows};

fn window(id: &str, used_bp: u64, resets_at: Option<i64>) -> QuotaWindow {
    QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp,
        resets_at,
    }
}

/// The `result` of `account/rateLimits/read` that Codex 0.149.1 sent.
fn rate_limits() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex/rate_limits.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn both_windows() {
    assert_eq!(
        windows(&rate_limits()),
        [
            window("5h", 0, Some(1797229688)),
            window("7d", 0, Some(1797816488))
        ]
    );
}

#[test]
fn only_seven_days() {
    let value = json!({"rateLimits": {
        "primary": {"usedPercent": 12.5, "windowDurationMins": 10080, "resetsAt": 1797800000},
        "secondary": null,
    }});
    assert_eq!(windows(&value), [window("7d", 1250, Some(1797800000))]);
}

#[test]
fn windows_follow_their_length() {
    let swapped = json!({"rateLimits": {
        "primary": {"usedPercent": 33.335, "windowDurationMins": 10080, "resetsAt": null},
        "secondary": {"usedPercent": 1, "windowDurationMins": 300, "resetsAt": 1797229688},
    }});
    assert_eq!(
        windows(&swapped),
        [
            window("5h", 100, Some(1797229688)),
            window("7d", 3334, None)
        ]
    );

    let hourly = json!({"rateLimits": {
        "primary": {"usedPercent": 5, "windowDurationMins": 60, "resetsAt": 1},
        "secondary": {"usedPercent": 7, "windowDurationMins": 10080, "resetsAt": 2},
    }});
    assert_eq!(windows(&hourly), [window("7d", 700, Some(2))]);

    // Not a number, or below 0: left out. The same length twice: the primary one.
    let odd = json!({"rateLimits": {
        "primary": {"usedPercent": "x", "windowDurationMins": 300, "resetsAt": 1},
        "secondary": {"usedPercent": -1, "windowDurationMins": 10080, "resetsAt": 2},
    }});
    assert_eq!(windows(&odd), []);
    let twice = json!({"rateLimits": {
        "primary": {"usedPercent": 10, "windowDurationMins": 300, "resetsAt": 1},
        "secondary": {"usedPercent": 20, "windowDurationMins": 300, "resetsAt": 2},
    }});
    assert_eq!(windows(&twice), [window("5h", 1000, Some(1))]);
}

#[test]
fn empty_and_updated_shapes() {
    assert_eq!(windows(&json!({})), []);
    assert_eq!(windows(&json!({"rateLimits": null})), []);
    // The params of `account/rateLimits/updated` that Codex 0.149.1 sent after a turn (its plan
    // type replaced).
    let updated = json!({"rateLimits": {"limitId": "codex", "limitName": null, "primary": {"usedPercent": 0, "windowDurationMins": 300, "resetsAt": 1797229688}, "secondary": {"usedPercent": 0, "windowDurationMins": 10080, "resetsAt": 1797816488}, "credits": {"hasCredits": false, "unlimited": false, "balance": null}, "individualLimit": null, "spendControlReached": null, "planType": "plus", "rateLimitReachedType": null}});
    assert_eq!(
        windows(&updated),
        [
            window("5h", 0, Some(1797229688)),
            window("7d", 0, Some(1797816488))
        ]
    );
}

#[test]
fn credits_are_extra_usage() {
    let with = |credits: Value| {
        let mut limits = rate_limits();
        limits["rateLimits"]["credits"] = credits;
        extra(&limits).map(|e| e.available)
    };
    assert_eq!(extra(&rate_limits()).map(|e| e.available), Some(false));
    assert_eq!(with(json!({"hasCredits": true})), Some(true));
    assert_eq!(
        with(json!({"hasCredits": false, "unlimited": true})),
        Some(true)
    );
    assert_eq!(with(Value::Null), None);
}
