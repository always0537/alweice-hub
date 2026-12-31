use std::sync::Mutex;

use hub_base::log::Log;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::timeout;

use super::*;
use crate::fake::{CAPACITY, HERE, HUB_HERE, HUB_THERE, THERE, WITHIN, World, view, with};

#[derive(Default)]
struct Noted {
    told: Mutex<Vec<String>>,
    times: watch::Sender<usize>,
}

impl Noted {
    fn note(&self, told: String) {
        self.told.lock().unwrap().push(told);
        self.times.send_modify(|times| *times += 1);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.told.lock().unwrap())
    }

    async fn next(&self) -> Vec<String> {
        let told = self.told.lock().unwrap().is_empty();
        if told {
            let mut times = self.times.subscribe();
            let noted = timeout(WITHIN, times.changed()).await;
            assert!(noted.is_ok(), "nothing was told");
        }
        self.take()
    }
}

impl Duties for Noted {
    fn result_unread(&self, lead: &Place, worker: &Place) {
        self.note(format!("{} unread by {}", worker.session, lead.session));
    }

    fn asks_the_lead(&self, lead: &Place, worker: &Place, asks: &[Ask]) {
        let asks: Vec<&str> = asks.iter().map(|ask| ask.request_id.as_str()).collect();
        self.note(format!("{} asks {} {asks:?}", worker.session, lead.session));
    }

    fn worker_gone(&self, lead: &Place, worker: &Member) {
        self.note(format!("{} gone from {}", worker.session, lead.session));
    }

    fn lead_gone(&self, worker: &Place, lead: &Member) {
        self.note(format!("{} lost {}", worker.session, lead.session));
    }

    fn mail_moved(&self, lead: &Place, status: &MailStatus) {
        self.note(format!("{} moved for {}", status.id, lead.session));
    }

    fn request_closed(&self, worker: &Place, closed: &RequestClosed, _is_new: bool) {
        self.note(format!(
            "{} of {} closed",
            closed.request_id, worker.session
        ));
    }
}

struct Teams {
    world: World,
    check: Arc<Check>,
    noted: Arc<Noted>,
    _dir: tempfile::TempDir,
    _closing: watch::Sender<bool>,
}

impl Teams {
    fn new(world: World) -> Teams {
        let dir = tempfile::tempdir().unwrap();
        let (closing, closing_rx) = watch::channel(false);
        let noted = Arc::new(Noted::default());
        let check = Arc::new(Check {
            own: Hub {
                id: HUB_HERE.to_string(),
                machine: "OFFICE-PC".to_string(),
            },
            live: world.live.clone(),
            hubs: world.hubs.clone(),
            acting: world.acting.clone(),
            follower: world.follower.clone(),
            turns: Arc::default(),
            duties: noted.clone(),
            log: Log::new(dir.path()),
            closing: closing_rx,
        });
        Teams {
            world,
            check,
            noted,
            _dir: dir,
            _closing: closing,
        }
    }

    async fn read(here: &[Value], there: &[Value]) -> Teams {
        Teams::new(World::known(here, there).await)
    }

    async fn named(&self, workers: &[&str]) {
        let place = Place::new(HERE, "L");
        let names = |live: &LiveSessions| {
            let team = live.get(&place).and_then(|seen| seen.session.team);
            let names = team.into_iter().flat_map(|team| team.elsewhere);
            names.map(|worker| worker.session).collect::<Vec<_>>()
        };
        self.world
            .wait("the names", |live| names(live) == workers)
            .await;
    }
}

fn worker(id: &str, more: Value) -> Value {
    let lead = json!({"session": "L", "hub": HUB_HERE, "title": "Ship", "machine": "OFFICE-PC"});
    let mut view = with(id, more);
    view["lead"] = lead;
    view
}

fn member(id: &str) -> Value {
    json!({"session": id, "hub": HUB_THERE, "title": "as it was named", "machine": "dev-box"})
}

fn lead_with(hub: &str, elsewhere: &[Value]) -> Value {
    let team = json!({"hub": hub, "held": true, "elsewhere": elsewhere});
    with("L", json!({ "team": team }))
}

fn unread() -> Value {
    json!({"report": {"no": 2, "read": 1}})
}

fn asking() -> Value {
    let ask = |id: &str, to: &str, outcome: Value| {
        json!({"requestId": id, "to": to, "by": null, "note": null, "request": {},
               "outcome": outcome})
    };
    json!({"asks": [
        ask("q1", "lead", Value::Null),
        ask("q2", "user", Value::Null),
        ask("q3", "lead", json!({"label": "Allow", "by": "user"})),
    ]})
}

#[tokio::test(start_paused = true)]
async fn what_a_team_needs_is_found_each_time() {
    let here = [
        lead_with(HUB_HERE, &[member("V")]),
        worker("W", unread()),
        worker("Q", json!({"report": {"no": 2, "read": 2}})),
        with("X", unread()),
    ];
    let teams = Teams::read(&here, &[worker("V", asking())]).await;
    for _ in 0..2 {
        teams.check.once();
        assert_eq!(teams.noted.take(), ["W unread by L", "V asks L [\"q1\"]"]);
    }
    assert_eq!(teams.world.here.calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn a_team_of_another_hub_is_left_alone() {
    let here = [
        lead_with(HUB_THERE, &[member("GONE")]),
        worker("W", unread()),
    ];
    let teams = Teams::read(&here, &[worker("V", asking())]).await;
    assert_eq!(teams.check.needs(), Needs::default());
}

#[tokio::test(start_paused = true)]
async fn a_worker_out_of_reach_is_left_for_later() {
    let here = [lead_with(HUB_HERE, &[])];
    let teams = Teams::read(&here, &[worker("V", unread())]).await;
    teams.world.disconnect();
    let away = |live: &LiveSessions| !live.is_online(THERE);
    teams.world.wait("the machine to go", away).await;
    assert_eq!(teams.check.needs(), Needs::default());
}

#[tokio::test(start_paused = true)]
async fn the_check_runs_at_the_start_and_whenever_it_may_matter() {
    let world = World::with(|here, there, _| {
        here.hold(&[lead_with(HUB_HERE, &[member("V")]), worker("W", unread())]);
        there.hold(&[worker("V", unread())]);
    });
    let teams = Teams::new(world);
    let (world, noted) = (&teams.world, &teams.noted);
    tokio::spawn(teams.check.clone().run());
    assert_eq!(noted.next().await, ["W unread by L"]);

    world.connect();
    let found = |told: Vec<String>| told.contains(&"V unread by L".to_string());
    while !found(noted.next().await) {}

    world.follower.caught_up().await;
    world.wait("the list", |live| live.is_whole(THERE)).await;
    tokio::task::yield_now().await;
    noted.take();
    world.change_here("W", json!({"report": {"no": 3, "read": 1}}));
    assert!(noted.next().await.contains(&"W unread by L".to_string()));

    world.follower.caught_up().await;
    noted.take();
    for _ in 0..=CAPACITY + 1 {
        world.hubs.say(1, "session.text", "V", json!({}));
    }
    while !found(noted.next().await) {}
}

#[tokio::test(start_paused = true)]
async fn a_worker_on_another_machine_is_added_to_the_names() {
    let here = [lead_with(HUB_HERE, &[member("V")]), worker("W", json!({}))];
    let there = [worker("V", json!({})), worker("U", json!({}))];
    let teams = Teams::read(&here, &there).await;
    teams.check.once();
    teams.named(&["V", "U"]).await;
    let added = json!({"session": "U", "hub": HUB_THERE, "title": "U", "machine": "dev-box"});
    let team = json!({"team": {"hub": HUB_HERE, "held": true, "elsewhere": [member("V"), added]}});
    assert_eq!(teams.world.here.calls(), [format!("set_team L {team}")]);

    teams.world.change_there("U", json!({"title": "renamed"}));
    teams
        .world
        .wait_for(THERE, "U", |seen| seen.session.title == "renamed")
        .await;
    assert_eq!(teams.check.needs().misnamed, []);
}

#[tokio::test(start_paused = true)]
async fn two_checks_at_once_add_a_worker_once() {
    let here = [lead_with(HUB_HERE, &[])];
    let teams = Teams::read(&here, &[worker("V", json!({}))]).await;
    let gate = teams.world.here.hold_the_calls();
    teams.check.once();
    teams.check.once();
    gate.add_permits(10);
    teams.named(&["V"]).await;
    let _all_done = teams.check.turns.turn("L").await;
    assert_eq!(teams.world.here.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_team_another_hub_took_is_not_tried_again() {
    let here = [lead_with(HUB_HERE, &[])];
    let teams = Teams::read(&here, &[worker("V", json!({}))]).await;
    teams.world.here.fail(|call| {
        let taken = ActError::refused("TEAM_TAKEN", "Another Hub runs this team now.");
        call.starts_with("set_team").then_some(taken)
    });
    teams.check.name_right(&Place::new(HERE, "L")).await;
    assert_eq!(teams.world.here.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_named_worker_is_gone_once_a_later_list_lacks_it() {
    let teams = Teams::read(&[view("L")], &[]).await;
    let world = &teams.world;
    let begun = *world.there.lists_begun().borrow();
    let gate = world.there.hold_the_calls();
    world.follower.read_again(THERE);
    let mut lists = world.there.lists_begun();
    lists.wait_for(|lists| *lists > begun).await.unwrap();
    let team = json!({"hub": HUB_HERE, "held": false, "elsewhere": [member("V")]});
    world.change_here("L", json!({ "team": team }));
    teams.named(&["V"]).await;
    let needs = teams.check.needs();
    assert_eq!(needs.gone, []);

    gate.add_permits(1);
    world.follower.caught_up().await;
    let place = (Place::new(HERE, "L"), Place::new(THERE, "V"));
    let since = |live: &LiveSessions| live.was_read_since_named(&place.0, &place.1);
    assert_eq!(since(&world.live), Some(false));
    assert_eq!(teams.check.needs().gone, []);

    teams.check.once();
    gate.add_permits(10);
    world
        .wait("a later list", |live| since(live) == Some(true))
        .await;
    teams.check.once();
    assert_eq!(teams.noted.take(), ["V gone from L"]);

    world.disconnect();
    world
        .wait("the machine to go", |live| !live.is_online(THERE))
        .await;
    assert_eq!(teams.check.needs().gone, []);
}

#[tokio::test(start_paused = true)]
async fn a_list_kept_from_before_does_not_make_a_worker_gone() {
    let world = World::with(|here, _, hubs| {
        here.hold(&[lead_with(HUB_HERE, &[member("V")])]);
        hubs.remember(THERE, &[view("T")]);
    });
    world.wait_for(HERE, "L", |_| true).await;
    let teams = Teams::new(world);
    assert_eq!(teams.check.needs(), Needs::default());
}

#[tokio::test(start_paused = true)]
async fn a_list_kept_from_before_does_not_take_a_worker_out() {
    let world = World::with(|here, _, hubs| {
        here.hold(&[lead_with(HUB_HERE, &[member("V")])]);
        hubs.remember(THERE, &[view("V")]);
    });
    let is_kept =
        |live: &LiveSessions| live.is_whole(HERE) && live.get(&Place::new(THERE, "V")).is_some();
    world.wait("the kept list", is_kept).await;
    let teams = Teams::new(world);
    assert_eq!(teams.check.needs().misnamed, []);
}
