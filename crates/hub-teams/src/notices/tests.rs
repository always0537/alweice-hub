use hub_machines::push::{NoticeKind, SessionNotice};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;
use crate::fake::{HERE, HUB_HERE, HUB_THERE, THERE, WITHIN, World, with};
use crate::live::LiveSessions;
use crate::session::Session;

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
    told: UnboundedReceiver<SessionNotice>,
    dir: tempfile::TempDir,
    closing: watch::Sender<bool>,
}

impl Ship {
    fn new(world: World) -> Ship {
        Ship::switched(true, world)
    }

    fn switched(is_on: bool, world: World) -> Ship {
        let dir = tempfile::tempdir().unwrap();
        let (tell, told) = unbounded_channel();
        let notices = Arc::new(Notices {
            is_on,
            own: HUB_HERE.to_string(),
            live: world.live.clone(),
            follower: world.follower.clone(),
            acting: world.acting.clone(),
            turns: Arc::default(),
            tell: Arc::new(move |notice| tell.send(notice).unwrap()),
            log: Log::new(dir.path()),
            leads: Mutex::default(),
            wake: Notify::new(),
        });
        Ship {
            world,
            notices,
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
    assert!(ship.notices.let_go().is_empty());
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
    assert!(ship.notices.let_go().is_empty(), "nobody knows how W does");

    ship.world.connect();
    let is_busy = |seen: &Seen| seen.is_online && seen.session.turn_running;
    ship.world.wait_for(THERE, "W", is_busy).await;
    assert!(ship.notices.let_go().is_empty());
    ship.world.disconnect();
    ship.world
        .wait_for(THERE, "W", |seen| !seen.is_online)
        .await;
    assert!(ship.notices.let_go().is_empty());
    ship.world.connect();
    ship.world
        .wait("the list", |live| live.is_whole(THERE))
        .await;
    assert!(ship.notices.let_go().is_empty());

    let done = json!({"turnRunning": false, "report": {"no": 2, "read": 1}});
    ship.world.change_there("W", done);
    ship.world
        .wait_for(THERE, "W", |seen| !seen.session.turn_running)
        .await;
    assert!(ship.notices.let_go().is_empty(), "its result is unread");
    ship.world.live.report_read(&Place::new(THERE, "W"), 2);
    assert_eq!(ship.notices.let_go(), [done_let_go()]);
    assert!(ship.notices.let_go().is_empty());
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
        assert!(ship.notices.let_go().is_empty(), "{state}");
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
        assert!(ship.notices.let_go().is_empty(), "{reason}");
        assert!(ship.sends(of).await, "{reason}");
        assert!(ship.notices.let_go().is_empty(), "{reason}");
        assert!(!ship.sends(done_let_go()).await, "{reason}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_turn_without_a_notice_lets_the_held_one_go() {
    let ship = after_a_turn_that_ended("interrupted").await;
    assert_eq!(ship.notices.let_go(), [done_let_go()]);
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
    while ship.world.here.calls().len() < 2 {
        tokio::task::yield_now().await;
    }
    ship.held(false).await;
    let held = |call: &String| call.contains(r#""held":true"#);
    let calls: Vec<bool> = ship.world.here.calls().iter().map(held).collect();
    assert_eq!(calls, [true, false]);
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
async fn a_hub_without_teams_does_not_say_it_was_a_limit() {
    let world = World::with(|here, _, _| here.hold(&[with("S", json!({}))]));
    let ship = Ship::switched(false, world);
    let told = ship.notices.decide(at_the_limit("S")).await;
    assert_eq!(told, Some(notice("S", Failed)));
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
        assert_eq!(ship.notices.let_go(), expected);
        if is_new {
            ship.world.disconnect();
            ship.world
                .wait_for(THERE, "L", |seen| !seen.is_online)
                .await;
            ship.world.connect();
            let is_read = |live: &LiveSessions| live.is_whole(THERE);
            ship.world.wait("the list", is_read).await;
            assert_eq!(ship.notices.let_go(), std::slice::from_ref(&away));
        }
    }
}
