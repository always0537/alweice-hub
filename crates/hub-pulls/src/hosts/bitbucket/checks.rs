use serde_json::Value;

use crate::pull::{Build, Merge, Person, PersonStatus, Pull, Reason};

pub(super) fn checks_in(data: &Value) -> Option<&Vec<Value>> {
    let named = || data.get("values").and_then(Value::as_array);
    let any = || data.as_object()?.values().find_map(Value::as_array);
    let checks = data.as_array().or_else(named).or_else(any)?;
    let is_check = |check: &Value| check["blocking"].is_boolean();
    (checks.is_empty() || checks.iter().any(is_check)).then_some(checks)
}

pub(super) struct Verdict {
    pub(super) merge: Merge,
    pub(super) reasons: Vec<Reason>,
    pub(super) said: Option<String>,
}

fn name_of(check: &Value) -> &str {
    let names = [
        &check["check"]["name"],
        &check["check"]["kind"],
        &check["type"],
    ];
    names
        .into_iter()
        .find_map(Value::as_str)
        .unwrap_or("Unknown check")
}

fn kind_of(check: &Value) -> &str {
    let kind = match check["type"].as_str() {
        Some("standard_merge_check") => &check["check"]["kind"],
        _ => &check["type"],
    };
    kind.as_str().unwrap_or_default()
}

impl Verdict {
    pub(super) fn unknown() -> Verdict {
        Verdict {
            merge: Merge::Checking,
            reasons: Vec::new(),
            said: None,
        }
    }

    pub(super) fn of_last(last: &Pull) -> Verdict {
        Verdict {
            merge: last.merge,
            reasons: last.reasons.clone(),
            said: last.said.clone(),
        }
    }

    pub(super) fn of(checks: &[Value], people: &[Person], build: Option<Build>) -> Verdict {
        let mut reasons = Vec::new();
        let mut others: Vec<&str> = Vec::new();
        let someone_wants_changes = people.iter().any(|p| p.status == PersonStatus::Changes);
        for check in checks.iter().filter(|check| check["blocking"] == true) {
            match kind_of(check) {
                "pullrequest_state_check" if check["state"] == "DRAFT" => {
                    reasons.push(Reason::Draft);
                }
                "current_user_permission_check" => reasons.push(Reason::NoPermission),
                "git_mergeability_check" => reasons.push(Reason::Conflicts),
                "minimum_approvals" => {
                    reasons.extend(someone_wants_changes.then_some(Reason::ChangesRequested));
                    reasons.push(Reason::NeedsApproval);
                }
                "no_changes_requested" => reasons.push(Reason::ChangesRequested),
                "failed_builds" | "minimum_successful_builds" => match build {
                    Some(Build::Failed) => reasons.push(Reason::BuildFailed),
                    Some(Build::Running) => reasons.push(Reason::BuildRunning),
                    Some(Build::Passed) | None => others.push("Needs a passing build"),
                },
                "in_progress_builds" => reasons.push(Reason::BuildRunning),
                "resolved_tasks" => reasons.push(Reason::OpenTasks),
                "maximum_commits_behind" => reasons.push(Reason::Behind),
                _ => others.push(name_of(check)),
            }
        }
        others.dedup();
        if !others.is_empty() {
            reasons.push(Reason::Other);
        }
        Verdict {
            merge: if reasons.is_empty() {
                Merge::Yes
            } else {
                Merge::No
            },
            reasons,
            said: (!others.is_empty()).then(|| others.join(", ")),
        }
    }

    pub(super) fn of_draft(mut self) -> Verdict {
        self.merge = Merge::No;
        self.reasons.push(Reason::Draft);
        self
    }
}
