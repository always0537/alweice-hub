use hub_base::store::open_partial;

use super::*;
use crate::schedule::{
    Again, CheckState, InFolder, LastCheck, LastRun, Problem, RunState, Runs, Waiting,
};
use crate::testing::migrations;

fn of_a_folder() -> Schedule {
    Schedule {
        id: "01A".to_string(),
        name: "Daily work".to_string(),
        task: "Run the daily-work skill.\nThen stop.".to_string(),
        when: When::Cron("0 7 * * *".to_string()),
        target: Target {
            machine: "m1".to_string(),
            machine_name: "BOX".to_string(),
            work: Work::Folder(InFolder {
                cwd: "F:\\work".to_string(),
                agent_id: "A1".to_string(),
                agent_name: "Claude".to_string(),
                model: Some("big".to_string()),
            }),
        },
        script: Some(vec!["uv".to_string(), "run \"it\"".to_string()]),
        script_minutes: 7,
        checked_until: 1_800_000_000,
        paused: Some(Paused {
            why: Some("The folder is gone.".to_string()),
        }),
        waiting: Some(Waiting {
            since: 1_800_000_001,
            by_user: true,
            again: Some(Again {
                run: "01R".to_string(),
                output: Some("2 new \"reviews\"".to_string()),
            }),
        }),
        last_check: Some(LastCheck {
            at: 1_800_000_002,
            state: CheckState::Failed,
            why: Some("exit 1".to_string()),
        }),
        runs: Runs {
            newest: Some("01R".to_string()),
            is_for_this_time: true,
            shown: Some(LastRun {
                run: Some("01Q".to_string()),
                at: 1_800_000_003,
                late: true,
                state: RunState::NotRun,
                why: Some("Quota".to_string()),
                session: Some("01S".to_string()),
            }),
        },
        last_problem: Some(Problem::ScriptFailed),
    }
}

fn of_a_session() -> Schedule {
    Schedule {
        id: "01B".to_string(),
        when: When::At("2027-01-02T18:00".to_string()),
        target: Target {
            machine: "local".to_string(),
            machine_name: "PC".to_string(),
            work: Work::Session("01S".to_string()),
        },
        script: None,
        paused: None,
        waiting: None,
        last_check: None,
        runs: Runs::default(),
        last_problem: None,
        ..of_a_folder()
    }
}

#[test]
fn every_field_is_read_as_it_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open_partial(dir.path(), &migrations()).unwrap();
    let (folder, session) = (of_a_folder(), of_a_session());
    write(&conn, &session).unwrap();
    write(&conn, &folder).unwrap();
    drop(conn);

    let conn = open_partial(dir.path(), &migrations()).unwrap();
    assert_eq!(all(&conn).unwrap(), [folder.clone(), session.clone()]);
    assert_eq!(one(&conn, "01A").unwrap(), Some(folder));

    let paused_by_the_user = Schedule {
        paused: Some(Paused { why: None }),
        ..session
    };
    write(&conn, &paused_by_the_user).unwrap();
    assert_eq!(one(&conn, "01B").unwrap(), Some(paused_by_the_user));

    remove(&conn, "01A").unwrap();
    assert_eq!(one(&conn, "01A").unwrap(), None);
    assert_eq!(all(&conn).unwrap().len(), 1);
}

#[test]
fn what_an_older_hub_left_waiting_still_waits() {
    let waiting: Waiting = serde_json::from_str(r#"{"since":7,"by_user":true}"#).unwrap();
    let expected = Waiting {
        since: 7,
        by_user: true,
        again: None,
    };
    assert_eq!(waiting, expected);
}
