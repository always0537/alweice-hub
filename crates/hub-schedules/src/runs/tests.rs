use hub_base::store::open_partial;

use super::*;
use crate::rig::START;
use crate::schedule::{InFolder, Work};
use crate::testing::migrations;

fn in_folder() -> Target {
    Target {
        machine: "local".to_string(),
        machine_name: "OFFICE-PC".to_string(),
        work: Work::Folder(InFolder {
            cwd: "/srv".to_string(),
            agent_id: "A1".to_string(),
            agent_name: "Work".to_string(),
            model: None,
        }),
    }
}

#[test]
fn a_run_is_read_as_it_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open_partial(dir.path(), &migrations()).unwrap();
    let begun = Run {
        id: "01R".to_string(),
        schedule: "01A".to_string(),
        config: Config {
            name: "Daily work".to_string(),
            task: "Say \"hi\".\nThen stop.".to_string(),
            target: in_folder(),
            script: Some(vec!["uv".to_string(), "run".to_string()]),
            script_minutes: 7,
        },
        stage: Stage::Script,
        output: None,
        session: None,
        due_at: START,
        by_hand: true,
        started_at: START + 61,
        given_up: false,
    };
    store::write(&conn, &begun).unwrap();
    assert_eq!(store::all(&conn).unwrap(), std::slice::from_ref(&begun));
    for stage in [Stage::Starting, Stage::Working, Stage::WaitingUser] {
        let later = Run {
            stage,
            output: Some("2 new reviews".to_string()),
            session: Some("01S".to_string()),
            given_up: true,
            ..begun.clone()
        };
        store::write(&conn, &later).unwrap();
        assert_eq!(store::all(&conn).unwrap(), [later]);
    }
    store::remove(&conn, "01R").unwrap();
    assert!(store::all(&conn).unwrap().is_empty());
}
