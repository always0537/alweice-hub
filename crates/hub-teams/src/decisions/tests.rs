use hub_live::tool::ToolOutcome;
use serde_json::{Value, json};

use super::*;
use crate::act::{KeptWhy, MailEnd, MailState};
use crate::fake::{HERE, THERE, World, with};
use crate::reports::tests::{lead, until, worker};

const ASKS: &str = "W:0:asks:g1-q1";
const REMINDER: &str = "W:0:reminder:g1-q1";
const ANSWERED: &str = "W:0:answered:g1-q1";
const ASKED_THE_USER: &str = "ask_user W g1-q1 \"hub\" null";
const DONE: MailState = MailState::Over { end: MailEnd::Done };

pub(crate) fn request(id: &str) -> Value {
    json!({"requestId": id, "kind": "permission", "title": "git push", "body": "origin",
           "options": [{"id": "a", "label": "Allow", "role": "once"},
                       {"id": "s", "label": "Always", "role": "always"}]})
}

pub(crate) fn ask(id: &str, to: &str, by: Option<&str>) -> Value {
    json!({"requestId": id, "to": to, "by": by, "note": null,
           "request": request(id), "outcome": null})
}

fn asks(all: &[Value]) -> Value {
    json!({ "asks": all })
}

fn waits_for_the_lead() -> Value {
    asks(&[ask("g1-q1", "lead", None)])
}

fn asking(id: &str) -> Value {
    let mut worker = worker(id);
    worker["asks"] = json!([ask("g1-q1", "lead", None)]);
    worker
}

fn closed(outcome: &str, label: Option<&str>, by: Option<&str>) -> Value {
    let mut closed = json!({"requestId": "g1-q1", "outcome": outcome, "label": label});
    if let Some(by) = by {
        closed["by"] = json!(by);
    }
    closed
}

fn passed_on(outcome: Value) -> Value {
    let mut ask = ask("g1-q1", "user", Some("lead"));
    ask["outcome"] = outcome;
    asks(&[ask])
}

impl World {
    fn close(&self, closed: Value, left: Value) {
        self.bus
            .publish("session.request_closed", Some("W"), closed);
        self.change_here("W", left);
    }

    async fn outcome(&self) -> (bool, Value) {
        let sent = self.next(ANSWERED).await;
        assert_eq!(self.handed(ANSWERED).len(), 1);
        assert_eq!(sent.mail.from.session, "W");
        (sent.wake, json!(sent.mail.report))
    }

    async fn asked(here: &[Value]) -> World {
        let world = World::reporting(here, &[]).await;
        world.change_here("W", waits_for_the_lead());
        world.next(ASKS).await;
        world
    }

    fn times(&self, call: &str) -> usize {
        let calls = [self.here.calls(), self.there.calls()].concat();
        calls.into_iter().filter(|made| made == call).count()
    }

    async fn until_the_user_is_asked(&self) {
        until("the user", || self.times(ASKED_THE_USER) > 0).await;
        assert_eq!(self.times(ASKED_THE_USER), 1);
        self.change_here("W", asks(&[ask("g1-q1", "user", Some("hub"))]));
    }

    async fn after_another_request(&self) {
        self.change_here("X", waits_for_the_lead());
        self.next("X:0:asks:g1-q1").await;
    }
}

fn over(end: &str) -> Value {
    json!({ "state": "over", "end": end })
}

#[tokio::test(start_paused = true)]
async fn a_request_goes_to_the_lead_whether_it_works_or_not() {
    for turn_running in [false, true] {
        let lead = lead(json!({ "turnRunning": turn_running }));
        let world = World::reporting(&[lead, worker("W")], &[]).await;
        let failed_before = json!({"told": {"reason": "quota", "userSaid": ["Skip it"]}});
        world.here.change("W", &failed_before);
        world.change_here("W", waits_for_the_lead());
        let sent = world.next(ASKS).await;
        assert_eq!((sent.wake, sent.start), (true, false));
        let report = json!({"state": "asks", "request": request("g1-q1"), "background": 2,
                            "userSaid": ["Skip it"]});
        assert_eq!(json!(sent.mail.report), report);
        assert_eq!(sent.mail.from.session, "W");
    }
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_leaves_a_request_is_reminded_once_then_the_user_is_asked() {
    let world = World::asked(&[lead(json!({})), worker("W"), worker("X")]).await;
    world.say_moved(ASKS, json!({"state": "read"}));
    world.after_another_request().await;
    assert_eq!(world.handed(REMINDER), []);

    world.say_moved(ASKS, over("done"));
    let sent = world.next(REMINDER).await;
    assert!(sent.wake);
    let report = json!(sent.mail.report);
    assert_eq!(report["state"], "reminder");
    assert_eq!(report["request"], request("g1-q1"));
    assert_eq!(world.times(ASKED_THE_USER), 0);

    world.say_moved(REMINDER, over("done"));
    world.until_the_user_is_asked().await;
    world.change_here("X", asks(&[ask("g1-q2", "lead", None)]));
    world.next("X:0:asks:g1-q2").await;
    assert_eq!(world.handed(ASKS).len(), 1);
    assert_eq!(world.handed(REMINDER).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_has_answered_is_not_reminded() {
    let world = World::known(&[lead(json!({})), worker("W"), worker("X")], &[]).await;
    let teams = world.teams(true);
    world.start_checking(&teams);
    world.change_here("W", waits_for_the_lead());
    world.next(ASKS).await;
    let args = json!({"worker": "W", "request": "g1-q1", "decision": "allow"});
    let told = teams.answer_worker("L", &args).await;
    assert!(matches!(told, ToolOutcome::Ok(_)), "{told:?}");
    world.say_moved(ASKS, over("done"));
    world.after_another_request().await;
    assert_eq!(world.handed(REMINDER), []);
    assert_eq!(world.times(ASKED_THE_USER), 0);

    world.change_here("W", asks(&[ask("g1-q2", "lead", None)]));
    world.next("W:0:asks:g1-q2").await;
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_cannot_decide_is_not_reminded() {
    let moved = [
        over("failed"),
        over("stopped"),
        json!({"state": "dropped"}),
        json!({"state": "kept", "why": "quota"}),
    ];
    for state in moved {
        let world = World::asked(&[lead(json!({})), worker("W")]).await;
        world.say_moved(ASKS, json!({"state": "read"}));
        world.say_moved(ASKS, state);
        world.until_the_user_is_asked().await;
        assert_eq!(world.handed(REMINDER), []);
    }
    let world = World::asked(&[lead(json!({})), worker("W")]).await;
    world.say_moved(ASKS, json!({"state": "read"}));
    world
        .lead_is(json!({"state": "ended", "owner": null}))
        .await;
    world.until_the_user_is_asked().await;
    assert_eq!(world.handed(REMINDER), []);
}

#[tokio::test(start_paused = true)]
async fn a_lead_out_of_reach_or_ended_leaves_the_request_to_the_user_at_once() {
    let offline = ActError::Offline {
        machine: "dev-box".to_string(),
    };
    let refused = ActError::refused("AGENT_REJECTED", "No.");
    for error in [offline, refused] {
        let world = World::reporting(&[lead(json!({})), worker("W")], &[]).await;
        let is_mail = |call: &str| call.starts_with("mail");
        world
            .here
            .fail(move |call| is_mail(call).then(|| error.clone()));
        world.change_here("W", waits_for_the_lead());
        world.until_the_user_is_asked().await;
    }

    let ended = lead(json!({"state": "ended", "owner": null}));
    let world = World::reporting(&[ended, asking("W")], &[]).await;
    world.until_the_user_is_asked().await;
    assert_eq!(world.here.calls(), [ASKED_THE_USER]);

    let world = World::reporting(&[lead(json!({})), worker("W")], &[]).await;
    let why = KeptWhy::Quota;
    world.here.answer_mail_with(MailState::Kept { why });
    world.change_here("W", waits_for_the_lead());
    world.until_the_user_is_asked().await;
}

#[tokio::test(start_paused = true)]
async fn what_is_cut_off_is_sent_again_with_its_id() {
    let world = World::reporting(&[lead(json!({})), worker("W")], &[]).await;
    let mut cut_off = Vec::new();
    world.here.fail(move |call| {
        let is_first = !cut_off.contains(&call.to_string());
        cut_off.push(call.to_string());
        is_first.then_some(ActError::Unknown)
    });
    world.change_here("W", waits_for_the_lead());
    world.next(ASKS).await;
    assert_eq!(world.times(&format!("mail L {ASKS}")), 2);
    world.say_moved(ASKS, over("failed"));
    until("the user", || world.times(ASKED_THE_USER) == 2).await;
}

fn there(state: &[(&str, MailState)]) -> World {
    World::with(|_, side, hubs| {
        side.hold(&[lead(json!({})), asking("W")]);
        for (id, state) in state {
            side.mail_is(id, *state);
        }
        hubs.set_machine(true);
    })
}

#[tokio::test(start_paused = true)]
async fn a_hub_that_starts_again_goes_on_where_the_lead_is() {
    let read = MailState::Read;
    for (state, last) in [
        (vec![(ASKS, read)], ASKS),
        (vec![(ASKS, DONE), (REMINDER, read)], REMINDER),
        (vec![(ASKS, DONE), (REMINDER, DONE)], ASKED_THE_USER),
    ] {
        let world = there(&state);
        world.start_checking(&world.teams(true));
        let last = match last {
            ASKED_THE_USER => last.to_string(),
            id => format!("mail L {id}"),
        };
        until(&last, || world.times(&last) == 1).await;
        world.disconnect();
        let is_away = |live: &LiveSessions| !live.is_online(THERE);
        world.wait("the machine to go", is_away).await;
        assert!(world.there.calls().last() == Some(&last));
        assert!(world.times(&format!("mail L {REMINDER}")) <= 1);
    }
}

#[tokio::test(start_paused = true)]
async fn how_far_the_lead_is_is_asked_again_after_its_machine_was_away() {
    let world = there(&[]);
    world.start_checking(&world.teams(true));
    let asked = format!("mail L {ASKS}");
    until("the request", || world.times(&asked) == 1).await;
    world.disconnect();
    let is_away = |live: &LiveSessions| !live.is_online(THERE);
    world.wait("the machine to go", is_away).await;
    world.there.mail_is(ASKS, DONE);
    world.connect();
    let reminded = format!("mail L {REMINDER}");
    until("the reminder", || world.times(&reminded) == 1).await;
    assert_eq!(world.times(&asked), 2);
}

fn led_by(lead: &str) -> Value {
    let lead = json!({"session": lead, "hub": crate::fake::HUB_HERE, "title": lead,
                      "machine": "OFFICE-PC"});
    json!({"lead": lead, "report": {"no": 1, "read": 1}, "asks": [ask("g1-q1", "lead", None)]})
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_changes_its_lead_asks_the_new_one() {
    let mut other = with("M", json!({}));
    other["team"] = lead(json!({}))["team"].clone();
    let world = World::reporting(&[lead(json!({})), other, worker("W")], &[]).await;
    let gate = world.here.hold_the_calls();
    world.change_here("W", waits_for_the_lead());
    let is_read = |call: &String| call == "report W";
    until("the read", || world.here.calls().iter().any(is_read)).await;
    world.change_here("W", led_by("M"));
    let has_moved = |seen: &crate::live::Seen| seen.session.led_by() == Some("M");
    world.wait_for(HERE, "W", has_moved).await;
    gate.add_permits(100);
    until("the new lead", || !world.here.mails().is_empty()).await;
    let mails = world.here.mails();
    let to = |(to, mail): &(String, crate::act::TeamMail)| (to.clone(), mail.id.clone());
    let sent: Vec<_> = mails.iter().map(to).collect();
    assert_eq!(sent, [("M".to_string(), "W:1:asks:g1-q1".to_string())]);
}

fn told(label: Option<&str>) -> Value {
    let mut told = json!({"state": "answered", "requestId": "g1-q1"});
    if let Some(label) = label {
        told["label"] = json!(label);
        told["by"] = json!("user");
    }
    told
}

#[tokio::test(start_paused = true)]
async fn the_lead_hears_what_the_user_answered() {
    let still_the_leads = waits_for_the_lead();
    let the_leads = passed_on(Value::Null);
    let the_hubs = asks(&[ask("g1-q1", "user", Some("hub"))]);
    let answered = || closed("answered", Some("Allow once"), None);
    let cancelled = || closed("cancelled", None, None);
    for (waiting, closing, wakes, label) in [
        (&still_the_leads, answered(), true, Some("Allow once")),
        (&the_leads, answered(), true, Some("Allow once")),
        (&the_hubs, answered(), false, Some("Allow once")),
        (&still_the_leads, cancelled(), false, None),
        (&the_leads, cancelled(), false, None),
        (&the_hubs, cancelled(), false, None),
    ] {
        let world = World::asked(&[lead(json!({})), worker("W"), worker("X")]).await;
        world.say_moved(ASKS, json!({"state": "read"}));
        world.change_here("W", waiting.clone());
        world.close(closing, asks(&[]));
        assert_eq!(world.outcome().await, (wakes, told(label)));

        world.say_moved(ASKS, over("done"));
        world.after_another_request().await;
        assert_eq!(world.handed(REMINDER), []);
        assert_eq!(world.times(ASKED_THE_USER), 0);
        assert_eq!(world.handed(ANSWERED).len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_user_was_asked_before_the_hub_started_is_told() {
    let mut passed = worker("W");
    passed["asks"] = passed_on(Value::Null)["asks"].clone();
    let world = World::reporting(&[lead(json!({})), passed], &[]).await;
    let outcome = json!({"label": "Allow", "by": "user"});
    let answered = closed("answered", Some("Allow"), None);
    world.close(answered, passed_on(outcome));
    assert_eq!(world.outcome().await, (true, told(Some("Allow"))));
    assert_eq!(world.handed(ASKS), []);
}

#[tokio::test(start_paused = true)]
async fn what_the_lead_answered_or_only_the_user_could_is_not_told() {
    let mut users = ask("g1-q1", "user", Some("hub"));
    users["userOnly"] = json!(true);
    let the_hubs = asks(&[ask("g1-q1", "user", Some("hub"))]);
    let by_lead = closed("answered", Some("Lead allowed"), Some("lead"));
    for (waiting, closing) in [
        (waits_for_the_lead(), by_lead.clone()),
        (the_hubs, by_lead),
        (asks(&[users]), closed("answered", Some("Allow"), None)),
    ] {
        let here = [lead(json!({})), worker("W"), worker("X")];
        let world = World::reporting(&here, &[]).await;
        let is_the_leads = waiting == waits_for_the_lead();
        world.change_here("W", waiting);
        if is_the_leads {
            world.next(ASKS).await;
        }
        world.close(closing, asks(&[]));
        world.after_another_request().await;
        assert_eq!(world.handed(ANSWERED), []);
        assert_eq!(world.handed(ASKS).len(), usize::from(is_the_leads));
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_missed_while_the_machine_was_away_is_told_once() {
    let outcome = json!({"label": "Allow", "by": "user"});
    for (left, heard) in [
        (asks(&[]), (false, told(None))),
        (passed_on(outcome), (true, told(Some("Allow")))),
    ] {
        let here = [lead(json!({})), worker("X")];
        let world = World::reporting(&here, &[asking("W")]).await;
        world.next(ASKS).await;
        let is_away = |live: &LiveSessions| !live.is_online(THERE);
        world.disconnect();
        world.wait("the machine to go", is_away).await;
        world.after_another_request().await;
        assert_eq!(world.handed(ANSWERED), []);
        world.there.change("W", &left);
        world.connect();
        assert_eq!(world.outcome().await, heard);

        world.disconnect();
        world.wait("the machine to go", is_away).await;
        world.connect();
        world.change_here("X", asks(&[ask("g1-q2", "lead", None)]));
        world.next("X:0:asks:g1-q2").await;
        assert_eq!(world.handed(ANSWERED).len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn an_outcome_waits_for_the_leads_machine() {
    let world = there(&[]);
    world.start_checking(&world.teams(true));
    until("the request", || !world.there.mails().is_empty()).await;
    let offline = ActError::Offline {
        machine: "dev-box".to_string(),
    };
    world.there.fail(move |_| Some(offline.clone()));
    let answered = closed("answered", Some("Allow"), None);
    let seq = world.there.change("W", &asks(&[]));
    world.hubs.say(seq, "session.request_closed", "W", answered);
    world.say_there(seq, "W", asks(&[]));
    let tried = format!("mail L {ANSWERED}");
    until("a try", || world.times(&tried) == 1).await;
    world.there.fail(|_| None);
    let is_told = || {
        let mails = world.there.mails().into_iter();
        mails.filter(|(_, mail)| mail.id == ANSWERED).count() == 1
    };
    until("the outcome", is_told).await;
}

#[tokio::test(start_paused = true)]
async fn a_lead_can_still_answer_what_the_user_is_asked() {
    let world = World::known(&[lead(json!({})), worker("W"), worker("X")], &[]).await;
    let teams = world.teams(true);
    world.start_checking(&teams);
    world.change_here("W", waits_for_the_lead());
    world.next(ASKS).await;
    world.say_moved(ASKS, over("stopped"));
    world.until_the_user_is_asked().await;
    let args = json!({"worker": "W", "request": "g1-q1", "decision": "allow"});
    let said = teams.answer_worker("L", &args).await;
    assert!(matches!(said, ToolOutcome::Ok(_)), "{said:?}");
    let by_lead = closed("answered", Some("Lead allowed"), Some("lead"));
    world.close(by_lead, asks(&[]));
    world.after_another_request().await;
    assert_eq!(world.handed(ANSWERED), []);
}

#[tokio::test(start_paused = true)]
async fn an_answer_missed_on_the_machine_of_both_is_told_unless_the_lead_never_had_it() {
    let kept = MailState::Kept {
        why: KeptWhy::Quota,
    };
    for (state, times) in [
        (MailState::Waiting, 1),
        (MailState::Read, 1),
        (DONE, 1),
        (kept, 0),
    ] {
        let world = there(&[(ASKS, state)]);
        world.start_checking(&world.teams(true));
        until("the request", || !world.there.mails().is_empty()).await;
        if state == kept {
            until("the user", || world.times(ASKED_THE_USER) == 1).await;
        }
        let is_away = |live: &LiveSessions| !live.is_online(THERE);
        world.disconnect();
        world.wait("the machine to go", is_away).await;
        let mut later = asking("V");
        later["asks"][0]["requestId"] = json!("g1-q7");
        world.there.change("W", &asks(&[]));
        world.connect();
        world
            .wait_for(THERE, "W", |seen| seen.session.asks.is_empty())
            .await;
        world.hubs.say(9, "session.added", "V", later);
        let id_is = |wanted: &str| {
            let mails = world.there.mails().into_iter();
            mails.filter(|(_, mail)| mail.id == wanted).count()
        };
        until("another request", || id_is("V:0:asks:g1-q7") == 1).await;
        assert_eq!(id_is(ANSWERED), times, "{state:?}");
    }
}

const HUB_AFTER: &str = "01HUX";
const BEFORE: &str = "the hub before";

fn run_by(hub: &str) -> Value {
    json!({"team": {"hub": hub, "held": false, "elsewhere": []}})
}

#[tokio::test(start_paused = true)]
async fn a_hub_whose_team_was_taken_over_stops_with_its_requests() {
    let answered = format!("mail L {ANSWERED}");
    let asked = format!("mail L {ASKS}");
    for step in ["report W", &asked, ASKED_THE_USER, &answered] {
        let mut other = with("M", json!({}));
        other["team"] = lead(json!({}))["team"].clone();
        let mut x = worker("X");
        x["lead"]["session"] = json!("M");
        let world = World::known(&[other, x], &[lead(json!({})), asking("W")]).await;
        if step == ASKED_THE_USER {
            let why = KeptWhy::Quota;
            world.there.mail_is(ASKS, MailState::Kept { why });
        }
        let failing = step.to_string();
        world
            .there
            .fail(move |call| (call == failing).then_some(ActError::Unknown));
        world.start_checking(&world.teams(true));
        if step == answered {
            until("the request", || world.times(&asked) == 1).await;
            let closing = closed("answered", Some("Allow"), None);
            let seq = world.there.change("W", &asks(&[]));
            world.hubs.say(seq, "session.request_closed", "W", closing);
            world.say_there(seq, "W", asks(&[]));
        }
        until(step, || world.times(step) > 0).await;

        world.change_there("L", run_by(HUB_AFTER));
        let is_taken = |seen: &crate::live::Seen| {
            let team = seen.session.team.as_ref();
            team.is_some_and(|team| team.hub == HUB_AFTER)
        };
        world.wait_for(THERE, "L", is_taken).await;
        world.there.fail(|_| None);
        let calls = world.there.calls();
        let mut lost = Some(ActError::Unknown);
        world.here.fail(move |_| lost.take());
        world.change_here("X", waits_for_the_lead());
        until("a later request", || !world.here.mails().is_empty()).await;
        assert_eq!(world.there.calls(), calls, "{step}");
    }
}

fn of_the_hub_before(mut session: Value, more: Value) -> Value {
    session["owner"] = json!(BEFORE);
    for (key, value) in more.as_object().unwrap() {
        session[key] = value.clone();
    }
    session
}

impl World {
    async fn just_taken(of_lead: Value) -> World {
        let there = [
            of_the_hub_before(lead(json!({})), of_lead),
            of_the_hub_before(asking("W"), json!({})),
        ];
        let world = World::known(&[], &there).await;
        world.there.tell_hubs_apart();
        world.start_checking(&world.teams(true));
        world
    }

    fn come_over(&self, session: &str) {
        self.change_there(session, json!({"owner": "self"}));
    }

    fn told_there(&self) -> Vec<String> {
        let mails = self.there.mails().into_iter();
        mails.map(|(_, mail)| mail.id).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn a_hub_that_took_a_team_over_waits_until_its_members_came_too() {
    let world = World::just_taken(json!({})).await;
    until("an early try", || world.times("report W") > 0).await;
    tokio::time::sleep(RESEND_AFTER * 3).await;
    let asked = format!("mail L {ASKS}");
    assert_eq!(world.times(&asked), 0);
    world.come_over("W");
    until("a try", || world.times(&asked) > 0).await;
    tokio::time::sleep(RESEND_AFTER * 3).await;
    assert_eq!(world.told_there(), Vec::<String>::new());
    world.there.mail_is(ASKS, MailState::Read);
    world.come_over("L");
    until("the request", || !world.told_there().is_empty()).await;
    tokio::time::sleep(RESEND_AFTER * 3).await;
    assert_eq!(world.told_there(), [ASKS]);
    assert_eq!(world.times(ASKED_THE_USER), 0);
}

#[tokio::test(start_paused = true)]
async fn the_user_is_asked_once_the_worker_came_over() {
    let world = World::just_taken(json!({"state": "ended", "owner": null})).await;
    until("an early try", || world.times(ASKED_THE_USER) > 0).await;
    let early = world.times(ASKED_THE_USER);
    world.come_over("W");
    until("the user", || world.times(ASKED_THE_USER) > early).await;
}

#[tokio::test(start_paused = true)]
async fn an_outcome_waits_until_the_lead_came_over() {
    let world = World::just_taken(json!({})).await;
    world.come_over("W");
    let asked = format!("mail L {ASKS}");
    until("a try", || world.times(&asked) > 0).await;
    let closing = closed("answered", Some("Allow"), None);
    let seq = world.there.change("W", &asks(&[]));
    world.hubs.say(seq, "session.request_closed", "W", closing);
    world.say_there(seq, "W", asks(&[]));
    let answered = format!("mail L {ANSWERED}");
    until("a try", || world.times(&answered) > 0).await;
    world.come_over("L");
    until("the outcome", || world.told_there() == [ANSWERED]).await;
}

#[tokio::test(start_paused = true)]
async fn a_lead_is_not_done_while_the_user_is_asked_for_its_worker() {
    let world = World::known(&[lead(json!({})), worker("W")], &[]).await;
    let teams = world.teams(true);
    world.start_checking(&teams);
    world.change_here("W", waits_for_the_lead());
    world.next(ASKS).await;
    world.say_moved(ASKS, over("failed"));
    world.until_the_user_is_asked().await;
    let is_the_users = |seen: &crate::live::Seen| seen.session.asks[0].to == WaitsFor::User;
    world.wait_for(HERE, "W", is_the_users).await;
    let done = |again| hub_machines::push::SessionNotice {
        machine: None,
        session: "L".to_string(),
        title: "L".to_string(),
        kind: hub_machines::push::NoticeKind::Done,
        by_user: false,
        again,
        quota_until: None,
        for_worker: false,
    };
    assert_eq!(teams.notices.decide(done(false)).await, None);
    world.change_here("W", asks(&[]));
    assert_eq!(teams.notices.decide(done(true)).await, Some(done(true)));
}

#[tokio::test(start_paused = true)]
async fn an_old_event_only_ends_a_request_this_hub_has_handed_over() {
    let outcome = json!({"label": "Allow", "by": "user"});
    let mut told_before = worker("V");
    told_before["asks"] = passed_on(outcome.clone())["asks"].clone();
    let here = [lead(json!({})), worker("X")];
    let world = World::reporting(&here, &[told_before, asking("W")]).await;
    world.next(ASKS).await;
    let answered = || closed("answered", Some("Allow"), None);
    let kind = "session.request_closed";
    world.hubs.relay(false, 1, kind, "V", answered());
    world.hubs.relay(false, 2, kind, "W", answered());
    assert_eq!(world.outcome().await, (true, told(Some("Allow"))));
    world.after_another_request().await;
    assert_eq!(world.handed("V:0:answered:g1-q1"), []);
}
