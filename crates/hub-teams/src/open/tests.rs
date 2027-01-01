use hub_machines::messages::Sight;

use super::*;
use crate::act::TeamMail;
use crate::check::TEAM_TAKEN;
use crate::fake::{HERE, HUB_HERE, HUB_THERE, THERE, World, agent, with};
use crate::live::LiveSessions;
use crate::session::Team;
use crate::sight::TeamSight;

const ENOUGH: &str =
    "It has started. You will get a report when it stops; you do not need to check.";

struct Teams {
    world: World,
    inner: Arc<Inner>,
}

fn lead() -> Value {
    with(
        "L",
        json!({"title": "Ship", "agentName": "Boss", "cwd": "D:\\repo"}),
    )
}

fn lead_member() -> Value {
    json!({"session": "L", "hub": HUB_HERE, "title": "Ship", "machine": "OFFICE-PC"})
}

impl Teams {
    async fn of(here: &[Value], there: &[Value]) -> Teams {
        let world = World::known(here, there).await;
        let inner = world.teams();
        Teams { world, inner }
    }

    async fn call(&self, by: &str, args: Value) -> Result<String, String> {
        let sight = TeamSight(Arc::downgrade(&self.inner));
        match sight.call(by, "create_worker", &args).await {
            Some(ToolOutcome::Ok(text)) => Ok(text),
            Some(ToolOutcome::Err(text)) => Err(text),
            other => panic!("{other:?}"),
        }
    }

    async fn refused(&self, by: &str, args: Value) -> String {
        let why = self.call(by, args).await.unwrap_err();
        assert_eq!(self.world.here.opened(), []);
        assert_eq!(self.world.there.opened(), []);
        why
    }

    fn team(&self) -> Option<Team> {
        let lead = self.world.live.get(&Place::new(HERE, "L"));
        lead.unwrap().session.team
    }
}

fn started(id: &str) -> Result<String, String> {
    Ok(format!("{{\"session\":\"{id}\"}}\n{ENOUGH}"))
}

fn unknown_first(times: usize, what: &'static str) -> impl FnMut(&str) -> Option<ActError> {
    let mut left = times;
    move |call| {
        let fails = call.starts_with(what) && left > 0;
        left -= usize::from(fails);
        fails.then_some(ActError::Unknown)
    }
}

#[tokio::test(start_paused = true)]
async fn a_task_alone_is_enough() {
    let teams = Teams::of(&[lead()], &[]).await;
    let agents = [agent("A0", "Other"), agent("A1", "Work")];
    teams.world.here.have_agents(&agents, Some("A1"));
    let told = teams.call("L", json!({"task": "Fix the tests"})).await;
    assert_eq!(told, started("W-local"));
    let opened = teams.world.here.opened().remove(0);
    let peer = json!({"session": "L", "title": "Ship", "agent": "Boss", "machine": "OFFICE-PC"});
    let mut of_worker = lead_member();
    of_worker["agent"] = json!("Boss");
    assert_eq!(
        json!(opened),
        json!({"id": opened.id.to_string(), "agentId": "A1", "cwd": "D:\\repo",
               "lead": of_worker, "task": {"from": peer, "text": "Fix the tests"},
               "title": null, "model": null})
    );
    let own = Team {
        hub: HUB_HERE.to_string(),
        held: false,
        elsewhere: Vec::new(),
    };
    assert_eq!(teams.team(), Some(own));
}

#[tokio::test(start_paused = true)]
async fn what_is_named_is_taken_and_a_worker_elsewhere_is_named() {
    let teams = Teams::of(&[lead()], &[]).await;
    let agents = [agent("A1", "Work"), agent("A2", "Home")];
    teams.world.there.have_agents(&agents, Some("A1"));
    let args = json!({"task": "Fix", "machine": "DEV-box", "agent": "home", "folder": "/srv/x",
                      "title": "Tests", "model": "big"});
    assert_eq!(teams.call("L", args).await, started("W-m1"));
    let opened = teams.world.there.opened().remove(0);
    let texts = (opened.title.as_deref(), opened.model.as_deref());
    assert_eq!((&*opened.agent_id, &*opened.cwd), ("A2", "/srv/x"));
    assert_eq!(texts, (Some("Tests"), Some("big")));
    let team = teams.team().unwrap();
    let worker = json!({"session": "W-m1", "hub": HUB_THERE, "title": "Tests",
                        "machine": "dev-box"});
    assert_eq!(json!(team.elsewhere), json!([worker]));
}

#[tokio::test(start_paused = true)]
async fn a_worker_opens_one_for_its_lead() {
    let worker = with("W", json!({"title": "Tests", "lead": lead_member()}));
    let teams = Teams::of(&[lead()], &[worker]).await;
    let told = teams.call("W", json!({"task": "Look at the logs"})).await;
    assert_eq!(told, started("W-m1"));
    let opened = teams.world.there.opened().remove(0);
    assert_eq!(json!(opened.lead.member), lead_member());
    assert_eq!(opened.lead.agent, "Boss");
    let by = json!({"session": "W", "title": "Tests", "agent": "Work", "machine": "dev-box"});
    assert_eq!(json!(opened.task.from), by);
    assert_eq!(opened.cwd, "/srv");
    assert_eq!(teams.team().unwrap().elsewhere[0].session, "W-m1");
}

#[tokio::test(start_paused = true)]
async fn what_cannot_be_opened_says_why() {
    let teams = Teams::of(&[lead()], &[]).await;
    let twins = [agent("A1", "Work"), agent("A2", "WORK")];
    teams.world.there.have_agents(&twins, None);
    let long = "a".repeat(MAX_TEXT + 1);
    let there = |more: Value| {
        let mut args = json!({"task": "Fix", "machine": "dev-box", "folder": "/srv"});
        for (key, value) in more.as_object().unwrap() {
            args[key] = value.clone();
        }
        args
    };
    for (args, why) in [
        (json!({}), "\"task\" must say what the worker is to do."),
        (
            json!({"task": " "}),
            "\"task\" must say what the worker is to do.",
        ),
        (json!({"task": 1}), "\"task\" must be a string."),
        (
            json!({ "task": long }),
            "\"task\" is too long (64 KB at most).",
        ),
        (
            json!({"task": "Fix", "title": long}),
            "\"title\" is too long (64 KB at most).",
        ),
        (
            there(json!({"folder": null})),
            "Say which folder on dev-box.",
        ),
        (
            there(json!({"machine": "mars"})),
            "There is no machine named \"mars\". There are: OFFICE-PC, dev-box.",
        ),
        (
            there(json!({"agent": "Home"})),
            "There is no agent named \"Home\" on dev-box. It has: Work, WORK.",
        ),
        (
            there(json!({"agent": "Work"})),
            "More than one agent on dev-box is named \"Work\". It has: Work, WORK.",
        ),
        (
            there(json!({})),
            "dev-box has no default agent. Say which one of these: Work, WORK.",
        ),
    ] {
        assert_eq!(teams.refused("L", args).await, why);
    }
    teams.world.hubs.set_machine(false);
    let why = teams.refused("L", there(json!({}))).await;
    assert_eq!(why, "dev-box is offline.");
    assert_eq!(teams.team(), None);
}

#[tokio::test(start_paused = true)]
async fn what_the_machine_refuses_is_told_as_it_says_it() {
    for (code, why) in [
        ("CWD_NOT_FOUND", "D:\\nope doesn't exist or isn't a folder."),
        (
            "UNKNOWN_MODEL",
            "Unknown model \"huge\". This agent has: big, small.",
        ),
    ] {
        let teams = Teams::of(&[lead()], &[]).await;
        teams.world.here.fail(move |call| {
            let refused = ActError::refused(code, why);
            call.starts_with("create").then_some(refused)
        });
        assert_eq!(teams.refused("L", json!({"task": "Fix"})).await, why);
        assert_eq!(teams.team(), None);
    }
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_cannot_be_taken_in_is_removed() {
    let teams = Teams::of(&[lead()], &[]).await;
    teams.world.here.fail(|call| {
        let taken = ActError::refused("TEAM_TAKEN", TAKEN);
        call.starts_with("set_team").then_some(taken)
    });
    let told = teams.call("L", json!({"task": "Fix"})).await;
    assert_eq!(told, Err(TAKEN.to_string()));
    let calls = teams.world.here.calls();
    let undoing = &calls[calls.len() - 2..];
    assert_eq!(
        undoing,
        ["set_lead W-local {\"lead\":null}", "remove W-local"]
    );
    assert!(teams.world.live.get(&Place::new(HERE, "W-local")).is_none());
}

#[tokio::test(start_paused = true)]
async fn a_team_of_another_hub_gets_no_worker() {
    let team = json!({"hub": HUB_THERE, "held": false, "elsewhere": []});
    let lead = with("L", json!({ "team": team }));
    let teams = Teams::of(&[lead], &[]).await;
    assert_eq!(teams.refused("L", json!({"task": "Fix"})).await, TAKEN);
}

#[tokio::test(start_paused = true)]
async fn a_start_cut_off_is_asked_for_again_and_opens_one() {
    let teams = Teams::of(&[lead()], &[]).await;
    teams.world.there.fail(unknown_first(2, "create"));
    let args = json!({"task": "Fix", "machine": "dev-box", "folder": "/srv"});
    assert_eq!(teams.call("L", args).await, started("W-m1"));
    let calls = teams.world.there.calls();
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|call| *call == calls[0]));
    assert_eq!(teams.world.there.opened().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_start_still_not_known_goes_on_after_the_tool_gave_up() {
    let teams = Teams::of(&[lead()], &[]).await;
    teams.world.there.fail(unknown_first(100, "create"));
    let args = json!({"task": "Fix", "machine": "dev-box", "folder": "/srv"});
    let begun = Instant::now();
    assert_eq!(
        teams.call("L", args).await,
        Err(MAY_BE_STARTING.to_string())
    );
    assert_eq!(begun.elapsed(), Duration::from_secs(70));
    let lead = Place::new(HERE, "L");
    let is_named = |live: &crate::live::LiveSessions| {
        let team = live.get(&lead).and_then(|lead| lead.session.team);
        team.is_some_and(|team| team.elsewhere.len() == 1)
    };
    teams.world.live.wait_until(is_named).await;
    assert_eq!(teams.world.there.opened().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_start_lost_with_the_other_hub_is_not_asked_for_again() {
    let teams = Teams::of(&[lead()], &[]).await;
    let there = Arc::downgrade(&teams.world.there);
    teams.world.there.fail(move |call| {
        there.upgrade().unwrap().runs_as("r2");
        call.starts_with("create").then_some(ActError::Unknown)
    });
    let args = json!({"task": "Fix", "machine": "dev-box", "folder": "/srv"});
    assert_eq!(
        teams.call("L", args).await,
        Err(MAY_BE_STARTING.to_string())
    );
    assert_eq!(teams.world.there.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_team_written_though_the_answer_was_lost_counts() {
    let teams = Teams::of(&[lead()], &[]).await;
    let mut asked = 0;
    teams.world.here.fail(move |call| {
        asked += usize::from(call.starts_with("set_team"));
        match asked {
            1 => Some(ActError::Unknown),
            2 => Some(ActError::refused(TEAM_TAKEN, TAKEN)),
            _ => None,
        }
    });
    let told = teams.call("L", json!({"task": "Fix"})).await;
    assert_eq!(told, started("W-local"));
}

#[tokio::test(start_paused = true)]
async fn two_opened_at_once_are_both_named() {
    let teams = Teams::of(&[lead()], &[]).await;
    let args = json!({"task": "Fix", "machine": "dev-box", "folder": "/srv"});
    let gate = teams.world.here.hold_the_calls();
    let once_both_are_open = async {
        while teams.world.there.opened().len() < 2 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        gate.add_permits(10);
    };
    let (one, other, ()) = tokio::join!(
        teams.call("L", args.clone()),
        teams.call("L", args),
        once_both_are_open
    );
    assert!(one.is_ok() && other.is_ok());
    let team = teams.team().unwrap().elsewhere;
    let names: Vec<&str> = team.iter().map(|worker| &*worker.session).collect();
    assert_eq!(names, ["W-m1", "W-m1-1"]);
}

#[tokio::test(start_paused = true)]
async fn a_start_is_not_asked_for_again_until_the_other_hub_is_known_to_be_the_same() {
    for (run, times) in [("r1", 2), ("r2", 1)] {
        let teams = Teams::of(&[lead()], &[]).await;
        let (hubs, there) = (teams.world.hubs.clone(), teams.world.there.clone());
        let mut first = unknown_first(1, "create");
        teams.world.there.fail(move |call| {
            let failed = first(call);
            if failed.is_some() {
                hubs.set_machine(false);
            }
            failed
        });
        let hubs = teams.world.hubs.clone();
        let come_back = async {
            tokio::time::sleep(Duration::from_secs(20)).await;
            assert_eq!(there.calls().len(), 1);
            there.runs_as(run);
            hubs.set_machine(true);
        };
        let args = json!({"task": "Fix", "machine": "dev-box", "folder": "/srv"});
        let (told, ()) = tokio::join!(teams.call("L", args), come_back);
        assert_eq!(told.is_ok(), run == "r1", "{told:?}");
        assert_eq!(there.calls().len(), times);
        assert_eq!(there.opened().len(), 1);
    }
}

fn leading(id: &str) -> Value {
    with(
        id,
        json!({"team": {"hub": HUB_HERE, "held": false, "elsewhere": []}}),
    )
}

fn led(id: &str, lead: &str) -> Value {
    let lead = json!({"session": lead, "hub": HUB_HERE, "title": lead, "machine": "OFFICE-PC"});
    with(id, json!({ "lead": lead }))
}

impl Teams {
    fn there_now(&self, sessions: &[Value], kind: &str, id: &str) {
        let side = &self.world.there;
        side.hold(sessions);
        let seq = side.change(id, &json!({}));
        let view = sessions.iter().find(|view| view["id"] == id);
        let data = view.cloned().unwrap_or_default();
        self.world.hubs.say(seq, kind, id, data);
    }

    fn names(&self, lead: &str) -> Vec<String> {
        let team = self.world.live.get(&Place::new(HERE, lead)).unwrap();
        let named = team
            .session
            .team
            .into_iter()
            .flat_map(|team| team.elsewhere);
        named.map(|worker| worker.session).collect()
    }

    async fn until_named(&self, lead: &str, workers: &[&str]) {
        let waiting = async {
            while self.names(lead) != workers {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        let waited = tokio::time::timeout(crate::fake::WITHIN, waiting).await;
        assert!(waited.is_ok(), "{lead}: {:?}", self.names(lead));
    }

    fn told(&self) -> Vec<String> {
        let told = self.world.here.take_mails().into_iter();
        told.map(|(to, mail)| format!("{} to {to}", mail.id))
            .collect()
    }
}

fn far_away() -> Value {
    json!({"task": "Fix", "machine": "dev-box", "folder": "/srv"})
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_failed_to_start_was_never_on_the_team() {
    let teams = Teams::of(&[leading("L"), leading("M")], &[]).await;
    teams.world.start_checking(&teams.inner);
    let (one, other) = (led("W", "L"), led("U", "M"));
    teams.world.there.fail(|call| {
        let refused = ActError::refused("UNKNOWN_MODEL", "Unknown model.");
        call.starts_with("create").then_some(refused)
    });
    let gate = teams.world.there.hold_the_calls();
    let while_it_starts = async {
        while teams.world.there.calls().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        teams.there_now(std::slice::from_ref(&one), "session.added", "W");
        let both = [one.clone(), other.clone()];
        teams.there_now(&both, "session.added", "U");
        teams.until_named("M", &["U"]).await;
        assert_eq!(teams.names("L"), Vec::<String>::new());
        teams.world.there.hold(std::slice::from_ref(&other));
        gate.add_permits(100);
    };
    let (told, ()) = tokio::join!(teams.call("L", far_away()), while_it_starts);
    assert_eq!(told, Err("Unknown model.".to_string()));
    let gone = |live: &LiveSessions| live.get(&Place::new(THERE, "W")).is_none();
    teams.world.wait("the list without it", gone).await;

    teams.there_now(&[], "session.removed", "U");
    let no_team = |live: &LiveSessions| {
        let lead = live.get(&Place::new(HERE, "M"));
        lead.is_some_and(|lead| lead.session.team.is_none())
    };
    teams.world.wait("the other to be let go of", no_team).await;
    assert_eq!(teams.told(), ["U:removed to M"]);
    let named = teams.world.here.calls();
    assert!(!named.iter().any(|call| call.starts_with("set_team L")));
}

#[tokio::test(start_paused = true)]
async fn a_worker_opened_later_is_named_once_no_other_is_being_opened() {
    let teams = Teams::of(&[leading("L")], &[]).await;
    teams.world.start_checking(&teams.inner);
    let opening = Opening::begin(&teams.world.live, "L", THERE);
    teams.there_now(&[led("W", "L")], "session.added", "W");
    teams.world.wait_for(THERE, "W", |_| true).await;
    teams.world.follower.caught_up().await;
    assert_eq!(teams.names("L"), Vec::<String>::new());
    drop(opening);
    teams.until_named("L", &["W"]).await;
}

#[tokio::test(start_paused = true)]
async fn a_worker_taken_back_is_not_told_of_though_it_was_named() {
    let teams = Teams::of(&[leading("L")], &[]).await;
    teams.world.start_checking(&teams.inner);
    let here = Arc::downgrade(&teams.world.here);
    teams.world.here.fail(move |call| {
        let team = call.strip_prefix("set_team L ")?;
        if team.contains("W-m1") {
            let written: Value = serde_json::from_str(team).unwrap();
            here.upgrade().unwrap().change("L", &written);
            return Some(ActError::Unknown);
        }
        None
    });
    let told = teams.call("L", far_away()).await;
    assert_eq!(told, Err(ActError::Unknown.to_string()));
    let let_go = |call: &String| call.starts_with("set_team L") && !call.contains("W-m1");
    let waiting = async {
        while !teams.world.here.calls().iter().any(let_go) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let waited = tokio::time::timeout(crate::fake::WITHIN, waiting).await;
    assert!(waited.is_ok(), "{:?}", teams.world.here.calls());
    assert_eq!(teams.told(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_became_a_worker_meanwhile_gets_none() {
    let teams = Teams::of(&[lead(), leading("M")], &[]).await;
    let gate = teams.world.there.hold_the_calls();
    let while_it_starts = async {
        while teams.world.there.calls().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let of_m = led("L", "M")["lead"].take();
        teams.world.change_here("L", json!({ "lead": of_m }));
        let is_led = |seen: &Seen| seen.session.lead.is_some();
        teams.world.wait_for(HERE, "L", is_led).await;
        gate.add_permits(100);
    };
    let (told, ()) = tokio::join!(teams.call("L", far_away()), while_it_starts);
    let why = "This session is a worker of another one now.";
    assert_eq!(told, Err(why.to_string()));
    assert_eq!(teams.world.there.calls().last().unwrap(), "remove W-m1");
    assert_eq!(teams.team(), None);
}

#[tokio::test(start_paused = true)]
async fn a_team_taken_by_another_hub_meanwhile_gets_none() {
    let teams = Teams::of(&[lead()], &[]).await;
    let gate = teams.world.there.hold_the_calls();
    let while_it_starts = async {
        while teams.world.there.calls().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let team = json!({"hub": HUB_THERE, "held": false, "elsewhere": []});
        teams.world.change_here("L", json!({ "team": team }));
        let is_taken = |seen: &Seen| seen.session.team.is_some();
        teams.world.wait_for(HERE, "L", is_taken).await;
        gate.add_permits(100);
    };
    let (told, ()) = tokio::join!(teams.call("L", far_away()), while_it_starts);
    assert_eq!(told, Err(TAKEN.to_string()));
    assert_eq!(teams.world.there.calls().last().unwrap(), "remove W-m1");
    assert_eq!(teams.world.here.calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn only_what_is_being_opened_waits_until_it_is() {
    let one = led("X", "L");
    let teams = Teams::of(&[leading("L"), one.clone()], &[]).await;
    teams.world.start_checking(&teams.inner);
    let of_opened = |times: usize| (0..times).map(|_| Opening::begin(&teams.world.live, "L", HERE));
    let [first, second] = of_opened(2).collect::<Vec<_>>().try_into().ok().unwrap();
    let result = json!({"report": {"no": 1, "read": 0}, "told": {"state": "ended"}});
    let show = |id: &str| {
        let mut view = led(id, "L");
        view["report"] = result["report"].clone();
        view["told"] = result["told"].clone();
        view
    };
    teams
        .world
        .here
        .hold(&[leading("L"), one, show("W"), show("V")]);
    for id in ["W", "V"] {
        teams.world.bus.publish("session.added", Some(id), show(id));
        teams.world.wait_for(HERE, id, |_| true).await;
    }
    teams.world.change_here("X", result);
    let told = async |expected: &[&str]| {
        let mails = || {
            teams
                .world
                .here
                .mails()
                .into_iter()
                .map(|(_, mail)| mail.id)
        };
        while mails().count() < expected.len() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(mails().collect::<Vec<_>>(), expected);
    };
    told(&["X:1:report"]).await;
    first.done("W");
    told(&["X:1:report", "W:1:report"]).await;
    drop(second);
    told(&["X:1:report", "W:1:report", "V:1:report"]).await;
}

async fn until_reported(teams: &Teams, side: &crate::fake::FakeSide) {
    let is_report = |(to, mail): &(String, TeamMail)| to == "L" && mail.id == "W-m1:1:report";
    let waiting = async {
        while !side.mails().iter().any(is_report) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let waited = tokio::time::timeout(crate::fake::WITHIN, waiting).await;
    assert!(waited.is_ok(), "{:?}", teams.world.live.all());
}

fn cut_off() -> Value {
    json!({"report": {"no": 1, "read": 0}, "told": {"state": "ended"}})
}

#[tokio::test(start_paused = true)]
async fn a_first_worker_whose_start_was_never_answered_still_reports() {
    let teams = Teams::of(&[lead()], &[]).await;
    teams.world.start_checking(&teams.inner);
    let there = Arc::downgrade(&teams.world.there);
    teams.world.there.fail(move |call| {
        there.upgrade().unwrap().runs_as("r2");
        call.starts_with("create").then_some(ActError::Unknown)
    });
    let told = teams.call("L", far_away()).await;
    assert_eq!(told, Err(MAY_BE_STARTING.to_string()));
    teams.world.there.change("W-m1", &cut_off());
    teams.world.connect();
    until_reported(&teams, &teams.world.here).await;
    assert_eq!(teams.names("L"), ["W-m1"]);
}

#[tokio::test(start_paused = true)]
async fn a_first_worker_that_could_not_be_taken_back_still_reports() {
    let teams = Teams::of(&[], &[lead()]).await;
    teams.world.start_checking(&teams.inner);
    teams.world.there.fail(|call| {
        let machine = "dev-box".to_string();
        let is_cut = !call.starts_with("create") && !call.starts_with("report");
        is_cut.then_some(ActError::Offline { machine })
    });
    let told = teams.call("L", json!({"task": "Fix"})).await;
    assert_eq!(told, Err("dev-box is offline.".to_string()));
    teams.world.disconnect();
    let away = |live: &LiveSessions| !live.is_online(THERE);
    teams.world.wait("the machine to go", away).await;
    teams.world.there.fail(|_| None);
    teams.world.there.change("W-m1", &cut_off());
    teams.world.connect();
    until_reported(&teams, &teams.world.there).await;
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_is_offline_is_connected_first() {
    let teams = Teams::of(&[lead()], &[]).await;
    teams.world.lose_the_machine().await;
    let (told, ()) = tokio::join!(
        teams.call("L", far_away()),
        teams.world.come_back_once_asked()
    );
    assert_eq!(told, started("W-m1"));
    assert_eq!(teams.world.hubs.asked_to_reach(), [THERE]);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_connected_for_an_order_that_cannot_be_done() {
    let teams = Teams::of(&[lead()], &[]).await;
    teams.world.lose_the_machine().await;
    let args = json!({"task": "Fix", "machine": "dev-box"});
    let why = teams.refused("L", args).await;
    assert_eq!(why, "Say which folder on dev-box.");
    assert!(teams.world.hubs.asked_to_reach().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_machines_of_the_lead_and_of_the_worker_are_connected_at_once() {
    let worker = with("W", json!({"title": "Tests", "lead": lead_member()}));
    let teams = Teams::of(&[worker], &[lead()]).await;
    teams.world.lose_the_machine().await;
    teams.world.hubs.add_offline_machine("m2", "gpu-box");
    let begun = Instant::now();
    let args = json!({"task": "Fix", "machine": "gpu-box", "folder": "/srv"});
    let why = teams.refused("W", args).await;
    let connecting = "Alweice Hub is still connecting to dev-box. Nothing was started. \
         Try again in a minute.";
    assert_eq!(why, connecting);
    assert_eq!(teams.world.hubs.asked_to_reach(), [THERE, "m2"]);
    assert_eq!(begun.elapsed(), Duration::from_secs(50));
}
