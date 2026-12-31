use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::act::{KeptWhy, MailEnd, TeamMail};
use crate::fake::{HERE, HUB_HERE, THERE, WITHIN, World, with};
use crate::live::Seen;

pub(crate) fn lead(more: Value) -> Value {
    let mut lead = with("L", more);
    lead["team"] = json!({"hub": HUB_HERE, "held": false, "elsewhere": []});
    lead
}

pub(crate) fn worker(id: &str) -> Value {
    let lead = json!({"session": "L", "hub": HUB_HERE, "title": "Ship", "machine": "OFFICE-PC"});
    let report = json!({"no": 0, "read": 0});
    with(
        id,
        json!({ "title": "Tests", "lead": lead, "report": report }),
    )
}

fn finished(no: i64, told: Value) -> Value {
    let mut all = json!({"state": "done", "background": 0, "reply": null, "userSaid": []});
    for (key, value) in told.as_object().unwrap() {
        all[key] = value.clone();
    }
    json!({"report": {"no": no, "read": 0}, "told": all})
}

pub(crate) async fn until(what: &str, holds: impl Fn() -> bool) {
    let waiting = async {
        while !holds() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let waited = tokio::time::timeout(WITHIN, waiting).await;
    assert!(waited.is_ok(), "{what}");
}

impl World {
    pub(crate) async fn reporting(here: &[Value], there: &[Value]) -> World {
        let world = World::known(here, there).await;
        world.start_checking(&world.teams(true));
        world
    }

    pub(crate) fn handed(&self, id: &str) -> Vec<TeamMail> {
        let mails = self.here.mails().into_iter();
        let mails = mails.map(|(to, mail)| {
            assert_eq!(to, "L");
            mail
        });
        mails.filter(|mail| mail.id == id).collect()
    }

    pub(crate) async fn next(&self, id: &str) -> TeamMail {
        until(id, || !self.handed(id).is_empty()).await;
        self.handed(id).remove(0)
    }

    pub(crate) fn say_moved(&self, id: &str, state: Value) {
        let mut status = state;
        status["id"] = json!(id);
        self.bus.publish("session.team_mail", Some("L"), status);
    }

    async fn marked(&self, worker: &str, no: i64) {
        let call = format!("read {worker} {no}");
        until(&call, || self.here.calls().contains(&call)).await;
    }

    pub(crate) async fn lead_is(&self, state: Value) {
        let before = self.live.get(&Place::new(HERE, "L"));
        self.change_here("L", state);
        self.wait("the lead", |live| {
            live.get(&Place::new(HERE, "L")) != before
        })
        .await;
    }
}

#[tokio::test(start_paused = true)]
async fn every_way_to_stop_is_reported_and_marked_once_it_is_read() {
    for (told, report) in [
        (
            json!({"state": "done", "background": 1, "userSaid": ["Skip the slow ones"]}),
            json!({"state": "done", "background": 1, "userSaid": ["Skip the slow ones"]}),
        ),
        (
            json!({"state": "failed", "reason": "It crashed."}),
            json!({"state": "failed", "reason": "It crashed."}),
        ),
        (
            json!({"state": "failed", "reason": "quota"}),
            json!({"state": "failed", "reason": "quota"}),
        ),
        (json!({"state": "stopped"}), json!({"state": "stopped"})),
        (json!({"state": "ended"}), json!({"state": "ended"})),
    ] {
        let world = World::reporting(&[lead(json!({})), worker("W")], &[]).await;
        let mut told = told;
        told["reply"] = json!("All tests pass.");
        world.change_here("W", finished(1, told));
        let sent = world.next("W:1:report").await;
        let from = json!({"session": "W", "title": "Tests", "agent": "Work",
                          "machine": "OFFICE-PC"});
        let mail = json!({"kind": "report", "from": from, "report": report,
                          "text": "All tests pass."});
        assert_eq!(json!(sent.mail), mail);
        let is_marked = |call: &String| call.starts_with("read");
        assert!(!world.here.calls().iter().any(is_marked));
        world.say_moved("W:1:report", json!({"state": "read"}));
        world.marked("W", 1).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_report_wakes_the_lead_whether_it_works_or_not() {
    for turn_running in [false, true] {
        let lead = lead(json!({ "turnRunning": turn_running }));
        let world = World::reporting(&[lead, worker("W")], &[]).await;
        world.change_here("W", finished(1, json!({})));
        let sent = world.next("W:1:report").await;
        assert_eq!((sent.wake, sent.start), (true, false));
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_lead_ordered_is_not_reported() {
    let world = World::reporting(&[lead(json!({})), worker("W"), worker("X")], &[]).await;
    let told = json!({"report": {"no": 1, "read": 1}, "told": {"state": "stopped"}});
    world.change_here("W", told);
    world.change_here("X", finished(1, json!({})));
    world.next("X:1:report").await;
    assert_eq!(world.handed("W:1:report"), []);
}

#[tokio::test(start_paused = true)]
async fn what_came_while_the_lead_was_ended_does_not_wake_it() {
    let ended = lead(json!({"state": "ended", "owner": null}));
    let here = [ended, worker("W"), worker("X"), worker("Y")];
    let world = World::reporting(&here, &[]).await;
    let why = KeptWhy::Ended;
    world.here.answer_mail_with(MailState::Kept { why });
    world.change_here("W", finished(1, json!({"state": "ended"})));
    assert!(!world.next("W:1:report").await.wake);

    world
        .here
        .fail(|call| (call == "mail L X:1:report").then_some(ActError::Unknown));
    world.change_here("X", finished(1, json!({})));
    let tried = |call: &String| call == "mail L X:1:report";
    until("a try", || world.here.calls().iter().any(tried)).await;
    world
        .lead_is(json!({"state": "running", "owner": "self"}))
        .await;
    world.here.fail(|_| None);
    assert!(!world.next("X:1:report").await.wake);

    world.change_here("Y", finished(1, json!({})));
    assert!(world.next("Y:1:report").await.wake);
    let calls = world.here.calls();
    let only = |call: &String| {
        ["mail L", "report"]
            .iter()
            .any(|what| call.starts_with(what))
    };
    assert!(calls.iter().all(only), "{calls:?}");
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_stops_again_is_reported_with_all_the_user_said() {
    let world = World::reporting(&[lead(json!({})), worker("W")], &[]).await;
    let why = KeptWhy::Later;
    world.here.answer_mail_with(MailState::Kept { why });
    world.change_here("W", finished(1, json!({"userSaid": ["one"]})));
    world.next("W:1:report").await;
    let both = json!({"userSaid": ["one", "two"], "reply": "newer"});
    world.change_here("W", finished(2, both));
    let sent = world.next("W:2:report").await.mail;
    assert_eq!(sent.report.unwrap().user_said, ["one", "two"]);
    assert_eq!(sent.text, "newer");
    let end = MailEnd::Done;
    assert_eq!(Stage::after(MailState::Over { end }), Stage::Read);
    world.say_moved("W:2:report", json!({"state": "over", "end": "done"}));
    world.marked("W", 2).await;
}

#[tokio::test(start_paused = true)]
async fn a_report_not_taken_waits_for_the_lead_to_end_a_turn() {
    let refused = ActError::refused("AGENT_REJECTED", "No.");
    for refused in [None, Some(refused)] {
        let world = World::reporting(&[lead(json!({})), worker("W"), worker("X")], &[]).await;
        let is_refused = refused.is_some();
        world.here.fail(move |call| {
            let is_mail = call == "mail L W:1:report";
            refused.clone().filter(|_| is_mail)
        });
        world.change_here("W", finished(1, json!({})));
        let tries = || {
            let calls = world.here.calls().into_iter();
            calls.filter(|call| call == "mail L W:1:report").count()
        };
        until("a try", || tries() == 1).await;
        if !is_refused {
            world.say_moved("W:1:report", json!({"state": "dropped"}));
        }
        world.lead_is(json!({"turnRunning": true})).await;
        world.change_here("X", finished(1, json!({})));
        world.next("X:1:report").await;
        assert_eq!(tries(), 1);

        world.here.fail(|_| None);
        world.lead_is(json!({"turnRunning": false})).await;
        until("another try", || tries() == 2).await;
        world.say_moved("W:1:report", json!({"state": "read"}));
        world.marked("W", 1).await;
    }
}

#[tokio::test(start_paused = true)]
async fn what_happened_while_a_machine_was_away_is_reported_once_it_is_back() {
    let world = World::reporting(&[lead(json!({})), worker("X")], &[worker("V")]).await;
    world.disconnect();
    world
        .wait("the machine to go", |live| !live.is_online(THERE))
        .await;
    world
        .there
        .change("V", &finished(3, json!({"reply": "done"})));
    world.connect();
    let sent = world.next("V:3:report").await;
    assert_eq!((sent.wake, &*sent.mail.from.machine), (true, "dev-box"));
    world.say_moved("V:3:report", json!({"state": "read"}));
    let marked = || world.there.calls().contains(&"read V 3".to_string());
    until("the mark", marked).await;
    let times = world.handed("V:3:report").len();

    world.disconnect();
    world.connect();
    world.change_here("X", finished(1, json!({})));
    world.next("X:1:report").await;
    assert_eq!(world.handed("V:3:report").len(), times);
}

#[tokio::test(start_paused = true)]
async fn a_report_read_while_nobody_heard_it_is_found_out() {
    let world = World::reporting(&[lead(json!({})), worker("W")], &[]).await;
    world.change_here("W", finished(1, json!({})));
    world.next("W:1:report").await;
    world.here.answer_mail_with(MailState::Read);
    world.follower.read_again(HERE);
    world.marked("W", 1).await;
}

#[tokio::test(start_paused = true)]
async fn what_was_not_read_before_the_hub_started_is_reported_once() {
    let ended = lead(json!({"state": "ended", "owner": null}));
    let mut unread = worker("W");
    unread["report"] = json!({"no": 2, "read": 1});
    unread["told"] = json!({"state": "done"});
    let world = World::reporting(&[ended, unread, worker("X")], &[]).await;
    let why = KeptWhy::Ended;
    world.here.answer_mail_with(MailState::Kept { why });
    assert!(!world.next("W:2:report").await.wake);
    world.change_here("X", finished(1, json!({})));
    world.next("X:1:report").await;
    assert_eq!(world.handed("W:2:report").len(), 1);
}

fn moved(to: Option<&str>, no: i64) -> Value {
    let lead = to.map(
        |lead| json!({"session": lead, "hub": HUB_HERE, "title": lead, "machine": "OFFICE-PC"}),
    );
    json!({"lead": lead, "report": {"no": no, "read": no}})
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_left_while_its_result_was_read_is_not_reported() {
    for (to, unread) in [(Some("M"), 0), (Some("M"), 1), (None, 0)] {
        let here = [
            lead(json!({})),
            with("M", json!({})),
            worker("W"),
            worker("X"),
        ];
        let world = World::reporting(&here, &[]).await;
        let gate = world.here.hold_the_calls();
        world.change_here("W", finished(1, json!({})));
        let is_read = |call: &String| call == "report W";
        until("the read", || world.here.calls().iter().any(is_read)).await;
        let mut left = moved(to, 1);
        left["report"]["no"] = json!(1 + unread);
        world.change_here("W", left);
        let has_left = |seen: &Seen| seen.session.led_by() == to;
        world.wait_for(HERE, "W", has_left).await;
        let before = json!({"report": {"no": 1 + unread, "read": 0}});
        world.here.change("W", &before);
        gate.add_permits(100);
        world.change_here("X", finished(1, json!({})));
        world.next("X:1:report").await;
        let about_w = |(_, mail): &(String, TeamMail)| mail.id.starts_with("W:");
        assert!(!world.here.mails().iter().any(about_w));
    }
}

#[tokio::test(start_paused = true)]
async fn a_report_that_waits_is_dropped_once_the_worker_has_left() {
    for to in [Some("M"), None] {
        let here = [
            lead(json!({})),
            with("M", json!({})),
            worker("W"),
            worker("X"),
        ];
        let world = World::reporting(&here, &[]).await;
        world.change_here("W", finished(1, json!({})));
        world.next("W:1:report").await;
        world.say_moved("W:1:report", json!({"state": "dropped"}));
        world.lead_is(json!({"turnRunning": true})).await;
        world.change_here("W", moved(to, 2));
        let has_left = |seen: &Seen| seen.session.led_by() == to;
        world.wait_for(HERE, "W", has_left).await;
        world.lead_is(json!({"turnRunning": false})).await;
        world.change_here("X", finished(1, json!({})));
        world.next("X:1:report").await;
        assert_eq!(world.handed("W:1:report").len(), 1);
    }
}
