use super::*;
use crate::rig::{DAY, HOUR, Rig, START, every_day_at_17, once_at_17};
use crate::schedule::{CheckState, LastCheck, LastRun, Paused, Problem, RunState};

const AT_17: i64 = START + HOUR;

fn failed(problem: Problem) -> Outcome {
    Outcome::Failed {
        why: "It went wrong.".to_string(),
        problem: Some(problem),
    }
}

fn shown(run: Option<&str>, state: RunState, session: &str) -> LastRun {
    LastRun {
        run: run.map(str::to_string),
        at: START,
        late: false,
        state,
        why: None,
        session: Some(session.to_string()),
    }
}

fn a_run(run: &str, session: &str) -> Note {
    Note {
        last_run: Some(shown(Some(run), RunState::Working, session)),
        ..Note::default()
    }
}

impl Rig {
    async fn schedule(&self, id: &str) -> Option<Schedule> {
        self.schedules.get(id).await.unwrap()
    }

    async fn finish(&self, id: &str, run: &str, outcome: Outcome) -> bool {
        self.schedules.finish(id, run, outcome).await.unwrap()
    }

    async fn last_run(&self, id: &str) -> LastRun {
        let schedule = self.schedule(id).await.unwrap();
        schedule.last_run().unwrap().clone()
    }

    async fn paused(&self, id: &str) -> Option<Option<String>> {
        let schedule = self.schedule(id).await.unwrap();
        schedule.paused.map(|paused| paused.why)
    }

    fn at(&self, when: When) -> Edit {
        Edit {
            when: Some((when, self.clock.now())),
            ..Edit::default()
        }
    }

    async fn edit(&self, id: &str, edit: Edit) -> ScheduleView {
        self.schedules.edit(id, edit).await.unwrap().unwrap()
    }
}

#[tokio::test]
async fn a_time_that_came_waits_once_until_it_begins() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    assert_eq!(rig.waits().await, []);

    rig.clock.advance(HOUR);
    assert_eq!(rig.waits().await, [(AT_17, false)]);
    let now = AT_17;
    assert_eq!(rig.schedule(&id).await.unwrap().checked_until, now);
    rig.clock.advance(60);
    assert_eq!(rig.waits().await, [(AT_17, false)]);

    assert!(rig.begin(&id, "01R").await);
    assert_eq!(rig.waits().await, []);
    assert!(!rig.begin(&id, "01S").await);
    assert!(!rig.begin("gone", "01S").await);
}

#[tokio::test]
async fn times_that_were_missed_wait_as_one() {
    let rig = Rig::start().await;
    rig.create(every_day_at_17()).await;
    rig.clock.advance(4 * DAY + 2 * HOUR);
    assert_eq!(rig.waits().await, [(AT_17, false)]);
}

#[tokio::test]
async fn a_time_that_comes_while_one_waits_is_told_with_the_next() {
    let mut rig = Rig::start().await;
    let id = rig.create(When::Cron("*/30 * * * *".to_string())).await;
    rig.told().await;
    for periods in 1..=3 {
        rig.clock.advance(HOUR / 2);
        assert_eq!(rig.waits().await, [(START + HOUR / 2, false)]);
        let now = json!(rig.view(&id).await.unwrap());
        assert_eq!(now["nextAt"], START + HOUR / 2 * (periods + 1));
        assert_eq!(rig.told().await, [("schedule.changed".to_string(), now)]);
    }
}

#[tokio::test]
async fn a_note_that_is_not_kept_is_not_shown() {
    let mut rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.told().await;
    let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON schedules
                  BEGIN SELECT RAISE(ABORT, 'refused'); END";
    let refused = rig.env.db.call(move |conn| conn.execute_batch(refuse));
    refused.await.unwrap();
    let note = Note {
        now: Some(Some(Now::Working)),
        ..Note::default()
    };
    assert!(rig.schedules.note(&id, note).await.is_err());
    assert_eq!(rig.view(&id).await.unwrap().now, None);
    assert_eq!(rig.told().await, []);
}

#[tokio::test]
async fn a_paused_schedule_does_not_come() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    let paused = rig.press(&id, Button::Pause).await;
    assert_eq!(paused.next_at, None);
    rig.clock.advance(DAY);
    assert_eq!(rig.waits().await, []);

    let resumed = rig.press(&id, Button::Resume).await;
    assert_eq!(resumed.next_at, Some(AT_17 + DAY));
    assert_eq!(rig.waits().await, []);
    rig.clock.advance(HOUR);
    assert_eq!(rig.waits().await, [(AT_17 + DAY, false)]);
}

#[tokio::test]
async fn another_time_counts_from_now_on() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.clock.advance(2 * HOUR);
    assert_eq!(rig.waits().await, [(AT_17, false)]);

    let edited = rig.edit(&id, rig.at(When::Cron("0 16 * * *".to_string())));
    assert_eq!(edited.await.next_at, Some(START + DAY));
    assert_eq!(rig.waits().await, []);
    rig.clock.advance(DAY);
    assert_eq!(rig.waits().await, [(START + DAY, false)]);
}

#[tokio::test]
async fn the_same_time_given_again_changes_nothing() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.clock.advance(2 * HOUR);
    rig.edit(&id, rig.at(every_day_at_17())).await;
    assert_eq!(rig.waits().await, [(AT_17, false)]);
}

#[tokio::test]
async fn a_single_time_that_passed_in_a_pause_comes_when_resumed() {
    for why in [None, Some("The folder is gone.")] {
        let rig = Rig::start().await;
        let id = rig.create(once_at_17()).await;
        match why {
            Some(why) => assert!(rig.schedules.pause(&id, why).await.unwrap()),
            None => drop(rig.press(&id, Button::Pause).await),
        }
        rig.clock.advance(DAY);
        assert_eq!(rig.waits().await, []);
        let resumed = rig.press(&id, Button::Resume).await;
        assert_eq!((resumed.next_at, resumed.paused), (None, None));
        assert_eq!(rig.waits().await, [(START + DAY, false)], "{why:?}");
    }
}

#[tokio::test]
async fn a_single_time_still_to_come_waits_for_it_after_a_pause() {
    let rig = Rig::start().await;
    let id = rig.create(once_at_17()).await;
    rig.press(&id, Button::Pause).await;
    rig.press(&id, Button::Resume).await;
    assert_eq!(rig.waits().await, []);
    rig.clock.advance(HOUR);
    assert_eq!(rig.waits().await, [(AT_17, false)]);
}

#[tokio::test]
async fn run_now_waits_once_and_stays_through_a_pause() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    let pressed = rig.press(&id, Button::Run).await;
    assert_eq!(pressed.next_at, Some(AT_17));
    rig.press(&id, Button::Run).await;
    assert_eq!(rig.waits().await, [(START, true)]);
    rig.press(&id, Button::Pause).await;
    assert_eq!(rig.waits().await, [(START, true)]);

    assert!(rig.begin(&id, "01R").await);
    assert_eq!(rig.waits().await, []);
    rig.press(&id, Button::Run).await;
    assert_eq!(rig.waits().await, [(START, true)]);
}

#[tokio::test]
async fn a_pause_drops_the_time_that_came_unless_the_user_asked_for_it_too() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.clock.advance(HOUR);
    assert_eq!(rig.waits().await, [(AT_17, false)]);
    rig.press(&id, Button::Pause).await;
    assert_eq!(rig.waits().await, []);

    rig.press(&id, Button::Resume).await;
    rig.clock.advance(DAY);
    assert_eq!(rig.waits().await, [(AT_17 + DAY, false)]);
    rig.press(&id, Button::Run).await;
    rig.press(&id, Button::Pause).await;
    assert_eq!(rig.waits().await, [(AT_17 + DAY, true)]);
}

#[tokio::test]
async fn a_clock_that_goes_back_is_followed() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.clock.advance(HOUR);
    assert_eq!(rig.waits().await.len(), 1);
    assert!(rig.begin(&id, "01R").await);

    rig.clock.advance(-DAY);
    assert_eq!(rig.waits().await, []);
    let checked_until = rig.schedule(&id).await.unwrap().checked_until;
    assert_eq!(checked_until, AT_17 - DAY);
    rig.clock.advance(DAY);
    assert_eq!(rig.waits().await, [(AT_17, false)]);
}

#[tokio::test]
async fn a_schedule_is_read_as_it_is_now() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    assert_eq!(rig.paused(&id).await, None);
    rig.press(&id, Button::Pause).await;
    let schedule = rig.schedule(&id).await.unwrap();
    assert_eq!(schedule.paused, Some(Paused { why: None }));
    assert!(rig.schedules.delete(&id).await.unwrap());
    assert_eq!(rig.schedule(&id).await, None);
    assert!(!rig.schedules.delete(&id).await.unwrap());
}

#[tokio::test]
async fn a_run_the_quota_held_back_is_noted_and_still_waits() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.run(&id, "01A").await;
    rig.schedules.note(&id, a_run("01A", "S1")).await.unwrap();
    rig.press(&id, Button::Run).await;

    let held_back = LastRun {
        why: Some("Quota".to_string()),
        session: None,
        ..shown(None, RunState::NotRun, "")
    };
    let note = Note {
        now: Some(Some(Now::Quota)),
        last_run: Some(held_back.clone()),
        ..Note::default()
    };
    rig.schedules.note(&id, note).await.unwrap();
    assert_eq!(rig.last_run(&id).await, held_back);
    assert_eq!(rig.waits().await, [(START, true)]);

    rig.finish(&id, "01A", Outcome::Done).await;
    assert_eq!(rig.last_run(&id).await, held_back);

    assert!(rig.begin(&id, "01B").await);
    rig.finish(&id, "01B", Outcome::Done).await;
    assert_eq!(rig.last_run(&id).await.state, RunState::Done);
}

#[tokio::test]
async fn a_note_changes_only_what_it_gives() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.run(&id, "01A").await;
    let check = LastCheck {
        at: START,
        state: CheckState::Work,
        why: None,
    };
    let note = Note {
        now: Some(Some(Now::Working)),
        last_check: Some(check.clone()),
        ..a_run("01A", "S1")
    };
    rig.schedules.note(&id, note).await.unwrap();
    rig.schedules.note(&id, Note::default()).await.unwrap();
    assert_eq!(rig.view(&id).await.unwrap().now, Some(Now::Working));
    let over = Note {
        now: Some(None),
        ..Note::default()
    };
    rig.schedules.note(&id, over).await.unwrap();
    assert_eq!(rig.view(&id).await.unwrap().now, None);
    assert_eq!(rig.last_run(&id).await.session.as_deref(), Some("S1"));
    let schedule = rig.schedule(&id).await.unwrap();
    assert_eq!(schedule.last_check, Some(check));
}

#[tokio::test]
async fn an_earlier_run_that_ends_later_does_not_hide_the_newer_one() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    let (earlier, newer) = ("01B-of-a-clock-ahead", "01A-of-a-clock-set-back");
    rig.run(&id, earlier).await;
    rig.schedules.note(&id, a_run(earlier, "S1")).await.unwrap();
    rig.run(&id, newer).await;
    rig.schedules.note(&id, a_run(newer, "S2")).await.unwrap();

    rig.schedules.note(&id, a_run(earlier, "S1")).await.unwrap();
    rig.finish(&id, earlier, Outcome::Done).await;
    let working = shown(Some(newer), RunState::Working, "S2");
    assert_eq!(rig.last_run(&id).await, working);
    rig.finish(&id, newer, Outcome::Stopped).await;
    let stopped = shown(Some(newer), RunState::Stopped, "S2");
    assert_eq!(rig.last_run(&id).await, stopped);
}

#[tokio::test]
async fn a_newer_run_with_nothing_to_do_leaves_the_last_one_to_end() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.run(&id, "01A").await;
    rig.schedules.note(&id, a_run("01A", "S1")).await.unwrap();
    rig.run(&id, "01B").await;
    rig.finish(&id, "01B", Outcome::Nothing).await;
    let working = shown(Some("01A"), RunState::Working, "S1");
    assert_eq!(rig.last_run(&id).await, working);
    let check = rig.schedule(&id).await.unwrap().last_check.unwrap();
    assert_eq!((check.at, check.state), (START, CheckState::Nothing));

    rig.finish(&id, "01A", Outcome::Done).await;
    let done = shown(Some("01A"), RunState::Done, "S1");
    assert_eq!(rig.last_run(&id).await, done);
}

#[tokio::test]
async fn a_run_can_be_finished_again_with_what_is_known_later() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.run(&id, "01A").await;
    assert!(rig.finish(&id, "01A", failed(Problem::CutOff)).await);
    let last = rig.last_run(&id).await;
    assert_eq!(last.state, RunState::Failed);
    assert_eq!(last.why.as_deref(), Some("It went wrong."));
    assert!(!rig.finish(&id, "01A", Outcome::Done).await);
    let last = rig.last_run(&id).await;
    assert_eq!((last.state, last.why), (RunState::Done, None));
}

#[tokio::test]
async fn the_same_problem_is_told_once() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    let of_the_session = Outcome::Failed {
        why: "It went wrong.".to_string(),
        problem: None,
    };
    for (outcome, is_told) in [
        (failed(Problem::ScriptFailed), true),
        (failed(Problem::ScriptFailed), false),
        (failed(Problem::ScriptFailed), false),
        (Outcome::Done, false),
        (failed(Problem::ScriptFailed), true),
        (failed(Problem::Offline), true),
        (Outcome::Stopped, false),
        (of_the_session, false),
        (failed(Problem::Offline), false),
        (Outcome::Nothing, false),
        (failed(Problem::Offline), true),
    ] {
        rig.run(&id, "01A").await;
        let told = rig.finish(&id, "01A", outcome.clone()).await;
        assert_eq!(told, is_told, "{outcome:?}");
    }
    assert!(!rig.finish("gone", "01A", failed(Problem::Offline)).await);
}

#[tokio::test]
async fn a_single_time_is_gone_once_it_is_done() {
    for outcome in [Outcome::Done, Outcome::Nothing] {
        let mut rig = Rig::start().await;
        let id = rig.create(once_at_17()).await;
        rig.clock.advance(HOUR);
        assert_eq!(rig.waits().await.len(), 1);
        assert!(rig.begin(&id, "01A").await);
        rig.told().await;
        assert!(!rig.finish(&id, "01A", outcome).await);
        assert_eq!(rig.schedule(&id).await, None);
        let removed = ("schedule.removed".to_string(), json!({ "id": id }));
        assert_eq!(rig.told().await, [removed]);
    }
}

#[tokio::test]
async fn a_single_time_that_failed_stays_until_it_is_done() {
    for (outcome, why) in [
        (failed(Problem::CannotStart), "It went wrong."),
        (Outcome::Stopped, "The run was stopped."),
    ] {
        let rig = Rig::start().await;
        let id = rig.create(once_at_17()).await;
        rig.clock.advance(HOUR);
        assert_eq!(rig.waits().await.len(), 1);
        assert!(rig.begin(&id, "01A").await);
        rig.finish(&id, "01A", outcome).await;
        assert_eq!(rig.paused(&id).await, Some(Some(why.to_string())));
        rig.clock.advance(DAY);
        assert_eq!(rig.waits().await, []);

        rig.run(&id, "01B").await;
        rig.finish(&id, "01B", Outcome::Done).await;
        assert_eq!(rig.schedule(&id).await, None);
    }
}

#[tokio::test]
async fn a_run_before_the_single_time_is_one_more() {
    for outcome in [
        Outcome::Done,
        Outcome::Nothing,
        Outcome::Stopped,
        failed(Problem::CannotStart),
    ] {
        let rig = Rig::start().await;
        let id = rig.create(once_at_17()).await;
        rig.run(&id, "01A").await;
        rig.finish(&id, "01A", outcome).await;
        assert_eq!(rig.paused(&id).await, None);
        assert_eq!(rig.view(&id).await.unwrap().next_at, Some(AT_17));
        assert_eq!(rig.waits().await, []);

        rig.clock.advance(HOUR);
        assert_eq!(rig.waits().await, [(AT_17, false)]);
        assert!(rig.begin(&id, "01B").await);
        rig.finish(&id, "01B", Outcome::Done).await;
        assert_eq!(rig.schedule(&id).await, None);
    }
}

#[tokio::test]
async fn a_single_time_that_comes_during_an_earlier_run_still_runs() {
    for outcome in [Outcome::Done, failed(Problem::CutOff)] {
        for ends_before_it_is_seen in [true, false] {
            let rig = Rig::start().await;
            let id = rig.create(once_at_17()).await;
            rig.run(&id, "01A").await;
            rig.clock.advance(HOUR);
            if !ends_before_it_is_seen {
                assert_eq!(rig.waits().await, [(AT_17, false)]);
            }
            rig.finish(&id, "01A", outcome.clone()).await;
            assert_eq!(rig.paused(&id).await, None);
            assert_eq!(rig.waits().await, [(AT_17, false)]);

            assert!(rig.begin(&id, "01B").await);
            rig.finish(&id, "01A", outcome.clone()).await;
            assert_eq!(rig.paused(&id).await, None);
            rig.finish(&id, "01B", Outcome::Done).await;
            assert_eq!(rig.schedule(&id).await, None);
        }
    }
}

#[tokio::test]
async fn a_run_asked_for_early_that_begins_at_the_single_time_is_the_run_of_it() {
    for is_seen_first in [true, false] {
        let rig = Rig::start().await;
        let id = rig.create(once_at_17()).await;
        rig.press(&id, Button::Run).await;
        rig.clock.advance(HOUR);
        if is_seen_first {
            assert_eq!(rig.waits().await, [(START, true)]);
        }
        assert!(rig.begin(&id, "01A").await);
        rig.clock.advance(60);
        assert_eq!(rig.waits().await, []);
        rig.finish(&id, "01A", Outcome::Stopped).await;
        assert!(rig.paused(&id).await.is_some());

        rig.run(&id, "01B").await;
        rig.finish(&id, "01B", Outcome::Done).await;
        assert_eq!(rig.schedule(&id).await, None);
    }
}

#[tokio::test]
async fn a_run_before_the_single_time_leaves_the_pause_of_the_user() {
    let rig = Rig::start().await;
    let id = rig.create(once_at_17()).await;
    rig.press(&id, Button::Pause).await;
    rig.run(&id, "01A").await;
    rig.finish(&id, "01A", failed(Problem::CannotStart)).await;
    assert_eq!(rig.paused(&id).await, Some(None));
}

#[tokio::test]
async fn a_single_time_moved_while_it_runs_still_comes() {
    for outcome in [Outcome::Done, Outcome::Stopped] {
        let rig = Rig::start().await;
        let id = rig.create(once_at_17()).await;
        rig.clock.advance(HOUR);
        assert_eq!(rig.waits().await.len(), 1);
        assert!(rig.begin(&id, "01A").await);
        let tomorrow = When::At("2027-01-16T17:00".to_string());
        rig.edit(&id, rig.at(tomorrow)).await;
        rig.finish(&id, "01A", outcome).await;
        assert_eq!(rig.waits().await, []);
        rig.clock.advance(DAY);
        assert_eq!(rig.waits().await, [(AT_17 + DAY, false)]);
    }
}

#[tokio::test]
async fn a_pause_by_the_hub_is_told_once_and_says_why() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    let why = "No folder for me@example.com";
    assert!(rig.schedules.pause(&id, why).await.unwrap());
    let masked = "No folder for [email]".to_string();
    assert_eq!(rig.paused(&id).await, Some(Some(masked)));
    assert!(!rig.schedules.pause(&id, why).await.unwrap());
    assert!(!rig.schedules.pause("gone", why).await.unwrap());
}

#[tokio::test]
async fn why_is_masked_before_it_is_kept() {
    let rig = Rig::start().await;
    let id = rig.create(every_day_at_17()).await;
    rig.run(&id, "01A").await;
    let why = Some("no sign-in for me@example.com".to_string());
    let note = Note {
        last_check: Some(LastCheck {
            at: START,
            state: CheckState::Failed,
            why: why.clone(),
        }),
        last_run: Some(LastRun {
            why,
            ..shown(Some("01A"), RunState::Failed, "S1")
        }),
        ..Note::default()
    };
    rig.schedules.note(&id, note).await.unwrap();
    let schedule = rig.schedule(&id).await.unwrap();
    let masked = Some("no sign-in for [email]");
    assert_eq!(schedule.last_check.unwrap().why.as_deref(), masked);
    assert_eq!(rig.last_run(&id).await.why.as_deref(), masked);
}

#[tokio::test]
async fn only_what_people_and_agents_change_wakes_the_runs() {
    let rig = Rig::start().await;
    let mut changed = rig.schedules.changed();
    let mut woken = || {
        let woken = changed.has_changed().unwrap();
        changed.mark_unchanged();
        woken
    };
    let id = rig.create(every_day_at_17()).await;
    assert!(woken());
    rig.edit(&id, Edit::default()).await;
    assert!(woken());
    for button in [Button::Run, Button::Pause, Button::Resume] {
        rig.press(&id, button).await;
        assert!(woken(), "{button:?}");
    }
    assert!(rig.begin(&id, "01A").await);
    rig.schedules.note(&id, a_run("01A", "S1")).await.unwrap();
    rig.finish(&id, "01A", Outcome::Done).await;
    assert!(!woken());
    rig.schedules.delete(&id).await.unwrap();
    assert!(woken());
}
