use serde_json::Value;

use crate::pull::{Build, Merge, Reason};

pub(super) fn build_of(state: &Value) -> Option<Build> {
    match state.as_str()? {
        "SUCCESS" => Some(Build::Passed),
        "FAILURE" | "ERROR" => Some(Build::Failed),
        "PENDING" | "EXPECTED" => Some(Build::Running),
        _ => None,
    }
}

fn build_of_check(check: &Value) -> Option<Build> {
    let Some(status) = check["status"].as_str() else {
        return build_of(&check["state"]);
    };
    if status != "COMPLETED" {
        return Some(Build::Running);
    }
    match check["conclusion"].as_str()? {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => Some(Build::Passed),
        _ => Some(Build::Failed),
    }
}

fn why_checks_block(checks: &[Value]) -> impl Iterator<Item = Reason> {
    let required = checks.iter().filter(|check| check["isRequired"] == true);
    required.filter_map(|check| match build_of_check(check)? {
        Build::Failed => Some(Reason::BuildFailed),
        Build::Running => Some(Reason::BuildRunning),
        Build::Passed => None,
    })
}

pub(super) fn is_blocked(pull: &Value) -> bool {
    pull["mergeStateStatus"] == "BLOCKED"
}

pub(super) fn verdict(pull: &Value, checks: &[Value]) -> (Merge, Vec<Reason>) {
    let state = pull["mergeStateStatus"].as_str().unwrap_or("UNKNOWN");
    let mergeable = pull["mergeable"].as_str().unwrap_or("UNKNOWN");
    let permission = &pull["repository"]["viewerPermission"];
    let mut reasons = Vec::new();
    if pull["isDraft"] == true {
        reasons.push(Reason::Draft);
    }
    if matches!(permission.as_str(), Some("READ" | "TRIAGE")) {
        reasons.push(Reason::NoPermission);
    }
    if mergeable == "CONFLICTING" || state == "DIRTY" {
        reasons.push(Reason::Conflicts);
    }
    if state == "BEHIND" {
        reasons.push(Reason::Behind);
    }
    if is_blocked(pull) {
        match pull["reviewDecision"].as_str() {
            Some("CHANGES_REQUESTED") => reasons.push(Reason::ChangesRequested),
            Some("REVIEW_REQUIRED") => reasons.push(Reason::NeedsApproval),
            _ => {}
        }
        reasons.extend(why_checks_block(checks));
    }
    let merge = match (reasons.is_empty(), mergeable, state) {
        (false, _, _) => Merge::No,
        (true, "UNKNOWN", _) | (true, _, "UNKNOWN") => Merge::Checking,
        (true, _, "CLEAN" | "HAS_HOOKS" | "UNSTABLE") => Merge::Yes,
        (true, _, _) => {
            reasons.push(Reason::Other);
            Merge::No
        }
    };
    (merge, reasons)
}
