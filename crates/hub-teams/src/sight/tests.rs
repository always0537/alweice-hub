use serde_json::{Value, json};

use super::*;
use crate::fake::{view, with};

fn session(view: Value) -> Session {
    Session::read(&view).unwrap()
}

fn worker(id: &str, lead: &str) -> Session {
    let lead = json!({"session": lead, "hub": "01HUB", "title": "Ship", "machine": "PC"});
    session(with(id, json!({ "lead": lead })))
}

fn everyone() -> Vec<Session> {
    vec![
        session(view("ALONE")),
        session(view("LEAD")),
        worker("W1", "LEAD"),
        worker("W2", "LEAD"),
        session(view("OTHER")),
        worker("V1", "OTHER"),
    ]
}

fn seen_by(id: &str) -> Vec<String> {
    let all = everyone();
    let by = all.iter().find(|session| session.id == id);
    let seen = all.iter().filter(|other| sees(by, other));
    seen.map(|session| session.id.clone()).collect()
}

#[test]
fn a_lead_sees_the_leads_and_its_own_workers() {
    assert_eq!(seen_by("LEAD"), ["ALONE", "LEAD", "W1", "W2", "OTHER"]);
    assert_eq!(seen_by("ALONE"), ["ALONE", "LEAD", "OTHER"]);
}

#[test]
fn a_worker_sees_its_lead_and_the_workers_of_the_same_team() {
    assert_eq!(seen_by("W1"), ["LEAD", "W1", "W2"]);
    assert_eq!(seen_by("V1"), ["OTHER", "V1"]);
}

#[test]
fn a_session_not_known_sees_only_leads() {
    assert_eq!(seen_by("NOBODY"), ["ALONE", "LEAD", "OTHER"]);
}
