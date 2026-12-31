use serde_json::{Value, json};

use super::*;
use crate::fake::{FakeHubs, FakeSide, HERE, HUB_HERE, HUB_THERE, THERE, World, with};

pub(super) struct Teams {
    pub world: World,
    pub changes: Arc<TeamChanges>,
    _dir: tempfile::TempDir,
}

pub(super) fn own() -> Hub {
    Hub {
        id: HUB_HERE.to_string(),
        machine: "OFFICE-PC".to_string(),
    }
}

impl Teams {
    pub(super) async fn new(here: &[Value], there: &[Value]) -> Teams {
        Teams::with(|side, other, hubs| {
            side.hold(here);
            other.hold(there);
            hubs.set_machine(true);
        })
        .await
    }

    pub(super) async fn with(before: impl FnOnce(&FakeSide, &FakeSide, &FakeHubs)) -> Teams {
        let world = World::with(before);
        let read = |live: &LiveSessions| {
            live.is_whole(HERE) && (live.is_whole(THERE) || !live.is_online(THERE))
        };
        world.wait("the lists", read).await;
        let dir = tempfile::tempdir().unwrap();
        let changes = Arc::new(TeamChanges {
            own: own(),
            live: world.live.clone(),
            hubs: world.hubs.clone(),
            acting: world.acting.clone(),
            follower: world.follower.clone(),
            turns: Arc::default(),
            log: Log::new(dir.path()),
            unfinished: Mutex::default(),
            unsure: Mutex::default(),
        });
        Teams {
            world,
            changes,
            _dir: dir,
        }
    }

    pub(super) fn seen(&self, place: &Place) -> Seen {
        self.world.live.get(place).expect("a session on the list")
    }

    pub(super) fn lead_of(&self, place: &Place) -> Option<String> {
        self.seen(place).session.lead.map(|lead| lead.session)
    }

    pub(super) fn team_of(&self, place: &Place) -> Option<Vec<String>> {
        let team = self.seen(place).session.team?;
        assert_eq!(team.hub, HUB_HERE);
        let elsewhere = team.elsewhere.into_iter();
        Some(elsewhere.map(|worker| worker.session).collect())
    }

    pub(super) fn changing_calls(&self) -> Vec<String> {
        let calls = [self.world.here.calls(), self.world.there.calls()].concat();
        let reads = |call: &String| call.starts_with("report");
        calls.into_iter().filter(|call| !reads(call)).collect()
    }

    pub(super) fn told(&self) -> Vec<(String, TeamMail)> {
        let there = self.world.there.take_mails();
        [self.world.here.take_mails(), there].concat()
    }
}

pub(super) fn here(id: &str) -> Place {
    Place::new(HERE, id)
}

pub(super) fn there(id: &str) -> Place {
    Place::new(THERE, id)
}

pub(super) fn worker(id: &str, lead: &str, more: Value) -> Value {
    let mut view = with(id, json!({"report": {"no": 3, "read": 3}}));
    let lead = json!({"session": lead, "hub": HUB_HERE, "title": lead, "machine": "OFFICE-PC"});
    view["lead"] = lead;
    for (key, value) in more.as_object().unwrap() {
        view[key] = value.clone();
    }
    view
}

pub(super) fn lead(id: &str, elsewhere: &[&str]) -> Value {
    let named =
        |id: &&str| json!({"session": id, "hub": HUB_THERE, "title": id, "machine": "dev-box"});
    let elsewhere: Vec<Value> = elsewhere.iter().map(named).collect();
    let team = json!({"hub": HUB_HERE, "held": true, "elsewhere": elsewhere});
    with(id, json!({ "team": team }))
}

pub(super) fn gone() -> ActError {
    ActError::refused("SESSION_NOT_FOUND", "Session not found.")
}
