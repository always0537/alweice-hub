use std::sync::Arc;
use std::time::{Duration, Instant};

use hub_live::tool::ToolOutcome;
use hub_teams::live::LiveSessions;
use serde_json::{Value, json};

use super::*;
use crate::rig::{DAY, Rig, START, every_day_at_17};
use crate::schedule::{LastRun, Outcome, Problem};
use crate::tools::tests::fake::{Here, session};

const TOOL: &str = "report_schedule_run";

struct Reporting {
    rig: Rig,
    here: Arc<Here>,
    id: String,
}

fn open(id: &str, lead: Option<&str>) -> Value {
    let mut view = session(id, lead);
    view["state"] = json!("running");
    view
}

fn done() -> Value {
    json!({"result": "done", "summary": "Two reviews are answered."})
}

fn started() -> Outcome {
    Outcome::Started {
        at: START,
        late: true,
        session: "S".to_string(),
    }
}

impl Reporting {
    async fn start() -> Reporting {
        let rig = Rig::start().await;
        let id = rig.create(every_day_at_17()).await;
        rig.run(&id, "01A").await;
        let mut opened = open("S", None);
        opened["schedule"] = json!({"id": id, "name": "Daily work", "run": "01A"});
        opened["turnRunning"] = json!(true);
        let here = Arc::new(Here {
            sessions: vec![
                opened,
                open("W", Some("S")),
                session("V", Some("S")),
                open("X", None),
                open("Y", Some("X")),
            ],
            ..Here::default()
        });
        rig.teams.start(here.clone());
        let reporting = Reporting { rig, here, id };
        let is_read = |live: &LiveSessions| live.is_whole("local");
        reporting.until("the sessions are read", is_read).await;
        reporting
    }

    async fn until(&self, what: &str, holds: impl Fn(&LiveSessions) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !holds(self.rig.teams.live()) {
            assert!(Instant::now() < deadline, "never: {what}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    async fn finish(&self, run: &str, outcome: Outcome) {
        let schedules = &self.rig.schedules;
        schedules.finish(&self.id, run, outcome).await.unwrap();
    }

    async fn call(&self, by: &str, args: Value) -> Result<String, String> {
        let tools = self.rig.schedules.owner_tools();
        match tools.call(by, TOOL, &args).await {
            Some(ToolOutcome::Ok(text)) => Ok(text),
            Some(ToolOutcome::Err(why)) => Err(why),
            other => panic!("{other:?}"),
        }
    }

    async fn reports(&self, args: Value) {
        assert_eq!(self.call("S", args).await, Ok(NOTED.to_string()));
    }

    async fn last_run(&self) -> LastRun {
        let schedule = self.rig.schedules.get(&self.id).await.unwrap().unwrap();
        schedule.last_run().unwrap().clone()
    }

    fn change(&self, session: &str, fields: Value) {
        let bus = self.rig.bus();
        bus.publish("session.patch", Some(session), fields);
    }

    fn ended(&self) -> Vec<String> {
        self.here.ended.lock().unwrap().clone()
    }

    async fn still_waits_for_the_turn(&self) {
        self.change("S", json!({"title": "Still at it"}));
        let is_seen = |live: &LiveSessions| {
            let seen = live.get(&Place::new("local", "S")).unwrap();
            seen.session.title == "Still at it"
        };
        self.until("the change is seen", is_seen).await;
        assert_eq!(self.ended(), Vec::<String>::new());
    }

    async fn turn_ends_and_the_session_too(&self) {
        self.still_waits_for_the_turn().await;
        self.change("S", json!({"turnRunning": false}));
        let is_ended = |_: &LiveSessions| self.ended().len() == 2;
        self.until("the session is ended", is_ended).await;
        assert_eq!(self.ended(), ["W", "S"]);
    }
}

#[tokio::test]
async fn a_report_is_shown_as_the_last_run() {
    for (result, state) in [
        ("done", RunState::Done),
        ("nothing", RunState::Nothing),
        ("failed", RunState::Failed),
    ] {
        let mut reporting = Reporting::start().await;
        reporting.finish("01A", started()).await;
        reporting.rig.told().await;
        reporting.rig.clock.advance(DAY);
        let args = json!({"result": result, "summary": " Two reviews are answered.\n"});
        reporting.reports(args).await;
        let expected = LastRun {
            run: Some("01A".to_string()),
            at: START,
            late: true,
            state,
            why: Some("Two reviews are answered.".to_string()),
            session: Some("S".to_string()),
        };
        assert_eq!(reporting.last_run().await, expected);
        let told = reporting.rig.told().await;
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].0, "schedule.changed");
        assert_eq!(told[0].1["lastRun"]["state"], result);
        reporting.turn_ends_and_the_session_too().await;
    }
}

#[tokio::test]
async fn a_summary_is_masked_and_cut() {
    let reporting = Reporting::start().await;
    reporting.finish("01A", started()).await;
    let long = format!("For alice@example.com {}", "\u{8a71}".repeat(400));
    let args = json!({"result": "done", "summary": long});
    reporting.reports(args).await;
    let shown = reporting.last_run().await.why.unwrap();
    assert_eq!(shown.chars().count(), 300);
    assert!(shown.starts_with("For [email] \u{8a71}"), "{shown}");
}

#[tokio::test]
async fn a_report_that_is_faster_than_the_answer_of_the_start_stays() {
    for answer in [
        started(),
        Outcome::Failed {
            why: "box did not answer.".to_string(),
            problem: Problem::Offline,
        },
    ] {
        let reporting = Reporting::start().await;
        reporting.reports(done()).await;
        reporting.finish("01A", answer).await;
        let last = reporting.last_run().await;
        assert_eq!((last.state, last.at), (RunState::Done, START));
        assert_eq!(last.why.as_deref(), Some("Two reviews are answered."));
        assert_eq!(last.session.as_deref(), Some("S"));
    }
}

#[tokio::test]
async fn a_report_of_an_earlier_run_is_not_shown_but_ends_its_session() {
    let reporting = Reporting::start().await;
    reporting.finish("01A", started()).await;
    reporting.rig.run(&reporting.id, "01B").await;
    let newer = Outcome::Started {
        at: START + 60,
        late: false,
        session: "T".to_string(),
    };
    reporting.finish("01B", newer).await;
    let before = reporting.last_run().await;
    reporting.reports(done()).await;
    assert_eq!(reporting.last_run().await, before);
    reporting.turn_ends_and_the_session_too().await;
}

#[tokio::test]
async fn a_report_after_the_schedule_is_deleted_ends_the_session() {
    let reporting = Reporting::start().await;
    let schedules = &reporting.rig.schedules;
    assert!(schedules.delete(&reporting.id).await.unwrap());
    reporting.reports(done()).await;
    assert!(reporting.rig.view(&reporting.id).await.is_none());
    reporting.turn_ends_and_the_session_too().await;
}

#[tokio::test]
async fn a_wrong_report_says_why_and_ends_nothing() {
    let reporting = Reporting::start().await;
    reporting.finish("01A", started()).await;
    reporting.change("S", json!({"turnRunning": false}));
    let before = reporting.last_run().await;
    let bad_result = "\"result\" must be \"done\", \"nothing\" or \"failed\".";
    let bad_summary = "\"summary\" must say in one sentence what came of it.";
    let not_opened = "Only a session that a schedule opened can report.";
    for (by, args, why) in [
        ("S", json!({"summary": "x"}), bad_result),
        ("S", json!({"result": "ok", "summary": "x"}), bad_result),
        ("S", json!({"result": "done"}), bad_summary),
        (
            "S",
            json!({"result": "done", "summary": " \n"}),
            bad_summary,
        ),
        ("X", done(), not_opened),
        ("W", done(), not_opened),
    ] {
        let refused = reporting.call(by, args.clone()).await;
        assert_eq!(refused, Err(why.to_string()), "{by} {args}");
    }
    assert_eq!(reporting.last_run().await, before);
    reporting.still_waits_for_the_turn().await;
}
