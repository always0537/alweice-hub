use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::*;
use crate::changes::tests::{Teams, gone, here, lead, there, worker};
use crate::fake::{HUB_THERE, view, with};

const POLL: Duration = Duration::from_millis(10);

fn ended() -> Value {
    json!({"state": "ended", "owner": null})
}

fn others() -> [Value; 3] {
    [
        lead("OTHER", &[]),
        worker("O", "OTHER", json!({})),
        view("ALONE"),
    ]
}

async fn a_team(state: Value) -> Teams {
    let mut lead = lead("L", &["V"]);
    for (key, value) in state.as_object().unwrap() {
        lead[key] = value.clone();
    }
    let mut here_now = vec![lead, worker("W", "L", json!({"turnRunning": true}))];
    here_now.extend(others());
    let there_now = [worker("V", "L", json!({})), view("T")];
    Teams::new(&here_now, &there_now).await
}

impl Teams {
    async fn until_called(&self, call: &str) {
        let made = |calls: Vec<String>| calls.iter().any(|made| made == call);
        while !made(self.world.here.calls()) {
            tokio::time::sleep(POLL).await;
        }
    }

    fn removing(&self, lead: Place) -> JoinHandle<Result<Vec<Failed>, ApiError>> {
        let changes = self.changes.clone();
        tokio::spawn(async move { changes.remove_team(&lead).await })
    }

    fn ids(&self) -> Vec<String> {
        let all = self.world.live.all().into_iter();
        all.map(|seen| seen.session.id).collect()
    }
}

fn titles(failed: &[Failed]) -> Vec<&str> {
    failed.iter().map(|failed| failed.title.as_str()).collect()
}

#[tokio::test(start_paused = true)]
async fn ending_a_team_ends_all_of_it_and_nothing_else() {
    let teams = a_team(json!({})).await;
    let failed = teams.changes.end_team(&here("L")).await.unwrap();
    assert_eq!(failed, []);
    assert_eq!(teams.world.here.calls(), ["end W", "end L"]);
    assert_eq!(teams.world.there.calls(), ["end V"]);
}

#[tokio::test(start_paused = true)]
async fn the_workers_of_a_lead_that_ended_end_too() {
    let teams = a_team(ended()).await;
    let failed = teams.changes.end_team(&here("L")).await.unwrap();
    assert_eq!(failed, []);
    assert_eq!(teams.changing_calls(), ["end W", "end V"]);
}

#[tokio::test(start_paused = true)]
async fn one_out_of_reach_does_not_keep_the_others_running() {
    let teams = a_team(json!({})).await;
    teams.world.disconnect();
    let away = |live: &crate::live::LiveSessions| !live.is_online("m1");
    teams.world.wait("the machine to go", away).await;
    let offline = ActError::Offline {
        machine: "dev-box".to_string(),
    };
    teams.world.there.fail(move |_| Some(offline.clone()));
    let failed = teams.changes.end_team(&here("L")).await.unwrap();
    assert_eq!(titles(&failed), ["V"]);
    assert_eq!(failed[0].message, "\"V\" is on dev-box, which is offline.");
    assert_eq!(failed[0].session, there("V"));
    assert_eq!(teams.world.here.calls(), ["end W", "end L"]);
}

#[tokio::test(start_paused = true)]
async fn only_a_lead_of_this_hub_has_its_team_ended_or_removed() {
    let theirs = json!({"hub": HUB_THERE, "held": false, "elsewhere": []});
    let here_now = [
        lead("L", &[]),
        worker("W", "L", json!({})),
        with("RUN", json!({ "team": theirs })),
    ];
    let teams = Teams::new(&here_now, &[]).await;
    for (id, code) in [
        ("W", "BAD_LEAD"),
        ("RUN", "CANT_CHANGE_TEAM"),
        ("NO", "SESSION_NOT_FOUND"),
    ] {
        let ending = teams.changes.end_team(&here(id)).await;
        let removing = teams.changes.remove_team(&here(id)).await;
        let codes = [ending, removing].map(|refused| refused.unwrap_err().code);
        assert_eq!(codes, [code, code]);
    }
    assert_eq!(teams.changing_calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn the_lead_ends_before_its_workers_go_and_goes_last() {
    for working in [false, true] {
        let teams = a_team(json!({ "turnRunning": working })).await;
        let removing = teams.removing(here("L"));
        teams.until_called("end L").await;
        assert_eq!(teams.changing_calls(), ["end L"]);
        teams.world.change_here("L", ended());
        assert_eq!(removing.await.unwrap().unwrap(), []);
        let here_done = ["end L", "remove W", "remove L"];
        assert_eq!(teams.world.here.calls(), here_done);
        assert_eq!(teams.world.there.calls(), ["remove V"]);
        assert_eq!(teams.ids(), ["ALONE", "O", "OTHER", "T"]);
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_is_removed_while_the_lead_runs() {
    let teams = a_team(json!({})).await;
    let failed = teams.changes.remove_team(&here("L")).await.unwrap();
    assert_eq!(titles(&failed), ["L"]);
    let why = "\"L\" did not end within 15 seconds. Try again.";
    assert_eq!(failed[0].message, why);
    assert_eq!(teams.changing_calls(), ["end L"]);
}

#[tokio::test(start_paused = true)]
async fn a_lead_stays_until_its_last_worker_is_gone() {
    let teams = a_team(ended()).await;
    let refused = ActError::refused("INTERNAL", "Something went wrong.");
    let fails = move |call: &str| (call == "remove W").then(|| refused.clone());
    teams.world.here.fail(fails);
    let failed = teams.changes.remove_team(&here("L")).await.unwrap();
    assert_eq!(titles(&failed), ["W", "L"]);
    assert!(teams.world.live.get(&here("L")).is_some());

    teams.world.here.fail(|_| None);
    let failed = teams.changes.remove_team(&here("L")).await.unwrap();
    assert_eq!(failed, []);
    assert_eq!(teams.ids(), ["ALONE", "O", "OTHER", "T"]);
}

#[tokio::test(start_paused = true)]
async fn one_that_is_gone_already_counts_as_removed() {
    let teams = a_team(ended()).await;
    let fails = |call: &str| (call == "remove W").then(gone);
    teams.world.here.fail(fails);
    let failed = teams.changes.remove_team(&here("L")).await.unwrap();
    assert_eq!(failed, []);
    assert!(teams.world.here.calls().contains(&"remove L".to_string()));
}

fn of_agent(agent: &str, mut view: Value) -> Value {
    view["agentId"] = json!(agent);
    view
}

async fn an_agent_with_teams() -> Teams {
    let here_now = [
        lead("L", &["V"]),
        of_agent("A2", worker("W", "L", json!({}))),
        worker("SAME", "L", json!({})),
        lead("ONLY", &[]),
        worker("OWN", "ONLY", json!({})),
        of_agent("A2", lead("OTHER", &[])),
        of_agent("A2", worker("O", "OTHER", json!({}))),
    ];
    Teams::new(&here_now, &[worker("V", "L", json!({}))]).await
}

fn removing_agent(teams: &Teams) -> JoinHandle<Result<Vec<Failed>, ApiError>> {
    let changes = teams.changes.clone();
    tokio::spawn(async move { changes.remove_agent("local", "A1").await })
}

#[tokio::test(start_paused = true)]
async fn an_agent_goes_after_the_workers_its_leads_have_from_others() {
    let teams = an_agent_with_teams().await;
    let removing = removing_agent(&teams);
    teams.until_called("end L").await;
    assert_eq!(teams.changing_calls(), ["end L"]);
    teams.world.change_here("L", ended());
    assert_eq!(removing.await.unwrap().unwrap(), []);
    let here_done = ["end L", "remove W", "remove_agent A1"];
    assert_eq!(teams.world.here.calls(), here_done);
    assert_eq!(teams.world.there.calls(), ["remove V"]);
}

#[tokio::test(start_paused = true)]
async fn an_agent_stays_while_a_lead_runs_or_a_worker_is_left() {
    let teams = an_agent_with_teams().await;
    let failed = removing_agent(&teams).await.unwrap().unwrap();
    assert_eq!(titles(&failed), ["L"]);
    assert_eq!(teams.changing_calls(), ["end L"]);

    teams.world.change_here("L", ended());
    let refused = ActError::refused("INTERNAL", "Something went wrong.");
    let fails = move |call: &str| (call == "remove V").then(|| refused.clone());
    teams.world.there.fail(fails);
    let failed = removing_agent(&teams).await.unwrap().unwrap();
    assert_eq!(titles(&failed), ["V"]);
    let calls = teams.changing_calls();
    assert!(!calls.contains(&"remove_agent A1".to_string()), "{calls:?}");

    teams.world.there.fail(|_| None);
    assert_eq!(removing_agent(&teams).await.unwrap().unwrap(), []);
    let calls = teams.world.here.calls();
    assert_eq!(calls.last().unwrap(), "remove_agent A1");
}

#[tokio::test(start_paused = true)]
async fn agents_that_cannot_be_removed() {
    let teams = Teams::with(|side, _, _| side.hold(&[view("L")])).await;
    let removed = async |machine: &'static str| {
        let refused = teams.changes.remove_agent(machine, "A9").await.unwrap_err();
        (refused.status.as_u16(), refused.message)
    };
    let unknown = "That machine is not on the list.".to_string();
    assert_eq!(removed("m9").await, (404, unknown));
    assert_eq!(
        removed("m1").await,
        (409, "dev-box is offline.".to_string())
    );
    let missing = ActError::refused("NOT_FOUND", "Agent not found.");
    let no_agent = missing.clone();
    teams.world.here.fail(move |_| Some(no_agent.clone()));
    let not_found = (404, "Agent not found.".to_string());
    assert_eq!(removed("local").await, not_found);

    let mut answers = vec![missing, ActError::Unknown];
    teams.world.here.fail(move |_| answers.pop());
    let gone_already = teams.changes.remove_agent("local", "A9").await;
    assert_eq!(gone_already.unwrap(), []);
}

#[tokio::test(start_paused = true)]
async fn an_agent_stays_until_the_sessions_of_its_machine_are_known() {
    let teams = Teams::new(&[], &[view("T")]).await;
    teams.world.live.not_whole("m1");
    let refused = teams.changes.remove_agent("m1", "A1").await.unwrap_err();
    let why = "The sessions on dev-box are still being read. Try again.";
    assert_eq!(
        (refused.code, refused.message.as_str()),
        ("CANT_CHANGE_TEAM", why)
    );
    assert_eq!(teams.changing_calls(), Vec::<String>::new());
}
