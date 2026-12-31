use serde_json::{Value, json};
use tokio::sync::watch;

use super::*;
use crate::changes::tests::{Teams, here, lead, worker};
use crate::check::Check;
use crate::fake::{THERE, view};

fn checked(teams: &Teams) -> watch::Sender<bool> {
    let changes = teams.changes.clone();
    let (closing, closing_rx) = watch::channel(false);
    let check = Check {
        own: changes.own.clone(),
        live: changes.live.clone(),
        hubs: changes.hubs.clone(),
        acting: changes.acting.clone(),
        follower: changes.follower.clone(),
        turns: changes.turns.clone(),
        log: changes.log.clone(),
        duties: Arc::new(TeamDuties(changes)),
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

fn assert_told_once(teams: &Teams) {
    let told = teams.told();
    let [(to, sent)] = &told[..] else {
        panic!("{told:?}");
    };
    assert_eq!((to.as_str(), sent.id.as_str()), ("L", "V:removed"));
    assert!(sent.wake && !sent.start);
    let from = json!({"session": "V", "title": "Fix tests", "agent": "Tester",
                      "machine": "dev-box"});
    assert_eq!(json!(sent.mail.from), from);
    let report = json!({"state": "left", "how": "removed"});
    assert_eq!(json!(sent.mail.report), report);
}

#[tokio::test(start_paused = true)]
async fn the_lead_is_told_of_a_worker_removed_on_another_machine() {
    let teams = a_team().await;
    let _closing = checked(&teams);
    let there = &teams.world.there;
    there.hold(&elsewhere()[1..]);
    let seq = there.change("V", &json!({}));
    let hubs = &teams.world.hubs;
    hubs.say(seq, "session.removed", "V", json!({}));
    until_only_u_is_named(&teams).await;
    assert_told_once(&teams);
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
    assert_told_once(&teams);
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
