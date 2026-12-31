use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::*;
use crate::act::ActError;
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
