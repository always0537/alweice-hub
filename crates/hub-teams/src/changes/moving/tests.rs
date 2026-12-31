use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hub_agent_base::session::{LeftHow, MailKind, ReportState};
use serde_json::json;

use super::*;
use crate::act::ActError;
use crate::changes::tests::{Teams, gone, here, lead, there, worker};
use crate::fake::{HERE, HUB_THERE, THERE, view, with};
use crate::live::LiveSessions;

impl Teams {
    async fn moves(&self, session: &Place, to: Option<&Place>) -> Vec<Failed> {
        self.changes.move_session(session, to).await.unwrap()
    }

    async fn refuses(&self, session: &Place, to: Option<&Place>) -> (u16, String) {
        let before = self.changing_calls();
        let refused = self.changes.move_session(session, to).await.unwrap_err();
        assert_eq!(self.changing_calls(), before, "nothing was done");
        (refused.status.as_u16(), refused.message)
    }
}

fn what(mails: &[(String, TeamMail)]) -> Vec<String> {
    let mut told: Vec<String> = mails
        .iter()
        .map(|(to, sent)| {
            let state = sent.mail.report.as_ref().map(|report| &report.state);
            let from = &sent.mail.from.session;
            let what = match state {
                Some(ReportState::Joined) => "joined",
                Some(ReportState::Left {
                    how: LeftHow::Moved,
                }) => "left",
                None if sent.mail.kind == Some(MailKind::Lead) => "leads",
                _ => "something else",
            };
            let wakes = if sent.wake { ", woken" } else { "" };
            format!("{to}: {from} {what}{wakes}")
        })
        .collect();
    told.sort();
    told
}

#[tokio::test(start_paused = true)]
async fn a_working_session_moves_in_without_being_disturbed() {
    let working = with("W", json!({"turnRunning": true, "title": "Fix tests"}));
    let teams = Teams::new(&[view("L"), working], &[]).await;
    assert_eq!(teams.moves(&here("W"), Some(&here("L"))).await, []);
    assert_eq!(teams.lead_of(&here("W")).as_deref(), Some("L"));
    assert_eq!(teams.team_of(&here("L")), Some(vec![]));
    let kinds: Vec<String> = teams.changing_calls();
    let kinds: Vec<&str> = kinds.iter().filter_map(|c| c.split(' ').next()).collect();
    assert_eq!(kinds, ["set_lead", "set_team", "mail", "mail"]);

    let told = teams.told();
    assert_eq!(what(&told), ["L: W joined, woken", "W: L leads"]);
    let joined = &told.iter().find(|(to, _)| to == "L").unwrap().1;
    assert!(joined.id.starts_with("W:0:joined:"), "{}", joined.id);
    let from = json!({"session": "W", "title": "Fix tests", "agent": "Work",
                      "machine": "OFFICE-PC"});
    assert_eq!(json!(joined.mail.from), from);
    let report = json!({"state": "joined", "background": 2, "userSaid": ["Hurry"]});
    assert_eq!(json!(joined.mail.report), report);
    assert_eq!(joined.mail.text, "W is on it");
    let letter = &told.iter().find(|(to, _)| to == "W").unwrap().1;
    assert_eq!(letter.mail.text, NOW_A_WORKER);
}

#[tokio::test(start_paused = true)]
async fn one_that_ended_or_waits_moves_like_any_other() {
    let ask = json!([{"requestId": "q1", "to": "user", "by": null, "note": null,
                      "request": {}, "outcome": null}]);
    let here_now = [
        view("L"),
        with("ENDED", json!({"state": "ended", "owner": null})),
        with("ASKS", json!({"state": "waiting", "asks": ask})),
    ];
    let teams = Teams::new(&here_now, &[]).await;
    for id in ["ENDED", "ASKS"] {
        let before = teams.seen(&here(id)).session.state;
        assert_eq!(teams.moves(&here(id), Some(&here("L"))).await, []);
        assert_eq!(teams.seen(&here(id)).session.state, before);
        let joined = format!("L: {id} joined, woken");
        assert!(what(&teams.told()).contains(&joined));
    }
    let started = |call: &String| call.starts_with("resume") || call.starts_with("end");
    assert!(!teams.changing_calls().iter().any(started));
}

#[tokio::test(start_paused = true)]
async fn moving_on_and_out_tells_both_leads() {
    let here_now = [lead("L", &[]), view("M"), worker("W", "L", json!({}))];
    let teams = Teams::new(&here_now, &[]).await;
    assert_eq!(teams.moves(&here("W"), Some(&here("M"))).await, []);
    assert_eq!(teams.team_of(&here("L")), None);
    assert_eq!(teams.team_of(&here("M")), Some(vec![]));
    let told = teams.told();
    let expected = ["L: W left, woken", "M: W joined, woken", "W: M leads"];
    assert_eq!(what(&told), expected);
    let left = &told.iter().find(|(to, _)| to == "L").unwrap().1;
    assert!(left.id.starts_with("W:3:left:"), "{}", left.id);
    assert_eq!(left.mail.text, "W is on it");

    assert_eq!(teams.moves(&here("W"), None).await, []);
    assert_eq!(teams.lead_of(&here("W")), None);
    assert_eq!(teams.team_of(&here("M")), None);
    assert_eq!(what(&teams.told()), ["M: W left, woken"]);
}

#[tokio::test(start_paused = true)]
async fn each_move_is_told_under_an_id_of_its_own() {
    let teams = Teams::new(&[view("L"), view("W")], &[]).await;
    let mut ids = Vec::new();
    for _ in 0..2 {
        teams.moves(&here("W"), Some(&here("L"))).await;
        teams.moves(&here("W"), None).await;
        ids.extend(teams.told().into_iter().map(|(_, mail)| mail.id));
    }
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!((count, ids.len()), (6, 6));
}

#[tokio::test(start_paused = true)]
async fn a_lead_moves_with_its_workers() {
    let here_now = [
        lead("X", &["B"]),
        worker("A", "X", json!({})),
        view("Y"),
        lead("OTHER", &[]),
        worker("O", "OTHER", json!({})),
    ];
    let teams = Teams::new(&here_now, &[worker("B", "X", json!({}))]).await;
    assert_eq!(teams.moves(&here("X"), Some(&here("Y"))).await, []);
    for place in [here("X"), here("A"), there("B")] {
        assert_eq!(teams.lead_of(&place).as_deref(), Some("Y"), "{place:?}");
    }
    assert_eq!(teams.team_of(&here("X")), None);
    assert_eq!(teams.team_of(&here("Y")), Some(vec!["B".to_string()]));
    let told = [
        "A: Y leads",
        "B: Y leads",
        "X: A left",
        "X: B left",
        "X: Y leads",
        "Y: A joined, woken",
        "Y: B joined, woken",
        "Y: X joined, woken",
    ];
    assert_eq!(what(&teams.told()), told);
    assert_eq!(teams.lead_of(&here("O")).as_deref(), Some("OTHER"));
    assert_eq!(teams.team_of(&here("OTHER")), Some(vec![]));
}

#[tokio::test(start_paused = true)]
async fn places_that_are_refused() {
    let here_now = [lead("L", &[]), worker("W", "L", json!({})), view("S")];
    let teams = Teams::new(&here_now, &[]).await;
    let bad = (400, "This session can't be the lead.".to_string());
    assert_eq!(teams.refuses(&here("S"), Some(&here("W"))).await, bad);
    assert_eq!(teams.refuses(&here("S"), Some(&here("S"))).await, bad);
    assert_eq!(teams.refuses(&here("L"), Some(&here("W"))).await, bad);
    let missing = (404, "Session not found.".to_string());
    assert_eq!(teams.refuses(&here("S"), Some(&here("NO"))).await, missing);
    assert_eq!(teams.refuses(&here("NO"), None).await, missing);
    let machine = Place::new("m9", "S");
    let unknown = (404, "That machine is not on the list.".to_string());
    assert_eq!(teams.refuses(&machine, None).await, unknown);
}

#[tokio::test(start_paused = true)]
async fn one_that_is_there_already_is_left_alone() {
    let here_now = [lead("L", &[]), worker("W", "L", json!({})), view("S")];
    let teams = Teams::new(&here_now, &[]).await;
    assert_eq!(teams.moves(&here("W"), Some(&here("L"))).await, []);
    assert_eq!(teams.moves(&here("S"), None).await, []);
    assert_eq!(teams.moves(&here("L"), None).await, []);
    assert_eq!(teams.changing_calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn nothing_moves_when_one_of_them_cannot() {
    let theirs = json!({"hub": HUB_THERE, "held": false, "elsewhere": []});
    let here_now = [
        lead("L", &["V"]),
        view("S"),
        with("TAKEN", json!({"owner": "another"})),
        with("RUN", json!({ "team": theirs })),
    ];
    let there_now = [
        worker("V", "L", json!({"title": "Fix tests"})),
        with("T", json!({"owner": "another"})),
    ];
    let teams = Teams::new(&here_now, &there_now).await;
    let refused = |why: &str| (409, why.to_string());
    let taken = refused("\"TAKEN\" belongs to another Hub. Take it over first.");
    let place = here("S");
    assert_eq!(teams.refuses(&here("TAKEN"), Some(&place)).await, taken);
    assert_eq!(teams.refuses(&place, Some(&here("TAKEN"))).await, taken);
    let taken = refused("\"T\" belongs to another Hub. Take it over first.");
    assert_eq!(teams.refuses(&there("T"), Some(&place)).await, taken);
    let theirs = refused("Another Hub runs the team of \"RUN\". Take it over first.");
    assert_eq!(teams.refuses(&place, Some(&here("RUN"))).await, theirs);

    teams.world.disconnect();
    let away = |live: &LiveSessions| !live.is_online(THERE);
    teams.world.wait("the machine to go", away).await;
    let offline = refused("\"Fix tests\" is on dev-box, which is offline.");
    assert_eq!(teams.refuses(&here("L"), Some(&place)).await, offline);
    assert_eq!(teams.refuses(&there("V"), None).await, offline);
}

#[tokio::test(start_paused = true)]
async fn a_worker_named_but_never_seen_keeps_its_lead_in_place() {
    let teams = Teams::with(|side, _, _| side.hold(&[lead("L", &["V"]), view("S")])).await;
    let offline = (409, "\"V\" is on dev-box, which is offline.".to_string());
    let refused = teams.refuses(&here("L"), Some(&here("S"))).await;
    assert_eq!(refused, offline);
}

fn fails_once(what: &'static str, with: ActError) -> impl FnMut(&str) -> Option<ActError> + Send {
    let failed = Arc::new(AtomicBool::new(false));
    move |call| {
        let fails = call.starts_with(what) && !failed.swap(true, Ordering::Relaxed);
        fails.then(|| with.clone())
    }
}

fn refusal() -> ActError {
    ActError::refused("AGENT_ERROR", "The agent said no.")
}

async fn a_lead_with_two() -> Teams {
    let here_now = [
        lead("X", &[]),
        worker("A", "X", json!({})),
        worker("B", "X", json!({})),
        view("Y"),
    ];
    Teams::new(&here_now, &[]).await
}

#[tokio::test(start_paused = true)]
async fn the_next_try_finishes_what_failed() {
    let steps = [
        ("set_lead A", vec!["A", "X"]),
        ("set_lead X", vec!["X"]),
        ("set_team X", vec!["X"]),
        ("set_team Y", vec!["Y"]),
        ("mail Y", vec!["Y"]),
        ("mail A", vec!["A"]),
    ];
    for (step, blamed) in steps {
        let teams = a_lead_with_two().await;
        let mut fails = fails_once("", refusal());
        teams.world.here.fail(move |call| {
            let is_step = call.starts_with(step);
            is_step.then(|| fails(call)).flatten()
        });
        let failed = teams.moves(&here("X"), Some(&here("Y"))).await;
        let titles: Vec<&str> = failed.iter().map(|failed| failed.title.as_str()).collect();
        assert_eq!(titles, blamed, "{step}");
        assert_eq!(failed[0].message, "The agent said no.", "{step}");
        assert_eq!(
            teams.moves(&here("X"), Some(&here("Y"))).await,
            [],
            "{step}"
        );

        for id in ["X", "A", "B"] {
            assert_eq!(teams.lead_of(&here(id)).as_deref(), Some("Y"), "{step}");
        }
        assert_eq!(teams.team_of(&here("X")), None, "{step}");
        assert_eq!(teams.team_of(&here("Y")), Some(vec![]), "{step}");
        let told = what(&teams.told());
        let joined = told.iter().filter(|told| told.contains("joined"));
        assert_eq!(joined.count(), 3, "{step}: {told:?}");
        assert_eq!(told.len(), 8, "{step}: {told:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_was_lost_is_asked_for_again() {
    for step in ["report W", "set_lead W", "set_team L", "mail L"] {
        let teams = Teams::new(&[view("L"), view("W")], &[]).await;
        teams.world.here.fail(fails_once(step, ActError::Unknown));
        assert_eq!(
            teams.moves(&here("W"), Some(&here("L"))).await,
            [],
            "{step}"
        );
        let calls = teams.world.here.calls();
        let tries: Vec<&String> = calls.iter().filter(|c| c.starts_with(step)).collect();
        let joined = |call: &&&String| !step.starts_with("mail") || call.contains("joined");
        let tries: Vec<_> = tries.iter().filter(joined).collect();
        assert_eq!(tries.len(), 2, "{step}");
        assert_eq!(tries[0], tries[1], "{step}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_lead_that_is_gone_is_not_waited_for() {
    let here_now = [lead("L", &[]), worker("W", "L", json!({}))];
    let teams = Teams::new(&here_now, &[]).await;
    let mails = |call: &str| (call.starts_with("mail") || call.starts_with("set_team")).then(gone);
    teams.world.here.fail(mails);
    assert_eq!(teams.moves(&here("W"), None).await, []);
    assert_eq!(teams.lead_of(&here("W")), None);
}

#[tokio::test(start_paused = true)]
async fn moving_between_machines_keeps_the_names_right() {
    let teams = Teams::new(&[view("L")], &[view("V"), view("M")]).await;
    assert_eq!(teams.moves(&there("V"), Some(&here("L"))).await, []);
    assert_eq!(teams.team_of(&here("L")), Some(vec!["V".to_string()]));
    let named = &teams.seen(&here("L")).session.team.unwrap().elsewhere[0];
    let member = json!({"session": "V", "hub": HUB_THERE, "title": "V", "machine": "dev-box"});
    assert_eq!(json!(named), member);
    let lead = teams.seen(&there("V")).session.lead.unwrap();
    assert_eq!(
        (lead.machine.as_str(), lead.hub.as_str()),
        ("OFFICE-PC", "01HUB")
    );

    assert_eq!(teams.moves(&there("V"), Some(&there("M"))).await, []);
    assert_eq!(teams.team_of(&here("L")), None);
    assert_eq!(teams.team_of(&there("M")), Some(vec![]));
    assert_eq!(teams.moves(&there("V"), None).await, []);
    assert_eq!(teams.team_of(&there("M")), None);
}

#[tokio::test(start_paused = true)]
async fn teams_moving_into_each_other_do_not_wait_forever() {
    let here_now = [
        lead("L", &[]),
        worker("W", "L", json!({})),
        lead("M", &[]),
        worker("V", "M", json!({})),
    ];
    let teams = Teams::new(&here_now, &[]).await;
    let (w, v, l, m) = (here("W"), here("V"), here("L"), here("M"));
    let (one, other) = tokio::join!(teams.moves(&w, Some(&m)), teams.moves(&v, Some(&l)));
    assert_eq!((one, other), (vec![], vec![]));
    assert_eq!(teams.lead_of(&w).as_deref(), Some("M"));
    assert_eq!(teams.lead_of(&v).as_deref(), Some("L"));
    assert_eq!(
        teams
            .world
            .live
            .get(&Place::new(HERE, "L"))
            .unwrap()
            .session
            .lead,
        None
    );
}

#[tokio::test(start_paused = true)]
async fn a_move_that_was_done_though_its_answer_was_lost_is_told_of() {
    let there_now = [worker("V", "L", json!({}))];
    let here_now = [lead("L", &["V"]), view("M"), view("S")];
    let teams = Teams::new(&here_now, &there_now).await;
    let (v, m) = (there("V"), here("M"));
    let lost = |call: &str| call.starts_with("set_lead").then_some(ActError::Unknown);
    teams.world.there.fail(lost);
    let failed = teams.moves(&v, Some(&m)).await;
    assert_eq!((failed.len(), teams.told().len()), (1, 0));

    teams.world.disconnect();
    let away = |live: &LiveSessions| !live.is_online(THERE);
    teams.world.wait("the machine to go", away).await;
    assert_eq!(teams.moves(&here("S"), None).await, []);
    teams.world.connect();
    let is_back = |live: &LiveSessions| live.is_whole(THERE);
    teams.world.wait("the machine to be back", is_back).await;

    teams.world.there.fail(|_| None);
    let now_led = worker("V", "M", json!({}));
    teams
        .world
        .change_there("V", json!({ "lead": now_led["lead"] }));
    let has_moved = |seen: &Seen| seen.session.lead.as_ref().is_some_and(|l| l.session == "M");
    teams.world.wait_for(THERE, "V", has_moved).await;
    assert_eq!(teams.moves(&v, Some(&m)).await, []);
    let expected = ["L: V left, woken", "M: V joined, woken", "V: M leads"];
    assert_eq!(what(&teams.told()), expected);
    assert_eq!(teams.team_of(&here("L")), None);
    assert_eq!(teams.team_of(&m), Some(vec!["V".to_string()]));
    assert_eq!(teams.moves(&v, Some(&m)).await, []);
    assert_eq!(teams.told(), []);
}

#[tokio::test(start_paused = true)]
async fn one_that_moved_out_again_is_not_told_that_it_has_a_lead() {
    let teams = Teams::new(&[view("L"), view("W")], &[]).await;
    teams.world.here.fail(fails_once("mail W", refusal()));
    let failed = teams.moves(&here("W"), Some(&here("L"))).await;
    assert_eq!(failed.len(), 1);
    assert_eq!(teams.moves(&here("W"), None).await, []);
    assert_eq!(
        what(&teams.told()),
        ["L: W joined, woken", "L: W left, woken"]
    );
}

fn led_from_there(id: &str) -> serde_json::Value {
    let mut worker = worker(id, "V", json!({"turnRunning": true}));
    worker["lead"]["hub"] = json!(HUB_THERE);
    worker["lead"]["machine"] = json!("dev-box");
    worker
}

#[tokio::test(start_paused = true)]
async fn a_worker_leaves_a_lead_whose_machine_is_off_the_list() {
    let here_now = [led_from_there("OUT"), led_from_there("ON"), view("M")];
    let there_now = [lead("V", &["OUT", "ON"])];
    let teams = Teams::new(&here_now, &there_now).await;
    teams.world.take_off_the_list().await;

    assert_eq!(teams.moves(&here("OUT"), None).await, []);
    assert_eq!(teams.lead_of(&here("OUT")), None);
    assert_eq!(teams.told(), []);
    assert_eq!(teams.moves(&here("ON"), Some(&here("M"))).await, []);
    assert_eq!(teams.lead_of(&here("ON")).as_deref(), Some("M"));
    assert_eq!(what(&teams.told()), ["M: ON joined, woken", "ON: M leads"]);

    assert_eq!(teams.world.there.calls(), Vec::<String>::new());
    let disturbs = |call: &String| call.starts_with("stop") || call.starts_with("end");
    assert!(!teams.changing_calls().iter().any(disturbs));
    assert!(teams.seen(&here("OUT")).session.turn_running);
}

#[tokio::test(start_paused = true)]
async fn a_worker_stays_with_a_lead_whose_machine_is_only_offline() {
    let teams = Teams::with(|side, _, _| side.hold(&[led_from_there("W"), view("M")])).await;
    let offline = (409, "\"V\" is on dev-box, which is offline.".to_string());
    for to in [None, Some(&here("M"))] {
        assert_eq!(teams.refuses(&here("W"), to).await, offline);
    }
}

#[tokio::test(start_paused = true)]
async fn a_lead_off_the_list_does_not_get_what_it_could_not_be_told_before() {
    let here_now = [led_from_there("W"), view("M")];
    let teams = Teams::new(&here_now, &[lead("V", &["W"])]).await;
    teams.world.there.fail(fails_once("mail V", refusal()));
    assert_eq!(teams.moves(&here("W"), None).await.len(), 1);
    teams.world.take_off_the_list().await;
    assert_eq!(teams.moves(&here("W"), Some(&here("M"))).await, []);
    assert_eq!(what(&teams.told()), ["M: W joined, woken", "W: M leads"]);
}

#[tokio::test(start_paused = true)]
async fn a_lead_with_a_worker_off_the_list_stays_where_it_is() {
    let there_now = [worker("V", "L", json!({}))];
    let teams = Teams::new(&[lead("L", &["V"]), view("S")], &there_now).await;
    teams.world.take_off_the_list().await;
    let unknown = "\"V\" is on dev-box, which this Hub doesn't know.".to_string();
    let refused = teams.refuses(&here("L"), Some(&here("S"))).await;
    assert_eq!(refused, (409, unknown));
}
