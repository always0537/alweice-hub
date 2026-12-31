use hub_machines::push::{NoticeKind, SessionNotice};
use serde_json::{Value, json};

use super::*;
use crate::fake::{HERE, HUB_HERE, HUB_THERE, THERE, World, with};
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

struct Team {
    world: World,
    notices: Arc<Notices>,
}

impl Team {
    async fn read(here: &[Value], elsewhere: &[Value]) -> Team {
        let world = World::with(|side, other, hubs| {
            side.hold(here);
            other.hold(elsewhere);
            hubs.set_machine(true);
        });
        let read = |live: &LiveSessions| live.is_whole(HERE) && live.is_whole(THERE);
        world.wait("both lists", read).await;
        let notices = Arc::new(Notices {
            own: HUB_HERE.to_string(),
            live: world.live.clone(),
            follower: world.follower.clone(),
        });
        Team { world, notices }
    }

    async fn sends(&self, notice: SessionNotice) -> bool {
        let sent = self.notices.decide(notice.clone()).await;
        assert!(sent.is_none() || sent == Some(notice), "{sent:?}");
        sent.is_some()
    }
}

#[tokio::test(start_paused = true)]
async fn a_session_without_a_team_tells_what_it_told_before() {
    let team = Team::read(&[with("S", json!({}))], &[with("T", json!({}))]).await;
    for of in [
        notice("S", Done),
        there(notice("T", Done)),
        notice("X", Done),
    ] {
        assert!(team.sends(of.clone()).await);
        assert!(!team.sends(again(of.clone())).await);
        for kind in [NeedsYou, Failed] {
            assert!(team.sends(SessionNotice { kind, ..of.clone() }).await);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_worker_tells_only_what_the_user_waits_for() {
    let workers = [worker("W", json!({}))];
    let team = Team::read(&[lead(false), worker("H", json!({}))], &workers).await;
    for of in [notice("H", Done), there(notice("W", Done))] {
        assert!(!team.sends(of.clone()).await);
        assert!(team.sends(by_user(of.clone())).await);
        let kind = NeedsYou;
        assert!(team.sends(SessionNotice { kind, ..of }).await);
    }
}

#[tokio::test(start_paused = true)]
async fn a_worker_whose_lead_ended_tells_itself() {
    let ended = with("L", json!({"state": "ended"}));
    for here in [vec![ended], Vec::new()] {
        let team = Team::read(&here, &[worker("W", json!({}))]).await;
        let done = there(notice("W", Done));
        assert!(team.sends(done.clone()).await);
        assert!(!team.sends(again(done)).await);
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
        let team = Team::read(&[lead(false), worker("Q", quiet())], &there).await;
        let standing = team.notices.standing(&Place::new(HERE, "L"));
        let expected = Standing::Lead {
            team_goes_on: expected,
            is_held: false,
        };
        assert_eq!(standing, expected, "{more}");
    }
    let running = [worker("W", json!({"turnRunning": true}))];
    let team = Team::read(&[lead_of_hub(HUB_THERE, true)], &running).await;
    let standing = team.notices.standing(&Place::new(HERE, "L"));
    assert_eq!(standing, ALONE, "another Hub runs this team");
}

#[tokio::test(start_paused = true)]
async fn a_new_worker_counts_and_one_told_to_stop_does_not() {
    let running = worker("W", json!({"turnRunning": true}));
    let team = Team::read(&[lead(false), running], &[]).await;
    let goes_on = || match team.notices.standing(&Place::new(HERE, "L")) {
        Standing::Lead { team_goes_on, .. } => team_goes_on,
        Standing::Worker { .. } => panic!("the lead is a worker"),
    };
    assert!(goes_on());
    team.world.live.told_to_stop(&Place::new(HERE, "W"));
    assert!(!goes_on());
    let opened = Session::read(&worker("N", json!({}))).unwrap();
    team.world.live.opened(THERE, opened);
    assert!(goes_on());
    team.world.live.told_to_stop(&Place::new(THERE, "N"));
    assert!(!goes_on());
}
