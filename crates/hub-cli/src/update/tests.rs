use super::*;

fn install_failed() -> UpdateResult {
    UpdateResult::Failed(Failed {
        step: Some("install".to_string()),
        message: "The new version's install step failed.".to_string(),
        log: None,
        kept: None,
        rollback_failed: false,
    })
}

#[test]
fn a_successful_install_is_done() {
    let running = Found::Running {
        pid: 1,
        started_at: 2,
    };
    assert_eq!(
        after_install(Some(0), &running, "0.0.1", "0.0.2"),
        Some(UpdateResult::Done {
            from: Some("0.0.1".to_string()),
            to: "0.0.2".to_string()
        })
    );
}

#[test]
fn a_failed_install_that_left_running_gets_a_failure() {
    let running = Found::Running {
        pid: 1,
        started_at: 2,
    };
    for code in [Some(1), Some(101), None] {
        assert_eq!(
            after_install(code, &running, "0.0.1", "0.0.2"),
            Some(install_failed()),
            "{code:?}"
        );
    }
    for found in [Found::Missing, Found::Unreadable] {
        assert_eq!(
            after_install(Some(1), &found, "0.0.1", "0.0.2"),
            Some(install_failed()),
            "{found:?}"
        );
    }
}

#[test]
fn a_failure_the_install_wrote_stays() {
    let written = Found::Ended(UpdateResult::Failed(Failed {
        step: Some("start".to_string()),
        message: "Update failed at start: x. Kept 0.0.1. Log: /l".to_string(),
        log: Some("/l".to_string()),
        kept: Some("0.0.1".to_string()),
        rollback_failed: false,
    }));
    assert_eq!(after_install(Some(1), &written, "0.0.1", "0.0.2"), None);
}
