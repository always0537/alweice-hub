use hub_live::tool::ToolOutcome;
use hub_machines::push::{NoticeKind, SessionNotice};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;

use super::*;
use crate::act::ActError;
use crate::changes::{TeamChanges, duties};
use crate::check::Hub;
use crate::fake::{HERE, HUB_HERE, HUB_THERE, THERE, WITHIN, World, with};
use crate::live::LiveSessions;
use crate::session::Session;
use crate::state::Inner;

use NoticeKind::{Done, Failed, NeedsYou};

fn notice(id: &str, kind: NoticeKind) -> SessionNotice {
    SessionNotice {
        machine: None,
        session: id.to_string(),
        title: id.to_string(),
        kind,
        by_user: false,
        again: false,
        quota_until: None,
        for_worker: false,
    }
}

fn by_user(notice: SessionNotice) -> SessionNotice {
    SessionNotice {
        by_user: true,
        ..notice
    }
}

fn again(notice: SessionNotice) -> SessionNotice {
    SessionNotice {
        again: true,
        ..notice
    }
}

fn there(notice: SessionNotice) -> SessionNotice {
    SessionNotice {
        machine: Some(THERE.to_string()),
        ..notice
    }
}

#[test]
fn the_first_row_that_fits_decides() {
    let worker = Standing::Worker { has_lead: true };
    let left = Standing::Worker { has_lead: false };
    let lead = |team_goes_on, is_held| Standing::Lead {
        team_goes_on,
        is_held,
    };
    let of = |kind| notice("S", kind);
    for (standing, notice, expected) in [
        (worker, of(NeedsYou), Ruling::Send),
        (left, of(Done), Ruling::Send),
        (left, of(Failed), Ruling::Send),
        (left, again(of(Done)), Ruling::Drop),
        (worker, by_user(of(Done)), Ruling::Send),
        (worker, by_user(of(Failed)), Ruling::Send),
        (worker, again(by_user(of(Done))), Ruling::Drop),
        (worker, of(Done), Ruling::Drop),
        (worker, of(Failed), Ruling::Drop),
        (lead(true, false), of(Done), Ruling::Hold),
        (lead(true, true), again(by_user(of(Done))), Ruling::Hold),
        (lead(false, false), again(of(Done)), Ruling::Drop),
        (lead(false, true), again(of(Done)), Ruling::Send),
        (lead(false, false), of(Done), Ruling::Send),
        (lead(true, true), of(NeedsYou), Ruling::Send),
        (lead(true, true), of(Failed), Ruling::Send),
    ] {
        let ruling = rule(&notice, standing);
        assert_eq!(ruling, expected, "{standing:?} {notice:?}");
    }
}

fn worker(id: &str, more: Value) -> Value {
    let lead = json!({"session": "L", "hub": HUB_HERE, "title": "Ship", "machine": "OFFICE-PC"});
    let mut view = with(id, more);
    view["lead"] = lead;
    view
}

fn lead_of_hub(hub: &str, held: bool) -> Value {
    let team = json!({"hub": hub, "held": held, "elsewhere": []});
    with("L", json!({ "team": team }))
}

fn lead(held: bool) -> Value {
    lead_of_hub(HUB_HERE, held)
}

fn quiet() -> Value {
    json!({"report": {"no": 2, "read": 2}})
}

struct Ship {
    world: World,
    notices: Arc<Notices>,
    changes: Arc<TeamChanges>,
    teams: Arc<Inner>,
    told: UnboundedReceiver<SessionNotice>,
    dir: tempfile::TempDir,
    closing: watch::Sender<bool>,
}

impl Ship {
    fn new(world: World) -> Ship {
        let dir = tempfile::tempdir().unwrap();
        let (tell, told) = unbounded_channel();
        let teams = world.teams();
        let changes = teams.changes.clone();
        let notices = Arc::new(Notices {
            own: HUB_HERE.to_string(),
            live: world.live.clone(),
            follower: world.follower.clone(),
            acting: world.acting.clone(),
            turns: changes.turns.clone(),
            tell: Arc::new(move |notice| tell.send(notice).unwrap()),
            log: Log::new(dir.path()),
            leads: Mutex::default(),
            wake: Notify::new(),
        });
        Ship {
            world,
            notices,
            changes,
            teams,
            told,
            dir,
            closing: watch::Sender::new(false),
        }
    }

    async fn read(here: &[Value], elsewhere: &[Value]) -> Ship {
        let world = World::with(|side, other, hubs| {
            side.hold(here);
            other.hold(elsewhere);
            hubs.set_machine(true);
        });
        let read = |live: &LiveSessions| live.is_whole(HERE) && live.is_whole(THERE);
        world.wait("both lists", read).await;
        Ship::new(world)
    }

    fn start(&self) {
        let running = self.notices.clone().run(self.closing.subscribe());
        tokio::spawn(running);
    }

    fn let_go(&self) -> Vec<SessionNotice> {
        let everyone = self.world.live.all().into_iter();
        everyone
            .filter_map(|seen| self.notices.let_go_of(&seen.place))
            .collect()
    }

    fn goes_on(&self) -> bool {
        workers_of(&self.world.live.all(), "L").any(goes_on)
    }

    async fn held(&self, held: bool) {
        self.world
            .wait_for(HERE, "L", |seen| {
                seen.session
                    .team
                    .as_ref()
                    .is_some_and(|team| team.held == held)
            })
            .await;
    }

    async fn turn(&self, id: &str, running: bool) {
        let change = json!({"turnRunning": running});
        self.world.change_here(id, change);
        self.world
            .wait_for(HERE, id, |seen| seen.session.turn_running == running)
            .await;
    }

    async fn next(&mut self) -> SessionNotice {
        let told = tokio::time::timeout(WITHIN, self.told.recv()).await;
        told.expect("nothing was let go").unwrap()
    }

    async fn sends(&self, notice: SessionNotice) -> bool {
        let sent = self.notices.decide(notice.clone()).await;
        assert!(sent.is_none() || sent == Some(notice), "{sent:?}");
        sent.is_some()
    }
}

#[tokio::test(start_paused = true)]
async fn a_session_without_a_team_tells_what_it_told_before() {
    let ship = Ship::read(&[with("S", json!({}))], &[with("T", json!({}))]).await;
    for of in [
        notice("S", Done),
        there(notice("T", Done)),
        notice("X", Done),
    ] {
        assert!(ship.sends(of.clone()).await);
        assert!(!ship.sends(again(of.clone())).await);
        for kind in [NeedsYou, Failed] {
            assert!(ship.sends(SessionNotice { kind, ..of.clone() }).await);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_worker_tells_only_what_the_user_waits_for() {
    let workers = [worker("W", json!({}))];
    let ship = Ship::read(&[lead(false), worker("H", json!({}))], &workers).await;
    for of in [notice("H", Done), there(notice("W", Done))] {
        assert!(!ship.sends(of.clone()).await);
        assert!(ship.sends(by_user(of.clone())).await);
        let kind = NeedsYou;
        assert!(ship.sends(SessionNotice { kind, ..of }).await);
    }
}

#[tokio::test(start_paused = true)]
async fn a_worker_whose_lead_ended_tells_itself() {
    let ended = with("L", json!({"state": "ended"}));
    for here in [vec![ended], Vec::new()] {
        let ship = Ship::read(&here, &[worker("W", json!({}))]).await;
        let done = there(notice("W", Done));
        assert!(ship.sends(done.clone()).await);
        assert!(!ship.sends(again(done)).await);
    }
}

#[tokio::test(start_paused = true)]
async fn a_team_goes_on_while_a_worker_has_something_to_do_or_to_say() {
    let ask = |outcome: Value| {
        json!({"asks": [{"requestId": "q1", "to": "user", "by": null, "note": null,
                         "request": {}, "outcome": outcome}]})
    };
    let ended = |no: i64| json!({"state": "ended", "report": {"no": no, "read": 2}});
    let background = json!({"background": [{"kind": "command"}]});
    for (more, expected) in [
        (json!({"turnRunning": true}), true),
        (json!({"report": {"no": 3, "read": 2}}), true),
        (ask(Value::Null), true),
        (ended(3), true),
        (ask(json!({"label": "Allow", "by": "user"})), false),
        (ended(2), false),
        (quiet(), false),
        (background, false),
    ] {
        let there = [worker("W", more.clone())];
        let ship = Ship::read(&[lead(false), worker("Q", quiet())], &there).await;
        assert_eq!(ship.goes_on(), expected, "{more}");
        assert_eq!(ship.sends(notice("L", Done)).await, !expected, "{more}");
    }
    let running = [worker("W", json!({"turnRunning": true}))];
    let ship = Ship::read(&[lead_of_hub(HUB_THERE, true)], &running).await;
    let sent = ship.sends(notice("L", Done)).await;
    assert!(sent, "another Hub runs this team");
}

#[derive(Debug, PartialEq, Eq)]
enum Is {
    Working,
    WaitingForTheUser,
    Quiet,
}

fn now(ship: &Ship, place: &Place) -> Is {
    let seen = ship.world.live.get(place).unwrap();
    match (seen.is_still_working(), seen.waits_for_user()) {
        (true, false) => Is::Working,
        (false, true) => Is::WaitingForTheUser,
        (false, false) => Is::Quiet,
        (true, true) => panic!("both at once: {seen:?}"),
    }
}

fn asks(to: &str, outcome: &Value) -> Value {
    json!({"turnRunning": true, "state": "waiting",
           "asks": [{"requestId": "q1", "to": to, "by": null, "note": null, "request": {},
                     "outcome": outcome}]})
}

#[tokio::test(start_paused = true)]
async fn one_that_works_is_told_from_one_that_waits_for_the_user() {
    let unread = |mut more: Value| {
        more["report"] = json!({"no": 3, "read": 2});
        more
    };
    let ended = |mut more: Value| {
        more["state"] = json!("ended");
        more
    };
    let answered = json!({"label": "Allow", "by": "user"});
    let background = json!({"background": [{"kind": "command"}, {"kind": "scheduled"}]});
    for (more, expected) in [
        (unread(json!({})), Is::Working),
        (unread(ended(json!({}))), Is::Working),
        (unread(asks("user", &Value::Null)), Is::Working),
        (ended(asks("user", &Value::Null)), Is::Quiet),
        (ended(asks("lead", &Value::Null)), Is::Quiet),
        (asks("lead", &Value::Null), Is::Working),
        (asks("user", &Value::Null), Is::WaitingForTheUser),
        (asks("user", &answered), Is::Working),
        (json!({"turnRunning": true}), Is::Working),
        (quiet(), Is::Quiet),
        (background, Is::Quiet),
    ] {
        let ship = Ship::read(&[lead(false), worker("W", more.clone())], &[]).await;
        assert_eq!(now(&ship, &Place::new(HERE, "W")), expected, "{more}");
    }
    let waiting = with("S", json!({"state": "waiting", "turnRunning": true}));
    let running = with("R", json!({"turnRunning": true}));
    let ship = Ship::read(&[waiting, running], &[]).await;
    let waits = now(&ship, &Place::new(HERE, "S"));
    assert_eq!(waits, Is::WaitingForTheUser);
    assert_eq!(now(&ship, &Place::new(HERE, "R")), Is::Working);
}

#[tokio::test(start_paused = true)]
async fn a_new_worker_works_and_one_told_to_stop_neither_works_nor_waits() {
    let waiting = worker("W", asks("user", &Value::Null));
    let ship = Ship::read(&[lead(false), waiting], &[]).await;
    let (asking, new) = (Place::new(HERE, "W"), Place::new(THERE, "N"));
    ship.world.live.told_to_stop(&asking);
    assert_eq!(now(&ship, &asking), Is::Quiet);
    let opened = Session::read(&worker("N", json!({}))).unwrap();
    ship.world.live.opened(THERE, opened);
    assert_eq!(now(&ship, &new), Is::Working);
}

#[tokio::test(start_paused = true)]
async fn a_new_worker_counts_and_one_told_to_stop_does_not() {
    let running = worker("W", json!({"turnRunning": true}));
    let ship = Ship::read(&[lead(false), running], &[]).await;
    assert!(ship.goes_on());
    ship.world.live.told_to_stop(&Place::new(HERE, "W"));
    assert!(!ship.goes_on());
    let opened = Session::read(&worker("N", json!({}))).unwrap();
    ship.world.live.opened(THERE, opened);
    assert!(ship.goes_on());
    ship.world.live.told_to_stop(&Place::new(THERE, "N"));
    assert!(!ship.goes_on());
}

fn busy() -> Value {
    json!({"turnRunning": true, "report": {"no": 1, "read": 1}})
}

fn done_let_go() -> SessionNotice {
    again(notice("L", Done))
}

#[tokio::test(start_paused = true)]
async fn a_done_is_held_until_the_last_worker_is_done_and_told_once() {
    let workers = [worker("W", busy()), worker("V", busy())];
    let ship = Ship::read(&[&[lead(false)][..], &workers].concat(), &[]).await;
    ship.start();
    assert!(!ship.sends(notice("L", Done)).await);
    ship.held(true).await;
    for (id, is_last) in [("W", false), ("V", true)] {
        ship.world.change_here(id, quiet());
        ship.turn("L", true).await;
        ship.turn(id, false).await;
        assert_eq!(ship.sends(done_let_go()).await, is_last, "{id}");
        ship.turn("L", false).await;
        ship.held(!is_last).await;
    }
    assert!(!ship.sends(done_let_go()).await);
    assert!(ship.told.is_empty());
}

#[tokio::test(start_paused = true)]
async fn what_the_lead_asks_goes_out_while_its_team_goes_on() {
    for kind in [NeedsYou, Failed] {
        let ship = Ship::read(&[lead(false), worker("W", busy())], &[]).await;
        ship.start();
        assert!(!ship.sends(notice("L", Done)).await);
        ship.held(true).await;
        assert!(ship.sends(notice("L", kind)).await);
        ship.held(false).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_held_done_goes_out_when_the_last_worker_is_ended() {
    let mut ship = Ship::read(&[lead(false)], &[worker("W", busy())]).await;
    ship.start();
    assert!(!ship.sends(notice("L", Done)).await);
    ship.held(true).await;
    let place = Place::new(THERE, "W");
    ship.world.acting.end(&place).await.unwrap();
    let told = ship.next().await;
    assert_eq!(told, done_let_go());
    assert!(ship.sends(told).await);
    ship.held(false).await;
    assert!(ship.let_go().is_empty());
    assert!(ship.told.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_done_held_before_a_restart_waits_for_a_machine_that_is_away() {
    let world = World::with(|here, there, hubs| {
        here.hold(&[lead(true)]);
        there.hold(&[worker("W", busy())]);
        let before = json!({"report": {"no": 1, "read": 1}});
        hubs.remember(THERE, &[worker("W", before)]);
    });
    world.wait_for(HERE, "L", |_| true).await;
    let ship = Ship::new(world);
    assert!(ship.let_go().is_empty(), "nobody knows how W does");

    ship.world.connect();
    let is_busy = |seen: &Seen| seen.is_online && seen.session.turn_running;
    ship.world.wait_for(THERE, "W", is_busy).await;
    assert!(ship.let_go().is_empty());
    ship.world.disconnect();
    ship.world
        .wait_for(THERE, "W", |seen| !seen.is_online)
        .await;
    assert!(ship.let_go().is_empty());
    ship.world.connect();
    ship.world
        .wait("the list", |live| live.is_whole(THERE))
        .await;
    assert!(ship.let_go().is_empty());

    let done = json!({"turnRunning": false, "report": {"no": 2, "read": 1}});
    ship.world.change_there("W", done);
    ship.world
        .wait_for(THERE, "W", |seen| !seen.session.turn_running)
        .await;
    assert!(ship.let_go().is_empty(), "its result is unread");
    ship.world.live.report_read(&Place::new(THERE, "W"), 2);
    assert_eq!(ship.let_go(), [done_let_go()]);
    assert!(ship.let_go().is_empty());
    assert!(ship.sends(done_let_go()).await);
    assert!(!ship.sends(done_let_go()).await);
}

#[tokio::test(start_paused = true)]
async fn background_work_holds_nothing_and_its_result_is_told_again() {
    let background = json!({"background": [{"kind": "command"}], "report": {"no": 1, "read": 1}});
    let ship = Ship::read(&[lead(false), worker("W", background)], &[]).await;
    assert!(ship.sends(notice("L", Done)).await);

    ship.turn("W", true).await;
    ship.world
        .change_here("W", json!({"report": {"no": 2, "read": 1}}));
    ship.turn("W", false).await;
    assert!(ship.goes_on());
    ship.world.live.report_read(&Place::new(HERE, "W"), 2);
    ship.turn("L", true).await;
    ship.turn("L", false).await;
    assert!(ship.sends(notice("L", Done)).await);
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_is_not_idle_lets_nothing_go() {
    let there = [worker("W", quiet())];
    for (state, turn_running) in [("running", true), ("waiting", false), ("ended", false)] {
        let mut lead = lead(true);
        lead["state"] = json!(state);
        lead["turnRunning"] = json!(turn_running);
        let ship = Ship::read(&[lead], &there).await;
        assert!(ship.let_go().is_empty(), "{state}");
    }
}

async fn after_a_turn_that_ended(reason: &str) -> Ship {
    let ship = Ship::read(&[lead(true), worker("W", quiet())], &[]).await;
    ship.turn("L", true).await;
    ship.world
        .say_here("session.turn_ended", "L", json!({"reason": reason}));
    ship.turn("L", false).await;
    ship
}

#[tokio::test(start_paused = true)]
async fn the_notice_of_a_turn_stands_for_the_held_one() {
    let done = notice("L", Done);
    for (reason, of) in [
        ("done", done.clone()),
        ("done", again(done)),
        ("error", notice("L", Failed)),
    ] {
        let ship = after_a_turn_that_ended(reason).await;
        assert!(ship.let_go().is_empty(), "{reason}");
        assert!(ship.sends(of).await, "{reason}");
        assert!(ship.let_go().is_empty(), "{reason}");
        assert!(!ship.sends(done_let_go()).await, "{reason}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_turn_without_a_notice_lets_the_held_one_go() {
    let ship = after_a_turn_that_ended("interrupted").await;
    assert_eq!(ship.let_go(), [done_let_go()]);
    assert!(ship.sends(done_let_go()).await);
    assert!(!ship.sends(done_let_go()).await);
}

#[tokio::test(start_paused = true)]
async fn a_hold_that_was_not_written_still_holds_and_is_written_later() {
    let ship = Ship::read(&[lead(false), worker("W", busy())], &[]).await;
    ship.start();
    let mut times = 0;
    ship.world.here.fail(move |call| {
        times += usize::from(call.starts_with("set_team"));
        let offline = ActError::Offline {
            machine: "OFFICE-PC".to_string(),
        };
        (call.starts_with("set_team") && times == 1).then_some(offline)
    });
    assert!(!ship.sends(notice("L", Done)).await);
    let log = ship.dir.path().join("logs").join("core.log");
    while !std::fs::read_to_string(&log).is_ok_and(|log| log.contains("session L")) {
        tokio::task::yield_now().await;
    }
    ship.turn("L", true).await;
    ship.held(true).await;
    ship.turn("W", false).await;
    assert!(ship.sends(done_let_go()).await);
    ship.held(false).await;
}

#[tokio::test(start_paused = true)]
async fn a_done_let_go_while_the_hold_is_written_is_not_held_after_all() {
    let ship = Ship::read(&[lead(false), worker("W", busy())], &[]).await;
    ship.start();
    let gate = ship.world.here.hold_the_calls();
    assert!(!ship.sends(notice("L", Done)).await);
    while ship.world.here.calls().is_empty() {
        tokio::task::yield_now().await;
    }
    ship.turn("W", false).await;
    assert!(ship.sends(notice("L", NeedsYou)).await);
    gate.add_permits(100);
    ship.has_written(&[true, false]).await;
    ship.held(false).await;
    ship.soon().await;
    assert!(ship.told.is_empty());
}

const RESET: i64 = 9000;

fn at_the_limit(id: &str) -> SessionNotice {
    SessionNotice {
        quota_until: Some(RESET),
        ..notice(id, Failed)
    }
}

async fn pause(world: &World, agent: &str) {
    let paused = json!({"until": RESET, "spending": false});
    let data = json!({"agentId": agent, "paused": paused});
    world.bus.publish("agent.quota", None, data);
    let is_paused = |live: &LiveSessions| live.paused(HERE, agent).is_some();
    world.wait("the pause", is_paused).await;
}

fn with_agent(mut view: Value, agent: &str) -> Value {
    view["agentId"] = json!(agent);
    view
}

#[tokio::test(start_paused = true)]
async fn a_team_at_its_limit_tells_once_as_its_lead() {
    let here = [lead(true), worker("W", busy())];
    let ship = Ship::read(&here, &[worker("V", busy())]).await;
    pause(&ship.world, "A1").await;
    let away = SessionNotice {
        title: "V's title".to_string(),
        ..there(at_the_limit("V"))
    };
    let told = ship.notices.decide(away).await;
    assert_eq!(told, Some(at_the_limit("L")));
    let a_second_later = SessionNotice {
        quota_until: Some(RESET + 1),
        ..at_the_limit("L")
    };
    for same in [at_the_limit("W"), at_the_limit("L"), a_second_later] {
        assert_eq!(ship.notices.decide(same).await, None);
    }
    let later = SessionNotice {
        quota_until: Some(RESET + 3600),
        ..at_the_limit("L")
    };
    let told = ship.notices.decide(later.clone()).await;
    assert_eq!(told, Some(later));
    ship.held(true).await;
}

#[tokio::test(start_paused = true)]
async fn a_worker_at_a_limit_its_lead_does_not_have_is_quiet() {
    let here = [lead(false), with_agent(worker("W", busy()), "A2")];
    let ship = Ship::read(&here, &[]).await;
    pause(&ship.world, "A2").await;
    assert_eq!(ship.notices.decide(at_the_limit("W")).await, None);
}

#[tokio::test(start_paused = true)]
async fn a_session_without_a_team_tells_each_limit() {
    let ship = Ship::read(&[with("S", json!({}))], &[]).await;
    pause(&ship.world, "A1").await;
    for _ in 0..2 {
        let told = ship.notices.decide(at_the_limit("S")).await;
        assert_eq!(told, Some(at_the_limit("S")));
    }
}

#[tokio::test(start_paused = true)]
async fn a_turn_whose_notice_will_not_come_does_not_keep_the_held_one() {
    let ended = json!({"reason": "done"});
    let away = there(done_let_go());
    for is_new in [false, true] {
        let ship = Ship::read(&[], &[lead(true), worker("W", quiet())]).await;
        let hubs = &ship.world.hubs;
        hubs.relay(is_new, 9, "session.turn_ended", "L", ended.clone());
        ship.world.follower.caught_up().await;
        let expected = if is_new { vec![] } else { vec![away.clone()] };
        assert_eq!(ship.let_go(), expected);
        if is_new {
            ship.world.disconnect();
            ship.world
                .wait_for(THERE, "L", |seen| !seen.is_online)
                .await;
            ship.world.connect();
            let is_read = |live: &LiveSessions| live.is_whole(THERE);
            ship.world.wait("the list", is_read).await;
            assert_eq!(ship.let_go(), std::slice::from_ref(&away));
        }
    }
}

fn lead_naming(worker: &str) -> Value {
    let mut lead = lead(true);
    lead["team"]["elsewhere"] = json!([{"session": worker, "hub": HUB_THERE, "title": worker,
                                        "machine": "dev-box"}]);
    lead
}

#[derive(Debug, Clone, Copy)]
enum Leaves {
    RemovedHere,
    RemovedThere,
    MovedOut,
}

async fn after_the_last_worker(leaves: Leaves) -> Ship {
    let last = [worker("W", busy())];
    let ship = match leaves {
        Leaves::RemovedThere => Ship::read(&[lead_naming("W")], &last).await,
        Leaves::RemovedHere | Leaves::MovedOut => {
            Ship::read(&[&[lead(true)][..], &last].concat(), &[]).await
        }
    };
    assert!(ship.let_go().is_empty(), "W still works");
    match leaves {
        Leaves::RemovedHere => {
            ship.world.here.hold(&[lead(true)]);
            ship.world.say_here("session.removed", "W", json!({}));
            ship.world.change_here("L", json!({ "team": null }));
        }
        Leaves::RemovedThere => {
            ship.world.live.removed(&Place::new(THERE, "W"));
            let team = ship.world.live.get(&Place::new(HERE, "L"));
            let team = team.unwrap().session.team.unwrap();
            let duties = duties(
                &ship.changes,
                &ship.teams.decisions,
                &ship.closing.subscribe(),
            );
            duties.worker_gone(&Place::new(HERE, "L"), &team.elsewhere[0]);
        }
        Leaves::MovedOut => {
            let place = Place::new(HERE, "W");
            let moved = ship.changes.clone().move_session(&place, None).await;
            assert_eq!(moved.unwrap(), []);
        }
    }
    ship.world
        .wait_for(HERE, "L", |seen| seen.session.team.is_none())
        .await;
    ship
}

const WAYS: [Leaves; 3] = [Leaves::RemovedHere, Leaves::RemovedThere, Leaves::MovedOut];

#[tokio::test(start_paused = true)]
async fn a_held_done_goes_out_once_when_the_last_worker_leaves() {
    for leaves in WAYS {
        let mut ship = after_the_last_worker(leaves).await;
        ship.start();
        let told = ship.next().await;
        assert_eq!(told, done_let_go(), "{leaves:?}");
        assert!(ship.sends(told).await, "{leaves:?}");
        ship.turn("L", true).await;
        assert!(!ship.sends(done_let_go()).await, "{leaves:?}");
        ship.turn("L", false).await;
        assert!(ship.let_go().is_empty() && ship.told.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn the_turn_that_hears_of_the_last_worker_tells_the_held_done() {
    for leaves in WAYS {
        let ship = after_the_last_worker(leaves).await;
        ship.turn("L", true).await;
        ship.start();
        assert!(ship.sends(done_let_go()).await, "{leaves:?}");
        assert!(!ship.sends(done_let_go()).await, "{leaves:?}");
        ship.turn("L", false).await;
        assert!(ship.let_go().is_empty() && ship.told.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_hold_goes_over_to_the_next_team() {
    let ship = after_the_last_worker(Leaves::MovedOut).await;
    ship.turn("L", true).await;
    ship.start();
    let team = lead(false)["team"].clone();
    ship.world.change_here("W", worker("W", busy()));
    ship.world.change_here("L", json!({ "team": team }));
    ship.held(true).await;
    assert!(!ship.sends(done_let_go()).await);
}

#[tokio::test(start_paused = true)]
async fn a_done_let_go_does_not_come_back_with_the_team() {
    let ship = Ship::read(&[lead(true)], &[]).await;
    assert_eq!(ship.let_go(), [done_let_go()]);
    ship.world.change_here("L", json!({ "team": null }));
    ship.world
        .wait_for(HERE, "L", |seen| seen.session.team.is_none())
        .await;
    assert!(ship.notices.to_settle().is_empty());
    assert!(ship.let_go().is_empty());
    assert!(ship.sends(done_let_go()).await);
    assert!(!ship.sends(done_let_go()).await);
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_becomes_a_worker_tells_no_held_done() {
    a_lead_becomes_a_worker(false).await;
}

#[tokio::test(start_paused = true)]
async fn a_lead_whose_turn_ends_while_it_moves_tells_no_done() {
    a_lead_becomes_a_worker(true).await;
}

async fn a_lead_becomes_a_worker(own_turn_ends: bool) {
    let here = [lead(true), worker("W", busy()), with("M", json!({}))];
    let ship = Ship::read(&here, &[]).await;
    ship.world.wait_for(HERE, "M", |_| true).await;
    let (changes, turns) = (ship.changes.clone(), ship.notices.turns.clone());
    let gate = ship.world.here.hold_the_calls();
    let (moved, to) = (Place::new(HERE, "L"), Place::new(HERE, "M"));
    let moving = tokio::spawn({
        let (changes, moved, to) = (changes.clone(), moved.clone(), to.clone());
        async move { changes.move_session(&moved, Some(&to)).await }
    });
    if own_turn_ends {
        ship.turn("L", true).await;
    }
    ship.start();
    let of_l = |call: &String| call == "report L";
    while !ship.world.here.calls().iter().any(of_l) {
        if gate.available_permits() == 0 {
            gate.add_permits(1);
        }
        tokio::task::yield_now().await;
    }
    assert!(!ship.goes_on(), "its worker has left already");
    if own_turn_ends {
        let ended = json!({"reason": "done"});
        ship.world.say_here("session.turn_ended", "L", ended);
        assert!(!ship.sends(notice("L", Done)).await);
        ship.turn("L", false).await;
    }
    for _ in 0..20 {
        ship.world.follower.caught_up().await;
        tokio::task::yield_now().await;
    }
    assert!(ship.told.is_empty());
    gate.add_permits(100);
    assert_eq!(moving.await.unwrap().unwrap(), []);
    let _settled = turns.turn("L").await;
    assert!(ship.told.is_empty());
    let now = ship.world.live.get(&moved).unwrap();
    let its_lead = now.session.lead.map(|lead| lead.session);
    assert_eq!((its_lead.as_deref(), now.session.team), (Some("M"), None));
    assert!(!ship.sends(done_let_go()).await);
    assert!(!ship.sends(notice("L", Done)).await);

    assert_eq!(changes.move_session(&moved, None).await.unwrap(), []);
    assert!(ship.let_go().is_empty() && ship.told.is_empty());
    assert!(!ship.sends(done_let_go()).await);
}

#[tokio::test(start_paused = true)]
async fn a_list_from_before_does_not_bring_a_told_hold_back() {
    let theirs = [lead(true), with("X", json!({}))];
    let ship = Ship::read(&[], &theirs).await;
    let begun = *ship.world.there.lists_begun().borrow();
    let gate = ship.world.there.hold_the_calls();
    ship.world.follower.read_again(THERE);
    let mut lists = ship.world.there.lists_begun();
    lists.wait_for(|lists| *lists > begun).await.unwrap();
    ship.world.change_there("L", json!({ "team": null }));
    let no_team = |seen: &Seen| seen.session.team.is_none();
    ship.world.wait_for(THERE, "L", no_team).await;
    let done = there(done_let_go());
    assert_eq!(ship.let_go(), std::slice::from_ref(&done));
    assert!(ship.sends(done.clone()).await);
    assert!(ship.notices.to_settle().is_empty());

    gate.add_permits(10);
    let l = Place::new(THERE, "L");
    let since = *ship.world.there.lists_begun().borrow();
    ship.world.follower.read_again(THERE);
    lists.wait_for(|lists| *lists > since).await.unwrap();
    ship.world.follower.caught_up().await;
    assert_eq!(ship.world.live.get(&l).unwrap().lost_hold, None);
    assert!(ship.let_go().is_empty());
    assert!(!ship.sends(done).await);
}

#[tokio::test(start_paused = true)]
async fn a_done_during_a_change_of_the_team_waits_and_one_told_before_does_not() {
    for (of, told_later) in [
        (notice("L", Done), vec![done_let_go()]),
        (done_let_go(), vec![]),
    ] {
        let ship = Ship::read(&[lead(false), worker("W", quiet())], &[]).await;
        let changing = ship.notices.turns.turn("L").await;
        assert!(!ship.sends(of).await);
        drop(changing);
        assert_eq!(ship.let_go(), told_later);
    }
}

impl Ship {
    fn written(&self) -> Vec<bool> {
        let calls = self.world.here.calls().into_iter();
        let written = calls.filter(|call| call.starts_with("set_team"));
        written
            .map(|call| call.contains(r#""held":true"#))
            .collect()
    }

    async fn has_written(&self, expected: &[bool]) {
        let waiting = async {
            while self.written() != expected {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        let waited = tokio::time::timeout(WITHIN, waiting).await;
        assert!(waited.is_ok(), "{:?}", self.written());
    }

    async fn soon(&self) {
        for _ in 0..30 {
            self.world.follower.caught_up().await;
            tokio::task::yield_now().await;
        }
    }

    async fn called(&self, what: &str) {
        let waiting = async {
            while !self.has_called(what) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        let waited = tokio::time::timeout(WITHIN, waiting).await;
        assert!(waited.is_ok(), "{what}: {:?}", self.world.here.calls());
    }

    fn has_called(&self, what: &str) -> bool {
        let calls = self.world.here.calls();
        calls.iter().any(|call| call.starts_with(what))
    }

    async fn end_turn(&self, own: SessionNotice) -> bool {
        let ended = json!({"reason": "done"});
        self.world.say_here("session.turn_ended", "L", ended);
        let sent = self.sends(own).await;
        self.turn("L", false).await;
        sent
    }

    async fn tells_once(&mut self) {
        let told = self.next().await;
        assert_eq!(told, done_let_go());
        assert!(self.sends(told).await);
        self.soon().await;
        assert!(self.told.is_empty());
    }
}

fn reported() -> Value {
    json!({"turnRunning": false, "report": {"no": 2, "read": 1},
           "told": {"state": "done", "background": 0, "reply": null, "userSaid": []}})
}

async fn with_a_report_handed_over() -> Ship {
    let ship = Ship::read(&[lead(true), worker("W", busy())], &[]).await;
    ship.start();
    ship.world.start_checking(&ship.teams);
    ship.world.change_here("W", reported());
    ship.called("mail L W:2:report").await;
    ship
}

fn say_read(ship: &Ship) {
    let read = json!({"id": "W:2:report", "state": "read"});
    ship.world.say_here("session.team_mail", "L", read);
}

#[tokio::test(start_paused = true)]
async fn a_report_marked_before_the_turn_of_the_lead_is_over_tells_once() {
    let ship = with_a_report_handed_over().await;
    say_read(&ship);
    ship.called("read W 2").await;
    ship.soon().await;
    assert!(!ship.goes_on());
    assert!(ship.told.is_empty(), "the lead is about to act on it");
    ship.turn("L", true).await;
    ship.soon().await;
    assert!(ship.end_turn(done_let_go()).await);
    ship.held(false).await;
    ship.soon().await;
    assert!(ship.told.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_report_marked_after_the_turn_of_the_lead_is_over_tells_once() {
    let mut ship = with_a_report_handed_over().await;
    let lost = |call: &str| call.starts_with("read").then_some(ActError::Unknown);
    ship.world.here.fail(lost);
    say_read(&ship);
    ship.called("read W 2").await;
    ship.turn("L", true).await;
    assert!(!ship.end_turn(done_let_go()).await);
    ship.soon().await;
    assert!(ship.told.is_empty());
    ship.world.here.fail(|_| None);
    ship.tells_once().await;
}

fn opening_one(ship: &Ship) -> JoinHandle<ToolOutcome> {
    let teams = ship.teams.clone();
    tokio::spawn(async move { teams.create_worker("L", &json!({"task": "the task"})).await })
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_is_being_opened_holds_the_done() {
    let mut ship = Ship::read(&[with("L", json!({}))], &[]).await;
    ship.start();
    let gate = ship.world.here.hold_the_calls();
    let opening = opening_one(&ship);
    ship.called("create").await;
    assert!(!ship.sends(notice("L", Done)).await, "before it is listed");
    let added = worker("W-local", json!({}));
    ship.world.say_here("session.added", "W-local", added);
    ship.soon().await;
    assert!(ship.told.is_empty(), "listed, but not begun");
    gate.add_permits(1000);
    let ToolOutcome::Ok(_) = opening.await.unwrap() else {
        panic!("it did not open");
    };
    ship.held(true).await;
    ship.soon().await;
    assert!(ship.told.is_empty(), "opened, but not begun");

    ship.world.change_here("W-local", busy());
    ship.world.change_here("W-local", quiet());
    ship.turn("W-local", false).await;
    ship.tells_once().await;
    ship.held(false).await;
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_did_not_open_lets_the_done_go() {
    let mut ship = Ship::read(&[with("L", json!({}))], &[]).await;
    ship.start();
    let gate = ship.world.here.hold_the_calls();
    let refused = |call: &str| {
        let refused = ActError::refused("AGENT_ERROR", "No.");
        call.starts_with("create").then_some(refused)
    };
    ship.world.here.fail(refused);
    let opening = opening_one(&ship);
    ship.called("create").await;
    assert!(!ship.sends(notice("L", Done)).await);
    ship.soon().await;
    assert!(ship.told.is_empty());
    gate.add_permits(1000);
    let ToolOutcome::Err(_) = opening.await.unwrap() else {
        panic!("it opened");
    };
    ship.tells_once().await;
}

#[tokio::test(start_paused = true)]
async fn a_done_while_the_team_is_written_is_told_once_it_is() {
    for by_the_check in [true, false] {
        let mut ship = Ship::read(&[lead(false)], &[worker("V", quiet())]).await;
        ship.start();
        let gate = ship.world.here.hold_the_calls();
        if by_the_check {
            ship.world.start_checking(&ship.teams);
        } else {
            let changes = ship.changes.clone();
            let (of, worker) = (Place::new(HERE, "L"), Place::new(THERE, "V"));
            tokio::spawn(async move { changes.take_in(&of, &worker).await });
        }
        ship.called("set_team").await;
        assert!(!ship.sends(notice("L", Done)).await);
        ship.soon().await;
        assert!(ship.told.is_empty());
        gate.add_permits(1000);
        ship.tells_once().await;
        ship.held(false).await;
    }
}

#[tokio::test(start_paused = true)]
async fn only_a_mail_read_just_now_keeps_the_held_done() {
    for is_new in [false, true] {
        let ship = Ship::read(&[], &[lead(true), worker("W", quiet())]).await;
        let read = json!({"id": "W:2:report", "state": "read"});
        let hubs = &ship.world.hubs;
        hubs.relay(is_new, 9, "session.team_mail", "L", read);
        ship.world.follower.caught_up().await;
        assert_eq!(ship.let_go().is_empty(), is_new);
    }
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_just_read_its_mail_goes_on() {
    let ship = Ship::read(&[lead(false), worker("W", quiet())], &[]).await;
    let read = json!({"id": "01MAIL", "state": "read"});
    ship.world.say_here("session.team_mail", "W", read);
    assert!(!ship.sends(notice("L", Done)).await);
}

#[tokio::test(start_paused = true)]
async fn a_done_held_while_the_last_one_is_noted_as_told_is_told_later() {
    let mut ship = Ship::read(&[lead(true), worker("W", quiet())], &[]).await;
    let gate = ship.world.here.hold_the_calls();
    ship.turn("L", true).await;
    ship.start();
    assert!(ship.sends(notice("L", Done)).await);
    ship.called("set_team").await;
    ship.turn("W", true).await;
    assert!(!ship.sends(done_let_go()).await);
    ship.turn("L", false).await;
    ship.soon().await;
    gate.add_permits(1000);
    ship.has_written(&[false, true]).await;
    ship.held(true).await;
    assert!(ship.told.is_empty());
    ship.turn("W", false).await;
    ship.tells_once().await;
}

#[tokio::test(start_paused = true)]
async fn a_hold_whose_answer_was_lost_does_not_come_back() {
    let ship = Ship::read(&[lead(false), worker("W", busy())], &[]).await;
    let gate = ship.world.here.hold_the_calls();
    let side = ship.world.here.clone();
    ship.world.here.fail(move |call| {
        let is_hold = call.starts_with("set_team") && call.contains(r#""held":true"#);
        is_hold.then(|| {
            side.change("L", &json!({ "team": lead(true)["team"] }));
            ActError::Unknown
        })
    });
    ship.start();
    assert!(!ship.sends(notice("L", Done)).await);
    gate.add_permits(2);
    let log = ship.dir.path().join("logs").join("core.log");
    while !std::fs::read_to_string(&log).is_ok_and(|log| log.contains("session L")) {
        tokio::task::yield_now().await;
    }
    assert!(ship.sends(notice("L", NeedsYou)).await);
    ship.soon().await;
    gate.add_permits(1000);
    ship.has_written(&[true, true, false]).await;
    ship.held(false).await;
    ship.turn("W", false).await;
    ship.soon().await;
    assert!(ship.told.is_empty());
}

const HUB_BEFORE: &str = "01HUA";

struct OneHub {
    changes: Arc<TeamChanges>,
    notices: Arc<Notices>,
    told: UnboundedReceiver<SessionNotice>,
}

impl OneHub {
    fn new(ship: &Ship, id: &str) -> OneHub {
        let own = Hub {
            id: id.to_string(),
            machine: "HOME-PC".to_string(),
        };
        let changes = ship.world.changes_of(own);
        let (tell, told) = unbounded_channel();
        let notices = Arc::new(Notices {
            own: id.to_string(),
            live: ship.world.live.clone(),
            follower: ship.world.follower.clone(),
            acting: ship.world.acting.clone(),
            turns: changes.turns.clone(),
            tell: Arc::new(move |notice| tell.send(notice).unwrap()),
            log: Log::new(ship.dir.path()),
            leads: Mutex::default(),
            wake: Notify::new(),
        });
        tokio::spawn(notices.clone().run(ship.closing.subscribe()));
        OneHub {
            changes,
            notices,
            told,
        }
    }

    async fn sends(&self, notice: SessionNotice) -> bool {
        self.notices.decide(notice).await.is_some()
    }
}

async fn a_team_of_another_hub() -> Ship {
    let more = json!({"owner": "the hub before", "turnRunning": true});
    let mut lead = with("L", more);
    lead["team"] = lead_of_hub(HUB_BEFORE, false)["team"].take();
    let ship = Ship::read(&[], &[lead, worker("W", busy())]).await;
    ship.world.there.tell_hubs_apart();
    ship
}

async fn there_is(ship: &Ship, id: &str, holds: impl Fn(&Seen) -> bool) {
    ship.world.wait_for(THERE, id, holds).await;
}

fn the_turn_ends_there(ship: &Ship) {
    let hubs = &ship.world.hubs;
    let seq = ship.world.there.change("L", &json!({}));
    hubs.say(seq, "session.turn_ended", "L", json!({"reason": "done"}));
}

async fn idle_there(ship: &Ship) {
    let idle = json!({"turnRunning": false});
    ship.world.change_there("L", idle);
    there_is(ship, "L", |seen| !seen.session.turn_running).await;
}

fn is_held(seen: &Seen) -> bool {
    seen.session.team.as_ref().is_some_and(|team| team.held)
}

#[tokio::test(start_paused = true)]
async fn a_done_held_by_another_hub_is_told_once_by_the_one_that_took_over() {
    for lead_runs_again in [false, true] {
        let ship = a_team_of_another_hub().await;
        let mut before = OneHub::new(&ship, HUB_BEFORE);
        let mut now = OneHub::new(&ship, HUB_HERE);
        the_turn_ends_there(&ship);
        assert!(!before.sends(there(notice("L", Done))).await);
        idle_there(&ship).await;
        there_is(&ship, "L", is_held).await;

        let place = Place::new(THERE, "L");
        let taken = now.changes.take_over(&place, false).await;
        assert!(matches!(taken, Ok(failed) if failed.is_empty()));
        let is_here = |seen: &Seen| seen.session.team.as_ref().unwrap().hub == HUB_HERE;
        there_is(&ship, "L", |seen| is_here(seen) && is_held(seen)).await;
        ship.soon().await;
        assert!(now.told.is_empty(), "W still works");

        if lead_runs_again {
            let running = json!({"turnRunning": true});
            ship.world.change_there("L", running);
            there_is(&ship, "L", |seen| seen.session.turn_running).await;
        }
        ship.world.change_there("W", quiet());
        ship.world.change_there("W", json!({"turnRunning": false}));
        there_is(&ship, "W", |seen| !seen.session.turn_running).await;
        let done = there(done_let_go());
        if lead_runs_again {
            the_turn_ends_there(&ship);
            assert!(now.sends(done.clone()).await);
            idle_there(&ship).await;
        } else {
            let told = tokio::time::timeout(WITHIN, now.told.recv()).await;
            assert_eq!(told.expect("nothing was let go").unwrap(), done);
            assert!(now.sends(done.clone()).await);
        }
        there_is(&ship, "L", |seen| !is_held(seen)).await;
        ship.soon().await;
        assert!(!now.sends(done).await);
        assert!(now.told.try_recv().is_err() && before.told.try_recv().is_err());
    }
}

#[tokio::test(start_paused = true)]
async fn a_hub_that_gets_a_team_back_does_not_tell_what_it_held_before() {
    let ship = a_team_of_another_hub().await;
    let mut before = OneHub::new(&ship, HUB_BEFORE);
    let lost = |call: &str| call.starts_with("set_team").then_some(ActError::Unknown);
    ship.world.there.fail(lost);
    assert!(!before.sends(there(notice("L", Done))).await);
    ship.soon().await;
    let run_by = |hub: &str| json!({"team": {"hub": hub, "held": false, "elsewhere": []}});
    for hub in [HUB_HERE, HUB_BEFORE] {
        ship.world.change_there("L", run_by(hub));
        let is_run = |seen: &Seen| seen.session.team.as_ref().unwrap().hub == hub;
        there_is(&ship, "L", is_run).await;
        ship.soon().await;
    }
    ship.world.there.fail(|_| None);
    idle_there(&ship).await;
    ship.world.change_there("W", quiet());
    ship.world.change_there("W", json!({"turnRunning": false}));
    there_is(&ship, "W", |seen| !seen.session.turn_running).await;
    ship.soon().await;
    assert!(before.told.try_recv().is_err());
}
