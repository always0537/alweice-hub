use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::watch;

use super::*;
use crate::changes::tests::{Teams, here, lead, there, worker};
use crate::check::Check;
use crate::decisions::Decisions;
use crate::fake::{THERE, view};

fn checked(teams: &Teams) -> watch::Sender<bool> {
    let changes = teams.changes.clone();
    let (closing, closing_rx) = watch::channel(false);
    let decisions = Decisions::new(changes.clone(), closing_rx.clone());
    let check = Check {
        own: changes.own.clone(),
        live: changes.live.clone(),
        hubs: changes.hubs.clone(),
        acting: changes.acting.clone(),
        follower: changes.follower.clone(),
        turns: changes.turns.clone(),
        log: changes.log.clone(),
        duties: duties(&changes, &decisions, &closing_rx),
        closing: closing_rx,
    };
    tokio::spawn(Arc::new(check).run());
    closing
}

fn elsewhere() -> [Value; 2] {
    let titled = json!({"title": "Fix tests", "agentName": "Tester"});
    [worker("V", "L", titled), worker("U", "L", json!({}))]
}

fn named(id: &str) -> Member {
    serde_json::from_value(json!({"session": id, "hub": "01HUC", "title": id,
                                  "machine": "dev-box"}))
    .unwrap()
}

async fn a_team() -> Teams {
    Teams::new(&[lead("L", &["V", "U"])], &elsewhere()).await
}

async fn until_only_u_is_named(teams: &Teams) {
    let place = here("L");
    let only_u = |live: &crate::live::LiveSessions| {
        let team = live.get(&place).and_then(|seen| seen.session.team);
        team.is_some_and(|team| team.elsewhere.len() == 1 && team.elsewhere[0].session == "U")
    };
    teams.world.wait("V to be taken out", only_u).await;
}

fn assert_told_once(teams: &Teams, title: &str) {
    let told = teams.told();
    let [(to, sent)] = &told[..] else {
        panic!("{told:?}");
    };
    assert_eq!((to.as_str(), sent.id.as_str()), ("L", "V:removed"));
    assert!(sent.wake && !sent.start);
    let from = json!({"session": "V", "title": title, "agent": "Tester",
                      "machine": "dev-box"});
    assert_eq!(json!(sent.mail.from), from);
    let report = json!({"state": "left", "how": "removed"});
    assert_eq!(json!(sent.mail.report), report);
}

#[tokio::test(start_paused = true)]
async fn the_lead_is_told_of_a_worker_removed_on_another_machine() {
    let teams = a_team().await;
    let _closing = checked(&teams);
    teams
        .world
        .change_there("V", json!({"title": "Fix all tests"}));
    let is_renamed = |seen: &Seen| seen.session.title == "Fix all tests";
    teams.world.wait_for(THERE, "V", is_renamed).await;
    let side = &teams.world.there;
    side.hold(&elsewhere()[1..]);
    let seq = side.change("V", &json!({}));
    let hubs = &teams.world.hubs;
    hubs.say(seq, "session.removed", "V", json!({}));
    until_only_u_is_named(&teams).await;
    assert_told_once(&teams, "Fix all tests");
}

#[tokio::test(start_paused = true)]
async fn one_removed_while_its_machine_was_away_is_told_of_later() {
    let teams = a_team().await;
    let _closing = checked(&teams);
    teams.world.disconnect();
    let away = |live: &crate::live::LiveSessions| !live.is_online(THERE);
    teams.world.wait("the machine to go", away).await;
    teams.world.there.hold(&elsewhere()[1..]);
    teams.changes.let_go_of(&here("L"), &named("V")).await;
    assert!(teams.told().is_empty());
    teams.world.connect();
    until_only_u_is_named(&teams).await;
    assert_told_once(&teams, "Fix tests");
}

#[tokio::test(start_paused = true)]
async fn the_last_worker_leaves_no_team() {
    let teams = Teams::new(&[lead("L", &["V"])], &[view("T")]).await;
    let (place, gone) = (here("L"), named("V"));
    let letting_go = || teams.changes.let_go_of(&place, &gone);
    tokio::join!(letting_go(), letting_go());
    assert_eq!(teams.team_of(&here("L")), None);
    assert_eq!(teams.told().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_could_not_be_told_keeps_the_name() {
    let teams = Teams::new(&[lead("L", &["V"])], &[view("T")]).await;
    let refused = |call: &str| {
        let refused = ActError::refused("AGENT_ERROR", "No.");
        call.starts_with("mail").then_some(refused)
    };
    teams.world.here.fail(refused);
    teams.changes.let_go_of(&here("L"), &named("V")).await;
    assert_eq!(teams.team_of(&here("L")), Some(vec!["V".to_string()]));
    teams.world.here.fail(|_| None);
    teams.changes.let_go_of(&here("L"), &named("V")).await;
    assert_eq!(teams.team_of(&here("L")), None);
}

async fn until_free(teams: &Teams, place: Place) {
    let is_free = |live: &crate::live::LiveSessions| {
        live.get(&place)
            .is_some_and(|seen| seen.session.lead.is_none())
    };
    teams.world.wait("the worker to be free", is_free).await;
}

fn led_by(id: &str, more: Value) -> Value {
    let mut worker = worker(id, "M", more);
    worker["lead"]["hub"] = json!("01HUC");
    worker
}

#[tokio::test(start_paused = true)]
async fn workers_whose_lead_was_removed_on_another_machine_become_leads() {
    let ended = json!({"state": "ended", "owner": null});
    let here_now = [
        led_by("W", json!({"turnRunning": true})),
        led_by("E", ended),
    ];
    let theirs = json!({"owner": "another"});
    let there_now = [view("M"), led_by("V", json!({})), led_by("T", theirs)];
    let teams = Teams::new(&here_now, &there_now).await;
    let _closing = checked(&teams);
    let side = &teams.world.there;
    side.hold(&there_now[1..]);
    let seq = side.change("M", &json!({}));
    let hubs = &teams.world.hubs;
    hubs.say(seq, "session.removed", "M", json!({}));
    for place in [here("W"), here("E"), there("V")] {
        until_free(&teams, place).await;
    }
    assert!(teams.seen(&here("W")).session.turn_running);
    assert_eq!(teams.lead_of(&there("T")).as_deref(), Some("M"));
    let calls = teams.changing_calls();
    assert!(
        calls.iter().all(|call| call.starts_with("set_lead")),
        "{calls:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_lead_out_of_reach_keeps_its_workers() {
    let teams = Teams::with(|side, _, _| side.hold(&[led_by("W", json!({}))])).await;
    let _closing = checked(&teams);
    let side = &teams.world.there;
    side.hold(&[view("M")]);
    teams.world.connect();
    teams.world.wait_for(THERE, "M", |_| true).await;
    teams.world.follower.caught_up().await;
    assert_eq!(teams.lead_of(&here("W")).as_deref(), Some("M"));

    side.hold(&[]);
    teams.world.disconnect();
    let away = |live: &crate::live::LiveSessions| !live.is_online(THERE);
    teams.world.wait("the machine to go", away).await;
    assert_eq!(teams.lead_of(&here("W")).as_deref(), Some("M"));
    teams.world.connect();
    until_free(&teams, here("W")).await;
}

#[tokio::test(start_paused = true)]
async fn one_that_has_another_lead_by_now_keeps_it() {
    let here_now = [view("L"), worker("W", "L", json!({}))];
    let teams = Teams::new(&here_now, &[]).await;
    teams.changes.free(&here("W"), &named("M")).await;
    teams.changes.free(&here("W"), &named("L")).await;
    assert_eq!(teams.changing_calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_comes_back_lets_go_of_a_worker_that_left_meanwhile() {
    let ask = json!([{"requestId": "q1", "to": "lead", "by": null, "note": null,
                      "request": {"requestId": "q1", "kind": "permission", "title": "ls",
                                  "body": null, "options": []},
                      "outcome": null}]);
    let more = json!({"report": {"no": 4, "read": 3}, "asks": ask});
    for (named_there, left_there) in [
        (vec!["W"], None),
        (vec!["W", "U"], Some(vec!["U".to_string()])),
    ] {
        let mut leaves = worker("W", "L", more.clone());
        leaves["lead"]["hub"] = json!(crate::fake::HUB_THERE);
        let mut stays = worker("U", "L", json!({}));
        stays["lead"]["hub"] = json!(crate::fake::HUB_THERE);
        let mut its_lead = lead("L", &named_there);
        for member in its_lead["team"]["elsewhere"].as_array_mut().unwrap() {
            member["hub"] = json!(crate::fake::HUB_HERE);
        }
        let here_now: Vec<Value> = match left_there {
            Some(_) => vec![leaves, stays],
            None => vec![leaves],
        };
        let teams = Teams::new(&here_now, &[its_lead]).await;
        teams.world.take_off_the_list().await;
        let moved = teams.changes.move_session(&here("W"), None).await.unwrap();
        assert_eq!(moved, []);

        let _closing = checked(&teams);
        teams.world.connect();
        let expected = left_there.clone();
        let is_settled = |live: &crate::live::LiveSessions| {
            live.get(&there("L")).is_some_and(|seen| {
                let team = seen.session.team;
                let named = team.map(|team| team.elsewhere.into_iter().map(|w| w.session));
                named.map(Iterator::collect::<Vec<_>>) == expected
            })
        };
        teams.world.wait("W to be taken out", is_settled).await;
        teams.world.follower.caught_up().await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(teams.told(), []);
        assert_eq!(teams.lead_of(&here("W")), None);
        let of_the_lead = |call: &String| call.starts_with("set_team L");
        let calls = teams.world.there.calls();
        assert_eq!(
            calls.iter().filter(|call| of_the_lead(call)).count(),
            1,
            "{calls:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn what_waits_for_a_lead_off_the_list_goes_to_the_new_one() {
    let request = json!({"requestId": "q1", "kind": "permission", "title": "ls", "body": null,
                         "options": []});
    let ask = json!([{"requestId": "q1", "to": "lead", "by": null, "note": null,
                      "request": request, "outcome": null}]);
    let mut waits = worker("W", "L", json!({"state": "waiting", "asks": ask}));
    waits["lead"]["hub"] = json!(crate::fake::HUB_THERE);
    let teams = Teams::new(&[waits, view("M")], &[lead("L", &[])]).await;
    let _closing = checked(&teams);
    teams.world.take_off_the_list().await;
    let to = here("M");
    let moved = teams.changes.move_session(&here("W"), Some(&to)).await;
    assert_eq!(moved.unwrap(), []);
    let mut told = Vec::new();
    let is_asked = |told: &[(String, TeamMail)]| {
        told.iter()
            .any(|(to, sent)| to == "M" && json!(sent.mail.report)["state"] == "asks")
    };
    for _ in 0..100 {
        told.extend(teams.told());
        if is_asked(&told) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(is_asked(&told), "{told:?}");
    assert!(told.iter().all(|(to, _)| to != "L"), "{told:?}");
}
