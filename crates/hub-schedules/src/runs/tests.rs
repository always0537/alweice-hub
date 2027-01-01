use async_trait::async_trait;
use hub_base::clock::Clock;
use hub_base::store::open_partial;
use hub_teams::act::{self, ActError, NewRun, RunSchedule, RunTo};

use super::*;
use crate::rig::{DAY, HOUR, START, every_day_at_17, new};
use crate::schedule::{InFolder, Work};
use crate::testing::migrations;

mod fake;

use fake::{Hub, every_minute, in_session};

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

#[tokio::test]
async fn a_schedule_runs_once_when_its_time_comes_or_when_told_to() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_day_at_17())).await;
    hub.others_had_their_turn().await;
    assert!(hub.fake.world().started.is_empty());
    for (count, late_by, is_late) in [(1, 60, false), (2, 61, true)] {
        let at = START + HOUR + (count as i64 - 1) * DAY + late_by;
        hub.rig.clock.advance(at - hub.rig.clock.now());
        let run = hub.started(count).await;
        let last = hub.last_run_is(&id, RunState::Working).await;
        assert_eq!((last.at, last.late), (at, is_late));
        assert_eq!(last.run, Some(run.id.to_string()));
        assert_eq!(last.session, Some(format!("S-{}", run.id)));
        hub.now_is(&id, Some(Now::Working)).await;
        hub.fake.ends(&run, act::RunState::Done, None);
        hub.last_run_is(&id, RunState::Done).await;
        hub.now_is(&id, None).await;
    }
    hub.run_now(&id).await;
    let run = hub.started(3).await;
    hub.fake.ends(&run, act::RunState::Done, None);
    let last = hub.last_run_is(&id, RunState::Done).await;
    assert!(!last.late);
    hub.none_kept().await;
    hub.others_had_their_turn().await;
    assert_eq!(hub.fake.world().started.len(), 3);
}

#[tokio::test]
async fn a_run_is_handed_over_with_its_schedule_and_its_work() {
    let hub = Hub::start().await;
    let work = "Run the daily-work skill.";
    let folder = RunTo::New {
        agent_id: "A1".to_string(),
        cwd: "/srv".to_string(),
        model: None,
    };
    let session = RunTo::Session("01S".to_string());
    for (count, schedule, to) in [
        (1, new(every_day_at_17()), folder),
        (2, in_session("01S"), session),
    ] {
        let id = hub.create(schedule).await;
        hub.run_now(&id).await;
        let run = hub.started(count).await;
        let of = RunSchedule {
            id,
            name: "Daily work".to_string(),
            machine: "OFFICE-PC".to_string(),
        };
        let expected = NewRun {
            id: run.id,
            schedule: of,
            text: work.to_string(),
            to,
        };
        assert_eq!(run, expected);
    }
}

#[tokio::test]
async fn what_comes_during_a_run_runs_once_after_it() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_minute())).await;
    hub.rig.clock.advance(60);
    let first = hub.started(1).await;
    for _ in 0..3 {
        hub.rig.clock.advance(60);
        hub.others_had_their_turn().await;
        hub.now_is(&id, Some(Now::AfterLast)).await;
        assert_eq!(hub.fake.world().started.len(), 1);
    }
    hub.fake.ends(&first, act::RunState::Done, None);
    let second = hub.started(2).await;
    hub.now_is(&id, Some(Now::Working)).await;
    hub.fake.ends(&second, act::RunState::Done, None);
    hub.none_kept().await;
    hub.others_had_their_turn().await;
    assert_eq!(hub.fake.world().started.len(), 2);
}

#[tokio::test]
async fn an_agent_out_of_quota_runs_once_after_it_is_reset() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_minute())).await;
    hub.fake.world().out_of_quota.insert("A1".to_string());
    hub.rig.clock.advance(60);
    let not_run = hub.last_run_is(&id, RunState::NotRun).await;
    assert_eq!(not_run.why.as_deref(), Some("Quota"));
    assert_eq!((not_run.at, not_run.run), (START + 60, None));
    hub.now_is(&id, Some(Now::Quota)).await;
    hub.rig.clock.advance(61);
    hub.others_had_their_turn().await;
    assert!(hub.fake.world().started.is_empty());
    hub.fake.world().out_of_quota.clear();
    let run = hub.started(1).await;
    assert!(hub.last_run_is(&id, RunState::Working).await.late);
    hub.fake.ends(&run, act::RunState::Done, None);
    hub.last_run_is(&id, RunState::Done).await;
    hub.others_had_their_turn().await;
    assert_eq!(hub.fake.world().started.len(), 1);
}

#[tokio::test]
async fn nothing_starts_while_the_hub_is_to_be_updated() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_minute())).await;
    hub.fake.world().updating = true;
    hub.rig.clock.advance(60);
    hub.now_is(&id, Some(Now::Update)).await;
    assert!(hub.fake.world().started.is_empty());
    hub.fake.world().updating = false;
    hub.started(1).await;
    hub.now_is(&id, Some(Now::Working)).await;
}
