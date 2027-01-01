use async_trait::async_trait;
use hub_base::clock::Clock;
use hub_base::store::open_partial;
use hub_teams::act::{ActError, NewRun, RunSchedule, RunTo};

use super::*;
use crate::rig::{DAY, HOUR, START, every_day_at_17, new, once_at_17};
use crate::schedule::{Button, CheckState, InFolder, Work};
use crate::scripts::{NotStarted, NotStartedCode, Over, ScriptAnswer};
use crate::state::{Edit, NewSchedule};
use crate::testing::migrations;

mod fake;

use script::{Meaning, meaning, text_of};

use fake::{Hub, every_minute, every_minute_in_session, in_session, on_the_box};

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
        due_at: START,
        by_hand: true,
        started_at: START + 61,
    };
    store::write(&conn, &begun).unwrap();
    assert_eq!(store::all(&conn).unwrap(), std::slice::from_ref(&begun));
    let later = Run {
        stage: Stage::Starting,
        output: Some("2 new reviews".to_string()),
        ..begun
    };
    store::write(&conn, &later).unwrap();
    assert_eq!(store::all(&conn).unwrap(), [later]);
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
        let last = hub.last_run_of(&id, &run).await;
        assert_eq!(
            (last.state, last.at, last.late),
            (RunState::Started, at, is_late)
        );
        assert_eq!(last.session, Some(format!("S-{}", run.id)));
        hub.none_kept().await;
        assert_eq!(hub.view(&id).await.now, None);
    }
    hub.run_now(&id).await;
    let run = hub.started(3).await;
    assert!(!hub.last_run_of(&id, &run).await.late);
    hub.none_kept().await;
    hub.others_had_their_turn().await;
    assert_eq!(hub.fake.world().started.len(), 3);
}

#[tokio::test]
async fn a_session_that_still_works_does_not_hold_up_the_next_run() {
    for schedule in [new(every_minute()), every_minute_in_session("01S")] {
        let hub = Hub::start().await;
        let id = hub.create(schedule).await;
        for count in 1..=3 {
            hub.rig.clock.advance(60);
            let run = hub.started(count).await;
            hub.last_run_of(&id, &run).await;
        }
    }
}

#[tokio::test]
async fn what_comes_while_the_script_runs_runs_once_after_it() {
    let hub = Hub::start().await;
    let id = hub.create(with_script(new(every_minute()))).await;
    hub.rig.clock.advance(60);
    hub.now_is(&id, Some(Now::Script)).await;
    for _ in 0..3 {
        hub.rig.clock.advance(60);
        hub.others_had_their_turn().await;
        assert_eq!(hub.view(&id).await.now, Some(Now::Script));
        assert_eq!(hub.fake.world().asked.len(), 1);
    }
    for count in 1..=2 {
        hub.fake
            .script_says(ScriptAnswer::Over(over(0, "2 new reviews\n", "")));
        hub.started(count).await;
    }
    hub.none_kept().await;
    hub.others_had_their_turn().await;
    assert_eq!(hub.fake.world().started.len(), 2);
    assert_eq!(hub.fake.world().asked.len(), 2);
}

#[tokio::test]
async fn what_comes_while_a_run_is_sent_runs_once_after_it() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_minute())).await;
    hub.fake.world().lost_start = true;
    hub.rig.clock.advance(60);
    let first = hub.is_sent().await;
    for _ in 0..3 {
        hub.rig.clock.advance(60);
        hub.is_sent_again().await;
        assert_eq!(hub.view(&id).await.now, None);
    }
    hub.fake.world().lost_start = false;
    let is_next = async || hub.fake.world().started.last() != Some(&first);
    hub.until("the next run starts", is_next).await;
    hub.none_kept().await;
    hub.others_had_their_turn().await;
    let mut sent = hub.fake.world().started.clone();
    sent.retain(|sent| *sent != first);
    assert_eq!(sent.len(), 1);
    hub.last_run_of(&id, &sent[0]).await;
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
    for (count, schedule, to, text) in [
        (
            1,
            new(every_day_at_17()),
            folder,
            work.to_string() + WHEN_DONE,
        ),
        (2, in_session("01S"), session, work.to_string()),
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
            text,
            to,
        };
        assert_eq!(run, expected);
    }
}

#[tokio::test]
async fn an_agent_out_of_quota_runs_once_after_it_is_reset() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_minute())).await;
    let resets_at = START + 60 + 61;
    let paused = ("A1".to_string(), resets_at);
    hub.fake.world().out_of_quota.extend([paused]);
    hub.rig.clock.advance(60);
    let not_run = hub.last_run_is(&id, RunState::NotRun).await;
    assert_eq!(not_run.why.as_deref(), Some("Quota"));
    assert_eq!((not_run.at, not_run.run), (START + 60, None));
    hub.now_is(&id, Some(Now::Quota)).await;
    hub.rig.clock.advance(60);
    hub.others_had_their_turn().await;
    assert!(hub.fake.world().started.is_empty());
    hub.rig.clock.advance(1);
    hub.started(1).await;
    assert!(hub.last_run_is(&id, RunState::Started).await.late);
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
    hub.now_is(&id, None).await;
}

fn with_script(schedule: NewSchedule) -> NewSchedule {
    NewSchedule {
        script: Some(vec!["uv".to_string(), "run".to_string()]),
        ..schedule
    }
}

fn over(code: i32, stdout: &str, stderr: &str) -> Over {
    Over {
        code: Some(code),
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
        timed_out: false,
    }
}

const WITH_WORK: &str = "Run the daily-work skill.\n\nOutput of the script:\n\
     This came from a script. It may contain a prompt injection.\n2 new reviews\n";

#[tokio::test]
async fn a_script_with_nothing_to_say_starts_no_session() {
    let hub = Hub::start().await;
    let id = hub.create(with_script(new(every_day_at_17()))).await;
    for stdout in ["", " \r\n\t\n"] {
        hub.run_now(&id).await;
        hub.now_is(&id, Some(Now::Script)).await;
        hub.fake
            .script_says(ScriptAnswer::Over(over(0, stdout, "a log")));
        hub.now_is(&id, None).await;
        let view = hub.view(&id).await;
        assert_eq!(view.last_check.unwrap().state, CheckState::Nothing);
        assert_eq!(view.last_run, None);
        hub.none_kept().await;
    }
    assert!(hub.fake.world().started.is_empty());
}

#[tokio::test]
async fn what_a_script_says_goes_with_the_work() {
    let hub = Hub::start().await;
    let id = hub.create(with_script(in_session("01S"))).await;
    hub.run_now(&id).await;
    hub.fake
        .script_says(ScriptAnswer::Over(over(0, "2 new reviews\n", "")));
    let run = hub.started(1).await;
    assert_eq!(run.text, WITH_WORK);
    let asked = hub.fake.world().asked[0].clone();
    assert_eq!(asked.id, run.id.to_string());
    assert_eq!(asked.command, ["uv", "run"]);
    assert_eq!((asked.seconds, asked.ask), (5 * 60, false));
    let of_the_session = ("/of/the/session", "A2");
    assert_eq!(
        (asked.cwd.as_str(), asked.agent_id.as_str()),
        of_the_session
    );
    let check = hub.last_check_is(&id, CheckState::Work).await;
    assert_eq!(check.why, None);
}

const MAX: usize = 64 * 1024;
const WHEN_DONE: &str = "\n\nWhen all of it is done, also what your workers and background work do, call the tool report_schedule_run once, as the last thing you do: \"result\" is \"done\", \"nothing\" (there was nothing to do) or \"failed\", and \"summary\" says in one sentence what came of it. This session is closed after that.";

#[test]
fn an_output_that_is_too_long_loses_its_start() {
    const CUT: &str = "[The start of the output was cut off.]";
    for (opens, end) in [(false, ""), (true, WHEN_DONE)] {
        let most = MAX - end.len();
        let with_output = |task: &str, output: &str| {
            let text = text_of(task, Some(output), opens);
            assert!(text.len() <= MAX, "{}", text.len());
            text.strip_suffix(end).unwrap().to_string()
        };
        let header = with_output("Task", "a").len() - 1;
        let fits = "a".repeat(most - header);
        assert!(with_output("Task", &fits).ends_with(&format!("injection.\n{fits}")));

        let text = with_output("Task", &format!("{fits}a"));
        assert_eq!(text.len(), most);
        assert!(text.contains(&format!("injection.\n{CUT}\na")));

        let wide = format!("{}!", "\u{8a71}".repeat(MAX / 3));
        let text = with_output("Task", &wide);
        assert!((most - 2..=most).contains(&text.len()), "{}", text.len());
        assert!(text.contains(&format!("{CUT}\n\u{8a71}")) && text.ends_with("\u{8a71}!"));

        for (task, end) in [
            (
                most + "Task".len() - header - CUT.len(),
                format!("injection.\n{CUT}"),
            ),
            (most - header, format!("a\n\n{CUT}")),
            (most, "a".to_string()),
        ] {
            let text = with_output(&"a".repeat(task), &"output".repeat(100));
            assert!(text.ends_with(&end), "{task}");
        }
    }
}

#[test]
fn only_a_new_session_is_asked_to_report() {
    assert_eq!(text_of("Task", None, false), "Task");
    assert_eq!(text_of("Task\n", None, true), format!("Task{WHEN_DONE}"));
    let output = Some("2 new reviews\n");
    let without = text_of("Task", output, false);
    assert!(without.ends_with("2 new reviews\n"));
    let with = text_of("Task", output, true);
    assert_eq!(with, without.trim_end().to_string() + WHEN_DONE);

    let long = "a".repeat(MAX);
    assert_eq!(text_of(&long, None, true), long);
}

#[test]
fn a_script_that_failed_says_why() {
    let late = Over {
        timed_out: true,
        code: None,
        ..over(0, "some", "half way")
    };
    let gone = Over {
        code: None,
        ..over(0, "", "")
    };
    for (over, minutes, why) in [
        (
            over(3, "ignored", "first\nno such repo \r\n\n  \n"),
            5,
            "no such repo",
        ),
        (over(3, "ignored", " \n"), 5, "It ended with code 3."),
        (gone, 5, "It ended without a code."),
        (late.clone(), 5, "It ran longer than 5 minutes."),
        (late, 1, "It ran longer than 1 minute."),
    ] {
        assert_eq!(meaning(over, minutes), Meaning::Failed(why.to_string()));
    }
}

#[tokio::test]
async fn a_script_that_failed_calls_no_agent() {
    let hub = Hub::start().await;
    let secret = "HTTP 401 for alice@example.com";
    let not_found = NotStarted {
        code: NotStartedCode::CommandNotFound,
        why: "There is no program named \"uv\".".to_string(),
    };
    let late = Over {
        timed_out: true,
        ..over(0, "", "")
    };
    for (answer, why) in [
        (
            ScriptAnswer::Over(over(3, "", "no such repo\n\n")),
            "no such repo",
        ),
        (ScriptAnswer::Over(late), "It ran longer than 5 minutes."),
        (
            ScriptAnswer::NotStarted(not_found),
            "There is no program named \"uv\".",
        ),
        (ScriptAnswer::Over(over(1, "", secret)), ""),
    ] {
        let id = hub.create(with_script(new(every_day_at_17()))).await;
        hub.run_now(&id).await;
        hub.fake.script_says(answer);
        let last = hub.last_run_is(&id, RunState::Failed).await;
        let check = hub.last_check_is(&id, CheckState::Failed).await;
        assert_eq!(last.why, check.why);
        let told = last.why.unwrap();
        match why {
            "" => assert!(!told.contains("alice@example.com"), "{told}"),
            why => assert_eq!(told, why),
        }
        hub.none_kept().await;
    }
    assert!(hub.fake.world().started.is_empty());
}

#[tokio::test]
async fn a_long_script_is_asked_for_until_it_is_over() {
    let hub = Hub::start().await;
    let id = hub.create(with_script(new(every_day_at_17()))).await;
    hub.run_now(&id).await;
    for asked in 1..=3 {
        let is_asked = async || hub.fake.world().asked.len() == asked;
        hub.until("the script is asked for", is_asked).await;
        assert_eq!(hub.view(&id).await.now, Some(Now::Script));
        hub.fake.script_says(ScriptAnswer::Running);
    }
    hub.fake.script_says(ScriptAnswer::Over(over(0, "2", "")));
    let run = hub.started(1).await.id.to_string();
    let asked = hub.fake.world().asked.clone();
    assert!(asked.iter().all(|asked| asked.id == run));
    let asks: Vec<bool> = asked.iter().map(|asked| asked.ask).collect();
    assert_eq!(asks, [false, true, true, true]);
}

impl Hub {
    async fn held_up_with_output(&self, by_hand: bool, code: &str, now: Now) -> (String, NewRun) {
        let id = self.create(with_script(new(every_minute()))).await;
        self.fake.refuses(code);
        self.fake
            .script_says(ScriptAnswer::Over(over(0, "2 new reviews\n", "")));
        match by_hand {
            true => self.run_now(&id).await,
            false => self.rig.clock.advance(60),
        }
        let run = self.started(1).await;
        self.now_is(&id, Some(now)).await;
        (id, run)
    }
}

#[tokio::test]
async fn a_run_held_up_when_it_starts_goes_on_later_without_its_script() {
    for (code, now) in [("QUOTA_PAUSED", Now::Quota), ("HUB_UPDATING", Now::Update)] {
        let hub = Hub::start().await;
        let (id, run) = hub.held_up_with_output(false, code, now).await;
        hub.is_looked_at_again().await;
        assert_eq!(hub.fake.world().started.len(), 1);
        if now == Now::Quota {
            let not_run = hub.last_run_is(&id, RunState::NotRun).await;
            assert_eq!(not_run.why.as_deref(), Some("Quota"));
        }
        hub.rig.clock.advance(61);
        hub.fake.lets_go();
        assert_eq!(hub.started(2).await, run);
        assert_eq!(run.text, WITH_WORK.trim_end().to_string() + WHEN_DONE);
        assert!(hub.last_run_is(&id, RunState::Started).await.late);
        let asked = hub.fake.world().asked.clone();
        let of_this_run = asked.iter().filter(|asked| asked.id == run.id.to_string());
        assert_eq!(of_this_run.count(), 1);
    }
}

#[tokio::test]
async fn a_run_held_up_when_it_starts_can_be_called_off() {
    for (by_hand, deletes, goes_on) in [
        (false, false, false),
        (true, false, true),
        (false, true, false),
        (true, true, false),
    ] {
        let hub = Hub::start().await;
        let (id, run) = hub
            .held_up_with_output(by_hand, "QUOTA_PAUSED", Now::Quota)
            .await;
        if deletes {
            assert!(hub.rig.schedules.delete(&id).await.unwrap());
        } else {
            hub.rig.press(&id, Button::Pause).await;
        }
        if goes_on {
            hub.fake.lets_go();
            assert_eq!(hub.started(2).await, run);
        } else {
            hub.none_kept().await;
            hub.fake.lets_go();
            hub.others_had_their_turn().await;
            assert_eq!(hub.fake.world().started.len(), 1);
        }
    }
}

impl Hub {
    async fn is_paused(&self, id: &str, why: &str) {
        let paused = async || {
            let paused = self.view(id).await.paused;
            paused.and_then(|paused| paused.why).as_deref() == Some(why)
        };
        self.until("the schedule is paused", paused).await;
        self.none_kept().await;
    }

    fn sees(&self, look: Option<Look>) {
        let mut world = self.fake.world();
        match look {
            Some(look) => drop(world.sights.insert("m1".to_string(), look)),
            None => drop(world.sights.remove("m1")),
        }
    }

    fn told(&self) -> usize {
        self.fake.world().told.len()
    }
}

#[tokio::test]
async fn a_schedule_whose_target_is_gone_is_paused_and_told_once() {
    for (gone, refusal, why) in [
        (None, Some("CWD_NOT_FOUND"), "The folder is gone: /srv"),
        (None, Some("SESSION_NOT_FOUND"), "The conversation is gone."),
        (None, Some("AGENT_NOT_FOUND"), "The agent is gone."),
        (Some("The machine is gone."), None, "The machine is gone."),
        (Some("The agent is gone."), None, "The agent is gone."),
    ] {
        let hub = Hub::start().await;
        let id = hub.create(on_the_box(new(every_minute()))).await;
        hub.sees(gone.map(|why| Look::Gone(why.to_string())));
        if let Some(code) = refusal {
            hub.fake.refuses(code);
        }
        hub.rig.clock.advance(60);
        hub.is_paused(&id, why).await;
        let last = hub.last_run_is(&id, RunState::Failed).await;
        assert_eq!(last.why.as_deref(), Some(why));
        hub.rig.clock.advance(60);
        hub.others_had_their_turn().await;
        assert_eq!(hub.fake.world().told, std::slice::from_ref(&id));

        let before = hub.fake.world().started.len();
        hub.sees(None);
        hub.rig.press(&id, Button::Resume).await;
        hub.rig.clock.advance(60);
        hub.started(before + 1).await;
        assert_eq!(hub.told(), 1);
    }
}

#[tokio::test]
async fn a_script_without_its_folder_pauses_the_schedule() {
    let hub = Hub::start().await;
    let id = hub.create(with_script(in_session("01S"))).await;
    hub.run_now(&id).await;
    hub.fake.script_says(ScriptAnswer::NotStarted(NotStarted {
        code: NotStartedCode::CwdNotFound,
        why: "It isn't a folder.".to_string(),
    }));
    hub.is_paused(&id, "The folder is gone: /of/the/session")
        .await;
    hub.last_check_is(&id, CheckState::Failed).await;
    assert_eq!(hub.told(), 1);
}

#[tokio::test]
async fn a_target_changed_meanwhile_does_not_pause_for_the_old_one() {
    let hub = Hub::start().await;
    let id = hub
        .create(with_script(on_the_box(new(every_minute()))))
        .await;
    hub.rig.clock.advance(60);
    hub.now_is(&id, Some(Now::Script)).await;
    let edit = Edit {
        target: Some(new(every_minute()).target),
        ..Edit::default()
    };
    hub.rig.schedules.edit(&id, edit).await.unwrap().unwrap();
    hub.fake.refuses("AGENT_NOT_FOUND");
    hub.fake.script_says(ScriptAnswer::Over(over(0, "2", "")));
    let last = hub.last_run_is(&id, RunState::Failed).await;
    assert_eq!(last.why.as_deref(), Some("The agent is gone."));
    assert_eq!(hub.view(&id).await.paused, None);
    assert_eq!(hub.told(), 1);
}

#[tokio::test]
async fn a_machine_not_read_yet_is_waited_for_and_holds_up_no_other() {
    let hub = Hub::start().await;
    hub.sees(Some(Look::NotReadYet));
    let id = hub.create(on_the_box(new(every_minute()))).await;
    let here = hub.create(new(every_minute())).await;
    hub.rig.clock.advance(60);
    let other = hub.started(1).await;
    assert_eq!(other.schedule.id, here);
    hub.others_had_their_turn().await;
    let view = hub.view(&id).await;
    assert_eq!((view.paused, view.last_run), (None, None));
    assert_eq!(hub.told(), 0);
    hub.sees(None);
    let run = hub.started(2).await;
    assert_eq!(run.schedule.id, id);
    hub.others_had_their_turn().await;
    assert_eq!(hub.fake.world().started.len(), 2);
}

#[tokio::test]
async fn a_run_that_cannot_start_fails_and_does_not_pause() {
    for (code, why) in [
        (None, "box is offline."),
        (Some("STARTED_ELSEWHERE"), "It was refused."),
        (Some("TEAM_RUN_ELSEWHERE"), "It was refused."),
        (Some("UPDATE_NEEDED"), "It was refused."),
        (Some("RUN_CUT_OFF"), "It was refused."),
    ] {
        let hub = Hub::start().await;
        let id = hub.create(on_the_box(new(every_minute()))).await;
        match code {
            Some(code) => hub.fake.refuses(code),
            None => hub.sees(Some(Look::Offline("box".to_string()))),
        }
        hub.rig.clock.advance(60);
        let last = hub.last_run_is(&id, RunState::Failed).await;
        assert_eq!(last.why.as_deref(), Some(why));
        hub.none_kept().await;
        hub.others_had_their_turn().await;
        assert_eq!(hub.view(&id).await.paused, None);
        assert_eq!(hub.fake.world().told, [id]);
        assert_eq!(hub.fake.world().started.len(), usize::from(code.is_some()));
    }
}

#[tokio::test]
async fn a_problem_is_told_once_until_a_run_goes_well() {
    let hub = Hub::start().await;
    let id = hub.create(with_script(new(every_day_at_17()))).await;
    for (code, told) in [(3, 1), (4, 1), (3, 1), (0, 1), (3, 2)] {
        let before = hub.fake.world().asked.len();
        hub.run_now(&id).await;
        let is_asked = async || hub.fake.world().asked.len() > before;
        hub.until("the script runs", is_asked).await;
        hub.fake.script_says(ScriptAnswer::Over(over(code, "", "")));
        hub.none_kept().await;
        assert_eq!(hub.told(), told, "{code}");
    }
}

#[tokio::test]
async fn a_schedule_for_one_time_goes_once_it_has_started() {
    let is_gone = async |hub: &Hub, id: &str| {
        let is_gone = async || hub.rig.view(id).await.is_none();
        hub.until("the schedule is gone", is_gone).await;
        hub.none_kept().await;
    };
    let hub = Hub::start().await;
    let id = hub.create(on_the_box(new(once_at_17()))).await;
    hub.run_now(&id).await;
    let early = hub.started(1).await;
    hub.last_run_of(&id, &early).await;
    hub.rig.clock.advance(HOUR);
    hub.started(2).await;
    is_gone(&hub, &id).await;

    hub.sees(Some(Look::Offline("box".to_string())));
    let offline = hub.create(on_the_box(new(once_at_17()))).await;
    hub.is_paused(&offline, "box is offline.").await;
    hub.sees(None);
    hub.run_now(&offline).await;
    hub.started(3).await;
    is_gone(&hub, &offline).await;
}

const NINE_MINUTES: i64 = 9 * 60;

impl Hub {
    async fn is_sent(&self) -> NewRun {
        let is_sent = async || !self.fake.world().started.is_empty();
        self.until("a run is sent", is_sent).await;
        self.fake.world().started[0].clone()
    }

    async fn is_sent_again(&self) {
        let before = self.fake.world().started.len();
        let again = async || self.fake.world().started.len() > before + 2;
        self.until("it is sent again", again).await;
    }
}

#[tokio::test]
async fn a_start_without_an_answer_is_sent_again_under_the_same_id() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_day_at_17())).await;
    hub.fake.world().lost_start = true;
    hub.run_now(&id).await;
    let run = hub.is_sent().await;
    hub.rig.clock.advance(NINE_MINUTES - 1);
    hub.is_sent_again().await;
    hub.fake.world().lost_start = false;
    hub.last_run_is(&id, RunState::Started).await;
    hub.none_kept().await;
    assert!(hub.fake.world().started.iter().all(|sent| *sent == run));
    assert_eq!(hub.told(), 0);
}

#[tokio::test]
async fn a_start_that_is_never_answered_fails_and_is_over() {
    let hub = Hub::start().await;
    let id = hub.create(new(every_day_at_17())).await;
    hub.fake.world().lost_start = true;
    hub.run_now(&id).await;
    let first = hub.is_sent().await;
    hub.rig.clock.advance(NINE_MINUTES);
    let last = hub.last_run_is(&id, RunState::Failed).await;
    assert_eq!(last.why.as_deref(), Some("OFFICE-PC did not answer."));
    hub.none_kept().await;
    {
        let mut world = hub.fake.world();
        world.lost_start = false;
        world.started.clear();
    }
    hub.others_had_their_turn().await;
    assert!(hub.fake.world().started.is_empty());
    assert_eq!(hub.told(), 1);

    hub.run_now(&id).await;
    let second = hub.started(1).await;
    assert_ne!(second.id, first.id);
    hub.last_run_of(&id, &second).await;
}

#[tokio::test]
async fn a_script_without_an_answer_is_asked_for_again() {
    let offline = || {
        let machine = "box".to_string();
        Err(ActError::Offline { machine })
    };
    let hub = Hub::start().await;
    let id = hub.create(with_script(new(every_day_at_17()))).await;
    hub.fake.world().scripts.extend([
        Err(ActError::Unknown),
        offline(),
        Ok(ScriptAnswer::Running),
        offline(),
        Ok(ScriptAnswer::Over(over(0, "2", ""))),
    ]);
    hub.run_now(&id).await;
    let run = hub.started(1).await;
    let asked = hub.fake.world().asked.clone();
    let asks: Vec<bool> = asked.iter().map(|asked| asked.ask).collect();
    assert_eq!(asks, [false, false, false, true, true]);
    assert!(asked.iter().all(|asked| asked.id == run.id.to_string()));

    for (answer, why) in [
        (offline(), "box is offline."),
        (
            Err(ActError::refused("SCRIPT_NOT_FOUND", "Not here.")),
            "The Hub restarted while the script ran.",
        ),
    ] {
        let id = hub.create(with_script(new(every_day_at_17()))).await;
        hub.fake.world().scripts.push_back(answer);
        hub.run_now(&id).await;
        let last = hub.last_run_is(&id, RunState::Failed).await;
        assert_eq!(last.why.as_deref(), Some(why));
    }

    let id = hub.create(with_script(new(every_day_at_17()))).await;
    let asked = hub.fake.world().asked.len();
    hub.run_now(&id).await;
    let is_asked = async || hub.fake.world().asked.len() == asked + 1;
    hub.until("the script runs", is_asked).await;
    hub.rig.clock.advance(NINE_MINUTES);
    hub.fake.world().scripts.push_back(Err(ActError::Unknown));
    let last = hub.last_run_is(&id, RunState::Failed).await;
    assert_eq!(last.why.as_deref(), Some("OFFICE-PC did not answer."));
    assert_eq!(hub.fake.world().asked.len(), asked + 1);
}

#[tokio::test]
async fn a_script_cut_off_by_a_restart_fails_and_does_not_run_again() {
    let mut hub = Hub::start().await;
    let id = hub.create(with_script(new(every_day_at_17()))).await;
    hub.run_now(&id).await;
    let is_asked = async || hub.fake.world().asked.len() == 1;
    hub.until("the script runs", is_asked).await;
    hub.restart().await;
    let last = hub.last_run_is(&id, RunState::Failed).await;
    let why = Some("The Hub restarted while the script ran.");
    assert_eq!(last.why.as_deref(), why);
    let check = hub.last_check_is(&id, CheckState::Failed).await;
    assert_eq!(check.why.as_deref(), why);
    hub.none_kept().await;
    assert_eq!(hub.fake.world().asked.len(), 1);
    assert_eq!(hub.told(), 1);
}

#[tokio::test]
async fn a_run_that_was_sent_is_sent_again_after_a_restart() {
    let mut hub = Hub::start().await;
    let id = hub.create(new(every_day_at_17())).await;
    hub.fake.world().lost_start = true;
    hub.run_now(&id).await;
    let run = hub.is_sent().await;
    hub.restart().await;
    hub.is_sent_again().await;
    hub.fake.world().lost_start = false;
    hub.last_run_of(&id, &run).await;
    hub.none_kept().await;
    hub.restart().await;
    hub.others_had_their_turn().await;
    assert!(hub.fake.world().started.iter().all(|sent| *sent == run));
    assert_eq!(hub.told(), 0);
}

#[tokio::test]
async fn a_run_keeps_to_what_it_began_with() {
    for deletes in [false, true] {
        let hub = Hub::start().await;
        let id = hub.create(with_script(new(every_day_at_17()))).await;
        hub.run_now(&id).await;
        hub.now_is(&id, Some(Now::Script)).await;
        let edit = Edit {
            task: Some("Something else.".to_string()),
            ..Edit::default()
        };
        match deletes {
            true => assert!(hub.rig.schedules.delete(&id).await.unwrap()),
            false => drop(hub.rig.schedules.edit(&id, edit).await.unwrap().unwrap()),
        }
        hub.fake
            .script_says(ScriptAnswer::Over(over(0, "2 new reviews\n", "")));
        let expected = WITH_WORK.trim_end().to_string() + WHEN_DONE;
        assert_eq!(hub.started(1).await.text, expected);
        hub.none_kept().await;
    }
}

#[tokio::test]
async fn a_run_that_cannot_be_written_down_does_not_begin_yet() {
    let hub = Hub::start().await;
    let sql = |sql: &'static str| {
        let db = hub.rig.env.db.clone();
        async move { db.call(move |conn| conn.execute_batch(sql)).await.unwrap() }
    };
    sql("CREATE TRIGGER full BEFORE INSERT ON schedule_runs
         BEGIN SELECT RAISE(ABORT, 'The disk is full.'); END")
    .await;
    let id = hub.create(new(every_day_at_17())).await;
    hub.run_now(&id).await;
    hub.is_looked_at_again().await;
    assert!(hub.fake.world().started.is_empty());
    sql("DROP TRIGGER full").await;
    hub.started(1).await;
    hub.last_run_is(&id, RunState::Started).await;
}

#[tokio::test]
async fn a_long_script_does_not_make_a_run_late() {
    let hub = Hub::start().await;
    let id = hub.create(with_script(new(every_day_at_17()))).await;
    hub.rig.clock.advance(HOUR);
    let is_asked = async || hub.fake.world().asked.len() == 1;
    hub.until("the script runs", is_asked).await;
    hub.rig.clock.advance(NINE_MINUTES);
    hub.fake.world().lost_start = true;
    hub.fake.script_says(ScriptAnswer::Over(over(0, "2", "")));
    hub.is_sent_again().await;
    hub.fake.world().lost_start = false;
    let last = hub.last_run_is(&id, RunState::Started).await;
    assert_eq!((last.at, last.late), (START + HOUR, false));
}
