use std::sync::Arc;
use std::time::Duration;

use axum::response::IntoResponse;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::*;
use crate::act::{MailState, MailStatus, RequestClosed};
use crate::changes::tests::{Teams, here, there, worker};
use crate::check::{Check, Duties, Hub, Needs};
use crate::fake::{FakeSide, HUB_HERE, HUB_THERE, THERE, WITHIN, own, view, with};
use crate::session::{Ask, Member};
use crate::sight::is_own;

const HUB_BEFORE: &str = "01HUA";
const BEFORE: &str = "the hub before";
const POLL: Duration = Duration::from_millis(10);

struct NoDuties;

impl Duties for NoDuties {
    fn result_unread(&self, _lead: &Place, _worker: &Place) {}

    fn asks_the_lead(&self, _lead: &Place, _worker: &Place, _asks: &[Ask]) {}

    fn worker_gone(&self, _lead: &Place, _worker: &Member) {}

    fn lead_gone(&self, _worker: &Place, _lead: &Member) {}

    fn mail_moved(&self, _lead: &Place, _status: &MailStatus) {}

    fn request_closed(&self, _worker: &Place, _closed: &RequestClosed, _is_new: bool) {}
}

fn a_worker(id: &str, more: Value) -> Value {
    let mut view = worker(id, "L", json!({"owner": BEFORE, "turnRunning": true}));
    view["lead"]["hub"] = json!(HUB_THERE);
    view["lead"]["machine"] = json!("dev-box");
    for (key, value) in more.as_object().unwrap() {
        view[key] = value.clone();
    }
    view
}

fn named(id: &str, hub: &str, machine: &str) -> Value {
    json!({"session": id, "hub": hub, "title": id, "machine": machine})
}

fn the_lead(elsewhere: &[Value]) -> Value {
    let team = json!({"hub": HUB_BEFORE, "held": true, "elsewhere": elsewhere});
    with("L", json!({"owner": BEFORE, "team": team}))
}

fn ended() -> Value {
    json!({"state": "ended", "owner": null, "turnRunning": false})
}

async fn a_team(of_w: Value) -> Teams {
    let v = named("V", HUB_HERE, "OFFICE-PC");
    let there_now = [
        the_lead(&[v]),
        a_worker("W", of_w),
        with("ALONE", json!({"owner": BEFORE})),
    ];
    known(&[a_worker("V", json!({}))], &there_now).await
}

fn hub_before() -> Hub {
    Hub {
        id: HUB_BEFORE.to_string(),
        machine: "HOME-PC".to_string(),
    }
}

async fn known(here: &[Value], there: &[Value]) -> Teams {
    let teams = Teams::new(here, there).await;
    teams.world.here.tell_hubs_apart();
    teams.world.there.tell_hubs_apart();
    teams
}

impl Teams {
    async fn take(&self, place: Place) -> Vec<Failed> {
        self.changes.take_over(&place, false).await.unwrap()
    }

    fn run_by(&self) -> String {
        self.seen(&there("L")).session.team.unwrap().hub
    }

    fn owner(&self, place: &Place) -> Option<String> {
        self.seen(place).session.owner
    }

    fn taken(&self) -> Vec<String> {
        let mut taken = self.changing_calls();
        taken.retain(|call| !call.starts_with("set_team"));
        taken.sort();
        taken
    }

    fn needs_of(&self, own: Hub) -> Needs {
        let check = Check {
            own,
            live: self.world.live.clone(),
            hubs: self.world.hubs.clone(),
            acting: self.world.acting.clone(),
            follower: self.world.follower.clone(),
            turns: self.changes.turns.clone(),
            duties: Arc::new(NoDuties),
            log: self.changes.log.clone(),
            closing: watch::channel(false).1,
        };
        check.needs()
    }
}

async fn until(what: &str, holds: impl Fn() -> bool) {
    let waiting = async {
        while !holds() {
            tokio::time::sleep(POLL).await;
        }
    };
    let waited = tokio::time::timeout(WITHIN, waiting).await;
    assert!(waited.is_ok(), "{what}");
}

fn is_called(side: &FakeSide, call: &str) -> bool {
    side.calls().iter().any(|made| made.starts_with(call))
}

fn unread(no: i64) -> Value {
    json!({"report": {"no": no, "read": no - 1}, "told": {"state": "done", "background": 0}})
}

#[tokio::test(start_paused = true)]
async fn the_whole_team_comes_over_whichever_member_is_asked_for() {
    for asked in [there("L"), there("W"), here("V")] {
        let teams = a_team(json!({})).await;
        assert_eq!(teams.take(asked).await, []);
        let team = teams.seen(&there("L")).session.team.unwrap();
        assert_eq!((team.hub.as_str(), team.held), (HUB_HERE, true));
        assert_eq!(team.elsewhere[0].session, "V");
        assert!(teams.world.there.calls()[0].starts_with("set_team L"));
        assert_eq!(teams.taken(), ["take_over L", "take_over V", "take_over W"]);
        for member in [there("L"), there("W"), here("V")] {
            assert_eq!(teams.owner(&member).as_deref(), Some("self"));
        }
        for working in [there("W"), here("V")] {
            assert!(teams.seen(&working).session.turn_running);
        }
        assert_eq!(teams.owner(&there("ALONE")).as_deref(), Some(BEFORE));
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_workers_need_goes_to_the_hub_that_took_over() {
    let teams = a_team(unread(4)).await;
    let there_now = &teams.world.there;
    there_now.answer_mail_with(MailState::Read);
    let needed = vec![(there("L"), there("W"))];
    assert_eq!(teams.needs_of(own()), Needs::default());
    assert_eq!(teams.needs_of(hub_before()).unread, needed);
    let now = teams.world.teams();
    teams.world.start_checking(&now);

    let gate = there_now.hold_the_calls();
    let take = async {
        let taken = now.changes.take_over(&there("L"), false).await;
        assert_eq!(taken, Ok(Vec::new()));
    };
    let let_it_ask_too_early = async {
        until("the team", || is_called(there_now, "set_team L")).await;
        gate.add_permits(1);
        until("an early try", || is_called(there_now, "report W")).await;
        assert!(!is_called(there_now, "take_over W"));
        gate.add_permits(1000);
    };
    tokio::join!(take, let_it_ask_too_early);
    until("the mark", || is_called(there_now, "read W 4")).await;
    let mails = there_now.mails();
    let mails: Vec<_> = mails.iter().map(|(to, mail)| (&**to, &*mail.id)).collect();
    assert_eq!(mails, [("L", "W:4:report")]);

    let ask = json!({"requestId": "q1", "to": "lead", "by": null, "note": null,
                     "request": {}, "outcome": null});
    teams.world.change_there("W", json!({ "asks": [ask] }));
    let asks = |seen: &Seen| !seen.session.asks.is_empty();
    teams.world.wait_for(THERE, "W", asks).await;
    assert_eq!(teams.needs_of(own()).asks[0].1, there("W"));
    assert_eq!(teams.needs_of(hub_before()), Needs::default());
    let launched = teams.changes.hubs.owners_on(THERE).await;
    assert!(is_own(&teams.seen(&there("W")), Some(&launched)));
}

#[tokio::test(start_paused = true)]
async fn the_hub_before_stops_in_the_middle_of_a_report() {
    for step in ["report W", "mail L W:4:report", "read W 4"] {
        let others = json!({"hub": HUB_BEFORE, "held": false, "elsewhere": []});
        let here_now = [
            with("M", json!({ "team": others })),
            worker("X", "M", json!({"report": {"no": 0, "read": 0}})),
        ];
        let there_now = [the_lead(&[]), a_worker("W", unread(4))];
        let world = Teams::new(&here_now, &there_now).await.world;
        world.here.answer_mail_with(MailState::Read);
        world.there.answer_mail_with(MailState::Read);
        let fails = move |call: &str| call.starts_with(step).then_some(ActError::Unknown);
        world.there.fail(fails);
        world.start_checking(&world.teams_of(hub_before()));
        until(step, || is_called(&world.there, step)).await;

        let mut taken = the_lead(&[])["team"].take();
        taken["hub"] = json!(HUB_HERE);
        world.change_there("L", json!({ "team": taken }));
        let is_taken = |seen: &Seen| seen.session.team.as_ref().unwrap().hub == HUB_HERE;
        world.wait_for(THERE, "L", is_taken).await;
        world.there.fail(|_| None);
        let calls = world.there.calls();

        let mut lost = Some(ActError::Unknown);
        world.here.fail(move |_| lost.take());
        world.change_here("X", unread(1));
        until("a later report", || is_called(&world.here, "read X 1")).await;
        assert_eq!(world.there.calls(), calls, "{step}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_member_that_ended_stays_ended() {
    let teams = a_team(ended()).await;
    assert_eq!(teams.take(there("L")).await, []);
    assert_eq!(teams.run_by(), HUB_HERE);
    assert_eq!(teams.taken(), ["take_over L", "take_over V"]);
    assert!(has_ended(&teams.seen(&there("W"))));
}

#[tokio::test(start_paused = true)]
async fn a_session_in_no_team_is_only_taken_over() {
    let teams = a_team(json!({})).await;
    assert_eq!(teams.take(there("ALONE")).await, []);
    assert_eq!(teams.changing_calls(), ["take_over ALONE"]);
    assert_eq!(teams.owner(&there("ALONE")).as_deref(), Some("self"));
    assert_eq!(teams.run_by(), HUB_BEFORE);

    let teams = known(&[], &[with("OLD", ended()), view("T")]).await;
    let failed = teams.take(there("OLD")).await;
    assert_eq!(failed[0].session, there("OLD"));
    assert_eq!(failed[0].message, "This session has ended.");
}

#[tokio::test(start_paused = true)]
async fn of_two_hubs_at_once_one_takes_the_team() {
    let there_now = [the_lead(&[]), a_worker("W", json!({}))];
    let teams = known(&[], &there_now).await;
    let other = teams.world.changes_of(Hub {
        id: "01HUX".to_string(),
        machine: "LAPTOP".to_string(),
    });
    let gate = teams.world.there.hold_the_calls();
    let let_both_write = async {
        while teams.world.there.calls().len() < 2 {
            tokio::time::sleep(POLL).await;
        }
        gate.add_permits(100);
    };
    let lead = there("L");
    let both = async {
        tokio::join!(
            teams.changes.take_over(&lead, false),
            other.take_over(&lead, false),
            let_both_write,
        )
    };
    let done = tokio::time::timeout(WITHIN, both).await;
    let (one, two, ()) = done.expect("both to write");
    let (won, lost): (Vec<_>, Vec<_>) = [one, two].into_iter().partition(Result::is_ok);
    assert_eq!(won, [Ok(Vec::new())]);
    let Err(NotTaken::Refused(lost)) = &lost[0] else {
        panic!("{lost:?}");
    };
    assert_eq!((lost.status.as_u16(), lost.code), (409, "TEAM_TAKEN"));
    assert_eq!(teams.taken(), ["take_over L", "take_over W"]);
}

#[tokio::test(start_paused = true)]
async fn a_member_that_fails_comes_over_the_next_time() {
    let teams = a_team(json!({})).await;
    let refused = ActError::refused("INTERNAL", "Something went wrong.");
    let fails = move |call: &str| (call == "take_over W").then(|| refused.clone());
    teams.world.there.fail(fails);
    let failed = teams.take(there("L")).await;
    assert_eq!(
        failed,
        [Failed::new(&there("W"), "W", "Something went wrong.")]
    );
    assert_eq!(teams.run_by(), HUB_HERE);
    assert_eq!(teams.owner(&here("V")).as_deref(), Some("self"));
    assert_eq!(teams.owner(&there("W")).as_deref(), Some(BEFORE));

    teams.world.there.fail(|_| None);
    assert_eq!(teams.take(there("L")).await, []);
    assert_eq!(teams.owner(&there("W")).as_deref(), Some("self"));
}

#[tokio::test(start_paused = true)]
async fn the_rest_is_left_to_a_hub_that_takes_the_team_meanwhile() {
    let teams = a_team(json!({})).await;
    let gate = teams.world.there.hold_the_calls();
    gate.add_permits(1);
    let lose_it = async {
        let taking = |calls: Vec<String>| calls.contains(&"take_over L".to_string());
        while !taking(teams.world.there.calls()) {
            tokio::time::sleep(POLL).await;
        }
        let team = json!({"hub": "01HUX", "held": false, "elsewhere": []});
        teams.world.change_there("L", json!({ "team": team }));
        gate.add_permits(100);
    };
    let both = async { tokio::join!(teams.take(there("L")), lose_it) };
    let done = tokio::time::timeout(WITHIN, both).await;
    let (failed, ()) = done.expect("the lead to be taken");
    let told: Vec<_> = failed.iter().map(|failed| &failed.message).collect();
    assert_eq!(told, [TAKEN, TAKEN]);
    assert_eq!(teams.taken(), ["take_over L"]);
}

async fn answer(refused: NotTaken) -> (u16, Value) {
    let r = refused.into_response();
    let status = r.status().as_u16();
    let body = axum::body::to_bytes(r.into_body(), usize::MAX).await;
    (status, serde_json::from_slice(&body.unwrap()).unwrap())
}

impl Teams {
    async fn refused(&self, place: Place) -> (u16, Value) {
        let refused = self.changes.take_over(&place, false).await.unwrap_err();
        assert_eq!(self.changing_calls(), Vec::<String>::new());
        answer(refused).await
    }

    async fn go_offline(&self) {
        self.world.disconnect();
        let away = |live: &crate::live::LiveSessions| !live.is_online(THERE);
        self.world.wait("the machine to go", away).await;
    }
}

fn unreachable(id: &str, machine: Value, name: &str) -> (u16, Value) {
    let message = format!("Can't take over: \"{id}\" is on {name}, which this Hub can't reach.");
    let away = json!({"session": {"machine": machine, "id": id}, "title": id, "machine": name});
    let error = json!({"code": "TEAM_UNREACHABLE", "message": message});
    (409, json!({"error": error, "unreachable": [away]}))
}

fn on_a_machine_not_known(id: &str) -> Value {
    named(id, "01HUQ", "old-box")
}

#[tokio::test(start_paused = true)]
async fn a_worker_on_a_machine_not_known_keeps_the_team_where_it_is() {
    let there_now = [
        the_lead(&[on_a_machine_not_known("Q")]),
        a_worker("W", json!({"report": {"no": 4, "read": 3}})),
    ];
    let teams = known(&[], &there_now).await;
    let expected = unreachable("Q", Value::Null, "old-box");
    for asked in ["L", "W"] {
        assert_eq!(teams.refused(there(asked)).await, expected);
    }
    assert_eq!(teams.run_by(), HUB_BEFORE);
    assert_eq!(
        teams.needs_of(hub_before()).unread,
        [(there("L"), there("W"))]
    );
}

#[tokio::test(start_paused = true)]
async fn an_ended_worker_on_a_machine_that_is_offline_keeps_it_too() {
    let v = named("V", HUB_THERE, "dev-box");
    let lead_here = json!({"lead": named("L", HUB_HERE, "OFFICE-PC")});
    let mut ended_v = a_worker("V", ended());
    ended_v["lead"] = lead_here["lead"].clone();
    let here_now = [the_lead(&[v]), a_worker("W", lead_here)];
    let teams = known(&here_now, &[ended_v]).await;
    teams.go_offline().await;
    let expected = unreachable("V", json!(THERE), "dev-box");
    for asked in [here("L"), here("W"), there("V")] {
        assert_eq!(teams.refused(asked).await, expected);
    }

    teams
        .world
        .change_here("L", json!({"team": the_lead(&[])["team"]}));
    teams.world.follower.caught_up().await;
    assert_eq!(teams.take(here("L")).await, []);
    assert_eq!(teams.taken(), ["take_over L", "take_over W"]);
}

#[tokio::test(start_paused = true)]
async fn every_member_out_of_reach_is_named() {
    let v = named("V", HUB_THERE, "dev-box");
    let the_lead = the_lead(&[v, on_a_machine_not_known("Q")]);
    let teams = known(&[the_lead], &[]).await;
    teams.go_offline().await;
    let (_, body) = teams.refused(here("L")).await;
    let message = "Can't take over: \"V\" is on dev-box and \"Q\" is on old-box, \
                   which this Hub can't reach.";
    assert_eq!(body["error"]["message"], message);
    assert_eq!(body["unreachable"].as_array().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_lead_out_of_reach_is_named_as_its_worker_knew_it() {
    let mut worker_here = a_worker("V", json!({}));
    let lead_there = the_lead(&[on_a_machine_not_known("Q")]);
    let teams = known(&[worker_here.clone()], &[lead_there]).await;
    teams.go_offline().await;
    let expected = unreachable("L", json!(THERE), "dev-box");
    assert_eq!(teams.refused(here("V")).await, expected);
    assert_eq!(teams.refused(there("L")).await, expected);

    worker_here["lead"] = on_a_machine_not_known("L");
    let teams = known(&[worker_here], &[]).await;
    let expected = unreachable("L", Value::Null, "old-box");
    assert_eq!(teams.refused(here("V")).await, expected);
}

#[tokio::test(start_paused = true)]
async fn a_worker_moved_out_can_be_out_of_reach() {
    let there_now = [
        the_lead(&[on_a_machine_not_known("Q")]),
        a_worker("W", json!({})),
    ];
    let teams = known(&[], &there_now).await;
    let team = the_lead(&[])["team"].take();
    teams.world.change_there("L", json!({ "team": team }));
    teams.world.follower.caught_up().await;
    assert_eq!(teams.take(there("W")).await, []);
    assert_eq!(teams.run_by(), HUB_HERE);
}

#[tokio::test(start_paused = true)]
async fn a_worker_whose_lead_is_gone_is_taken_over_alone() {
    let teams = known(&[], &[a_worker("W", json!({}))]).await;
    assert_eq!(teams.take(there("W")).await, []);
    assert_eq!(teams.changing_calls(), ["take_over W"]);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_taken_while_the_sessions_are_still_read() {
    let teams = a_team(json!({})).await;
    teams.world.live.not_whole(THERE);
    let (status, body) = teams.refused(here("V")).await;
    let why = "The sessions on dev-box are still being read. Try again.";
    assert_eq!((status, &body["error"]["message"]), (409, &json!(why)));
}

impl Teams {
    async fn take_and_resume(&self, place: Place) -> Vec<Failed> {
        self.changes.take_over(&place, true).await.unwrap()
    }
}

#[tokio::test(start_paused = true)]
async fn an_ended_member_is_resumed_once_its_team_is_here() {
    let teams = a_team(ended()).await;
    assert_eq!(teams.take_and_resume(there("W")).await, []);
    assert_eq!(teams.run_by(), HUB_HERE);
    let calls = teams.world.there.calls();
    assert!(calls[0].starts_with("set_team L"));
    assert_eq!(calls[1..], ["take_over L", "resume W"]);
    assert_eq!(teams.world.here.calls(), ["take_over V"]);
    let w = teams.seen(&there("W"));
    assert!(!has_ended(&w));
    assert_eq!(w.session.owner.as_deref(), Some("self"));
}

#[tokio::test(start_paused = true)]
async fn nothing_is_resumed_while_a_member_is_out_of_reach() {
    let there_now = [
        the_lead(&[on_a_machine_not_known("Q")]),
        a_worker("W", ended()),
    ];
    let teams = known(&[], &there_now).await;
    let refused = teams.changes.take_over(&there("W"), true).await;
    let expected = unreachable("Q", Value::Null, "old-box");
    assert_eq!(answer(refused.unwrap_err()).await, expected);
    assert_eq!(teams.changing_calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn a_member_that_cannot_be_resumed_is_told_and_the_team_is_here() {
    let teams = a_team(ended()).await;
    let refused = ActError::refused("AGENT_START_FAILED", "The agent did not start.");
    let fails = move |call: &str| (call == "resume W").then(|| refused.clone());
    teams.world.there.fail(fails);
    let failed = teams.take_and_resume(there("W")).await;
    let expected = Failed::new(&there("W"), "W", "The agent did not start.");
    assert_eq!(failed, [expected]);
    assert_eq!(teams.run_by(), HUB_HERE);
    assert_eq!(teams.owner(&there("L")).as_deref(), Some("self"));
}

#[tokio::test(start_paused = true)]
async fn what_runs_is_not_resumed_and_what_is_in_no_team_only_resumes() {
    let teams = a_team(json!({})).await;
    assert_eq!(teams.take_and_resume(there("W")).await, []);
    assert_eq!(teams.taken(), ["take_over L", "take_over V", "take_over W"]);

    let teams = known(&[], &[with("OLD", ended())]).await;
    assert_eq!(teams.take_and_resume(there("OLD")).await, []);
    assert_eq!(teams.changing_calls(), ["resume OLD"]);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_resumed_once_another_hub_took_the_team_meanwhile() {
    let teams = a_team(ended()).await;
    let there_now = &teams.world.there;
    let gate = there_now.hold_the_calls();
    gate.add_permits(1);
    let lose_it = async {
        until("the lead", || is_called(there_now, "take_over L")).await;
        let team = json!({"hub": "01HUX", "held": false, "elsewhere": []});
        teams.world.change_there("L", json!({ "team": team }));
        gate.add_permits(100);
    };
    let (failed, ()) = tokio::join!(teams.take_and_resume(there("W")), lose_it);
    let expected = [here("V"), there("W")].map(|place| Failed::new(&place, &place.session, TAKEN));
    assert_eq!(failed, expected);
    assert_eq!(teams.taken(), ["take_over L"]);
}
