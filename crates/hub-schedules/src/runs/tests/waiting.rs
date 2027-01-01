use super::outside::Away;
use super::*;

const SCRIPT_WORK: &str = "2 new reviews\n";

fn finds_work() -> ScriptAnswer {
    ScriptAnswer::Over(over(0, SCRIPT_WORK, ""))
}

fn other_target() -> Target {
    let mut target = in_folder();
    target.machine = "m2".to_string();
    target
}

impl Hub {
    async fn waits(&self, id: &str) -> LastRun {
        self.now_is(id, Some(Now::Offline)).await;
        let last = self.last_run_is(id, RunState::NotRun).await;
        self.none_kept().await;
        last
    }

    async fn offline_box(schedule: NewSchedule) -> (Hub, String) {
        let hub = Hub::start().await;
        hub.sees(Some(box_offline()));
        let id = hub.create(on_the_box(schedule)).await;
        (hub, id)
    }

    fn reached(&self) -> Vec<String> {
        self.fake.world().reached.clone()
    }

    async fn is_reached(&self, times: usize) {
        let is_reached = async || self.reached().len() == times;
        self.until(&format!("{times} tries to reach"), is_reached)
            .await;
    }

    async fn starts_no_more_than(&self, count: usize) {
        self.others_had_their_turn().await;
        assert_eq!(self.fake.world().started.len(), count);
    }
}

#[tokio::test]
async fn a_machine_that_comes_back_at_once_costs_nothing() {
    let (mut hub, id) = Hub::offline_box(new(every_minute())).await;
    hub.fake.world().comes_back = true;
    hub.rig.clock.advance(60);
    hub.started(1).await;
    assert!(!hub.last_run_is(&id, RunState::Started).await.late);
    hub.now_is(&id, None).await;
    assert_eq!(hub.reached(), ["m1"]);
    assert_eq!(hub.told(), 0);
    let changes = hub.rig.told().await.into_iter();
    let mut shown = changes.map(|(_, schedule)| schedule["lastRun"]["state"].clone());
    assert!(!shown.any(|state| state == "not_run"));
}

#[tokio::test]
async fn a_schedule_waits_for_its_machine_and_runs_once_when_it_is_back() {
    let (hub, id) = Hub::offline_box(new(every_minute())).await;
    hub.rig.clock.advance(60);
    let last = hub.waits(&id).await;
    assert_eq!(last.why.as_deref(), Some("box is offline."));
    assert_eq!((last.at, last.run), (START + 60, None));
    for _ in 0..3 {
        hub.rig.clock.advance(60);
        hub.is_looked_at_again().await;
    }
    assert_eq!(hub.view(&id).await.paused, None);
    assert_eq!(hub.reached(), ["m1"]);
    hub.sees(None);
    hub.started(1).await;
    assert!(hub.last_run_is(&id, RunState::Started).await.late);
    hub.starts_no_more_than(1).await;
    assert_eq!(hub.fake.world().told, std::slice::from_ref(&id));
    assert_eq!(hub.fake.world().told_to_wait_for, ["box"]);

    hub.sees(Some(box_offline()));
    hub.rig.clock.advance(60);
    hub.waits(&id).await;
    hub.is_reached(2).await;
    assert_eq!(hub.told(), 2);
}

#[tokio::test]
async fn running_it_now_tries_the_machine_again() {
    let (hub, id) = Hub::offline_box(new(every_minute())).await;
    hub.rig.clock.advance(60);
    hub.waits(&id).await;
    hub.run_now(&id).await;
    hub.is_reached(2).await;
    hub.is_looked_at_again().await;
    assert_eq!((hub.reached().len(), hub.told()), (2, 1));
    hub.sees(None);
    hub.started(1).await;
    hub.last_run_is(&id, RunState::Started).await;
    hub.starts_no_more_than(1).await;
}

#[tokio::test]
async fn pausing_calls_off_what_waits_for_its_machine() {
    for by_hand in [false, true] {
        let (hub, id) = Hub::offline_box(new(every_minute())).await;
        match by_hand {
            true => hub.run_now(&id).await,
            false => hub.rig.clock.advance(60),
        }
        hub.waits(&id).await;
        hub.rig.press(&id, Button::Pause).await;
        hub.now_is(&id, None).await;
        hub.sees(None);
        hub.starts_no_more_than(0).await;

        hub.sees(Some(box_offline()));
        hub.rig.press(&id, Button::Resume).await;
        hub.rig.clock.advance(60);
        hub.waits(&id).await;
        hub.is_reached(2).await;
        assert_eq!(hub.told(), 2);
    }
}

#[tokio::test]
async fn pausing_while_the_machine_is_tried_leaves_no_trace() {
    let (hub, id) = Hub::offline_box(new(every_minute())).await;
    hub.fake.world().still_reaching = true;
    hub.run_now(&id).await;
    hub.is_reached(1).await;
    hub.rig.press(&id, Button::Pause).await;
    let looks = hub.fake.world().looks;
    hub.fake.world().still_reaching = false;
    let has_looked = async || hub.fake.world().looks > looks;
    hub.until("the look after it", has_looked).await;
    hub.starts_no_more_than(0).await;
    let view = hub.view(&id).await;
    assert_eq!((view.now, view.last_run), (None, None));
    assert_eq!(hub.told(), 0);
}

#[tokio::test]
async fn another_target_is_tried_and_told_of_anew() {
    let (hub, id) = Hub::offline_box(new(every_minute())).await;
    hub.fake
        .world()
        .sights
        .insert("m2".to_string(), box_offline());
    hub.rig.clock.advance(60);
    hub.waits(&id).await;
    let edit = Edit {
        target: Some(other_target()),
        ..Edit::default()
    };
    hub.rig.schedules.edit(&id, edit).await.unwrap().unwrap();
    hub.until("it is told again", async || hub.told() == 2)
        .await;
    assert_eq!(hub.reached(), ["m1", "m2"]);
}

#[tokio::test]
async fn a_deleted_schedule_waits_no_more() {
    let (hub, id) = Hub::offline_box(new(every_minute())).await;
    hub.rig.clock.advance(60);
    hub.waits(&id).await;
    assert!(hub.rig.schedules.delete(&id).await.unwrap());
    hub.sees(None);
    hub.starts_no_more_than(0).await;
    assert_eq!(hub.told(), 1);
}

#[tokio::test]
async fn a_start_that_found_the_machine_gone_is_sent_again_under_its_id() {
    for (is_unanswered_first, has_script) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let hub = Hub::start().await;
        let mut schedule = on_the_box(new(every_minute()));
        if has_script {
            schedule = with_script(schedule);
            hub.fake.script_says(finds_work());
        }
        {
            let mut world = hub.fake.world();
            world.goes_away = true;
            let unanswered = is_unanswered_first.then_some(ActError::Unknown);
            world.refusals.extend(unanswered);
            world.refusals.push_back(offline());
        }
        let id = hub.create(schedule).await;
        hub.rig.clock.advance(60);
        let last = hub.waits(&id).await;
        let sent = hub.fake.world().started.clone();
        assert_eq!(sent.len(), 1 + usize::from(is_unanswered_first));
        assert_eq!(last.run, Some(sent[0].id.to_string()));
        for _ in 0..3 {
            hub.rig.clock.advance(60);
            hub.is_looked_at_again().await;
        }
        hub.sees(None);
        hub.started(sent.len() + 1).await;
        assert!(hub.last_run_is(&id, RunState::Started).await.late);
        hub.starts_no_more_than(sent.len() + 1).await;
        let world = hub.fake.world();
        assert!(world.started.iter().all(|run| *run == sent[0]));
        assert_eq!(world.asked.len(), usize::from(has_script));
        assert_eq!(world.told.len(), 1);
    }
}

#[tokio::test]
async fn a_time_that_comes_while_a_run_is_sent_waits_with_it() {
    let hub = Hub::start().await;
    hub.fake.world().lost_start = true;
    let id = hub.create(on_the_box(new(every_minute()))).await;
    hub.rig.clock.advance(60);
    let run = hub.is_sent().await;
    hub.rig.clock.advance(60);
    hub.is_sent_again().await;
    {
        let mut world = hub.fake.world();
        world.goes_away = true;
        world.refusals.push_back(offline());
        world.lost_start = false;
    }
    let last = hub.waits(&id).await;
    assert_eq!((last.at, last.run), (START + 60, Some(run.id.to_string())));
    let sent = hub.fake.world().started.len();
    hub.sees(None);
    hub.started(sent + 1).await;
    hub.last_run_is(&id, RunState::Started).await;
    hub.starts_no_more_than(sent + 1).await;
    assert!(hub.fake.world().started.iter().all(|one| *one == run));
}

#[tokio::test]
async fn a_script_that_was_never_heard_of_is_asked_for_again_under_its_id() {
    for is_unanswered_first in [false, true] {
        let hub = Hub::start().await;
        {
            let mut world = hub.fake.world();
            world.goes_away = true;
            let unanswered = is_unanswered_first.then_some(Err(ActError::Unknown));
            world.scripts.extend(unanswered);
            world.scripts.push_back(Err(offline()));
        }
        let id = hub
            .create(with_script(on_the_box(new(every_minute()))))
            .await;
        hub.rig.clock.advance(60);
        hub.waits(&id).await;
        hub.fake.script_says(finds_work());
        hub.sees(None);
        let run = hub.started(1).await;
        let asked = hub.fake.world().asked.clone();
        assert_eq!(asked.len(), 2 + usize::from(is_unanswered_first));
        let of_the_run = |ask: &crate::scripts::ScriptRequest| ask.id == run.id.to_string();
        assert!(asked.iter().all(|ask| of_the_run(ask) && !ask.ask));
        hub.last_run_is(&id, RunState::Started).await;
        hub.starts_no_more_than(1).await;
    }
}

#[tokio::test]
async fn a_run_held_up_whose_machine_goes_waits_for_it() {
    for (code, now) in [("QUOTA_PAUSED", Now::Quota), ("HUB_UPDATING", Now::Update)] {
        let hub = Hub::start().await;
        hub.fake.script_says(finds_work());
        hub.fake.refuses(code);
        let id = hub
            .create(with_script(on_the_box(new(every_minute()))))
            .await;
        hub.rig.clock.advance(60);
        let run = hub.started(1).await;
        hub.now_is(&id, Some(now)).await;
        hub.sees(Some(box_offline()));
        let is_told = async || hub.told() == 1;
        hub.until("it is told", is_told).await;
        let last = hub.waits(&id).await;
        assert_eq!(last.why.as_deref(), Some("box is offline."));
        hub.fake.lets_go();
        hub.sees(None);
        assert_eq!(hub.started(2).await, run);
        assert_eq!(hub.fake.world().asked.len(), 1);
    }
}

#[tokio::test]
async fn a_run_sent_again_after_a_restart_waits_for_its_machine() {
    let mut hub = Hub::start().await;
    hub.fake.world().lost_start = true;
    let id = hub.create(on_the_box(new(every_day_at_17()))).await;
    hub.run_now(&id).await;
    let run = hub.is_sent().await;
    {
        let mut world = hub.fake.world();
        world.goes_away = true;
        world.refusals.push_back(offline());
    }
    hub.restart().await;
    hub.waits(&id).await;
    hub.fake.world().lost_start = false;
    hub.sees(None);
    hub.last_run_is(&id, RunState::Started).await;
    hub.others_had_their_turn().await;
    assert!(hub.fake.world().started.iter().all(|sent| *sent == run));
    assert_eq!(hub.told(), 1);
}

#[tokio::test]
async fn what_changed_meanwhile_decides_what_a_run_put_back_becomes() {
    enum Meanwhile {
        Paused,
        Deleted,
        OtherScript,
    }
    for meanwhile in [
        Meanwhile::Paused,
        Meanwhile::Deleted,
        Meanwhile::OtherScript,
    ] {
        let hub = Hub::start().await;
        let id = hub
            .create(with_script(on_the_box(new(every_minute()))))
            .await;
        hub.rig.clock.advance(60);
        hub.now_is(&id, Some(Now::Script)).await;
        let mut starts = 0;
        match meanwhile {
            Meanwhile::Paused => drop(hub.rig.press(&id, Button::Pause).await),
            Meanwhile::Deleted => assert!(hub.rig.schedules.delete(&id).await.unwrap()),
            Meanwhile::OtherScript => {
                let edit = Edit {
                    script: Some(None),
                    ..Edit::default()
                };
                hub.rig.schedules.edit(&id, edit).await.unwrap().unwrap();
                starts = 1;
            }
        }
        hub.fake.world().scripts.push_back(Err(offline()));
        hub.none_kept().await;
        if starts == 1 {
            let new_run = hub.started(1).await.id.to_string();
            assert_ne!(hub.fake.world().asked[0].id, new_run);
            hub.last_run_is(&id, RunState::Started).await;
        }
        hub.starts_no_more_than(starts).await;
    }
}

#[tokio::test]
async fn a_script_changed_while_it_waits_runs_as_a_new_run() {
    let hub = Hub::start().await;
    hub.fake.script_says(finds_work());
    hub.fake.world().goes_away = true;
    hub.fake.world().refusals.push_back(offline());
    let id = hub
        .create(with_script(on_the_box(new(every_minute()))))
        .await;
    hub.rig.clock.advance(60);
    hub.waits(&id).await;
    let edit = Edit {
        script: Some(Some(vec!["other".to_string()])),
        ..Edit::default()
    };
    hub.rig.schedules.edit(&id, edit).await.unwrap().unwrap();
    hub.fake.script_says(finds_work());
    hub.sees(None);
    hub.started(2).await;
    let world = hub.fake.world();
    assert_ne!(world.started[0].id, world.started[1].id);
    assert_eq!(world.asked[1].command, ["other"]);
}

#[tokio::test]
async fn a_run_that_fails_after_it_waited_is_told_as_well() {
    let (hub, id) = Hub::offline_box(new(every_day_at_17())).await;
    hub.run_now(&id).await;
    hub.waits(&id).await;
    hub.until("it is told", async || hub.told() == 1).await;
    hub.fake.world().lost_start = true;
    hub.sees(None);
    hub.is_sent().await;
    hub.rig.clock.advance(NINE_MINUTES);
    let last = hub.last_run_is(&id, RunState::Failed).await;
    assert_eq!(last.why.as_deref(), Some("box did not answer."));
    hub.none_kept().await;
    assert_eq!(hub.told(), 2);
    assert_eq!(hub.fake.world().told_to_wait_for, ["box"]);
}

#[tokio::test]
async fn another_version_is_waited_for_and_not_connected() {
    let (hub, id) = Hub::offline_box(new(every_minute())).await;
    hub.sees(Some(Look::Offline(Away {
        machine: "box".to_string(),
        runs_another_version: true,
    })));
    hub.rig.clock.advance(60);
    let last = hub.waits(&id).await;
    let why = "box runs another version of Alweice Hub. Update it first.";
    assert_eq!(last.why.as_deref(), Some(why));
    hub.is_looked_at_again().await;
    assert!(hub.reached().is_empty());
    assert_eq!(hub.fake.world().told_to_wait_for, ["box"]);
    hub.sees(None);
    hub.started(1).await;
}

#[tokio::test]
async fn a_run_put_back_keeps_its_id_while_the_quota_holds_it_up() {
    let hub = Hub::start().await;
    hub.fake.world().goes_away = true;
    hub.fake.world().refusals.push_back(offline());
    let id = hub.create(on_the_box(new(every_minute()))).await;
    hub.rig.clock.advance(60);
    hub.waits(&id).await;
    let run = hub.fake.world().started[0].clone();
    let paused = ("A1".to_string(), i64::MAX);
    hub.fake.world().out_of_quota.extend([paused]);
    hub.sees(None);
    hub.now_is(&id, Some(Now::Quota)).await;
    let last = hub.last_run_of(&id, &run).await;
    assert_eq!(last.why.as_deref(), Some("Quota"));
    hub.fake.lets_go();
    assert_eq!(hub.started(2).await, run);
}
