use serde_json::json;

use super::*;

fn whole() -> Value {
    json!({
        "id": "01MB", "agentId": "01JF", "agentName": "Work", "cwd": "/srv", "title": "Fix",
        "updatedAt": 7, "state": "waiting", "turnRunning": true, "owner": "self",
        "background": [{"id": "1", "kind": "shell"}, {"id": "2", "kind": "scheduled"}],
        "lead": {"session": "01MA", "hub": "01HUB", "title": "Ship", "machine": "PC"},
        "team": {"hub": "01HUB", "held": false, "elsewhere": []},
        "report": {"no": 4, "read": 3},
        "unread": {"01MA": 1},
        "asks": [{"requestId": "g1-q1", "to": "lead", "by": null, "note": null,
                  "request": {"title": "git push"}, "outcome": null}],
        "kindName": "ignored",
    })
}

#[test]
fn a_view_is_read_with_what_teams_need() {
    let session = Session::read(&whole()).unwrap();
    assert_eq!(session.id, "01MB");
    assert_eq!(session.state, SessionState::Waiting);
    assert_eq!((session.background, session.timers), (1, 1));
    assert_eq!(session.lead.unwrap().session, "01MA");
    assert_eq!(session.report, Some(Reports { no: 4, read: 3 }));
    assert_eq!(session.unread["01MA"], 1);
    assert_eq!(session.asks[0].to, WaitsFor::Lead);
    assert!(!session.asks[0].user_only);
}

#[test]
fn a_field_that_cannot_be_read_counts_as_missing() {
    let mut view = whole();
    view["lead"] = json!({"session": "01MA"});
    view["state"] = json!("asleep");
    view["asks"] = json!(["what", whole()["asks"][0]]);
    view["report"] = json!(4);
    let session = Session::read(&view).unwrap();
    assert_eq!((session.lead, session.report), (None, None));
    assert_eq!(session.state, SessionState::Ended);
    assert_eq!(session.asks.len(), 1);
    assert_eq!(Session::read(&json!({"title": "no id"})), None);
}

#[test]
fn a_patch_changes_only_what_it_names() {
    let mut session = Session::read(&whole()).unwrap();
    session.change(&json!({"lead": null, "report": null}));
    let mut expected = Session::read(&whole()).unwrap();
    expected.lead = None;
    expected.report = None;
    assert_eq!(session, expected);
}

#[test]
fn a_session_that_comes_back_says_so_and_what_holds_it_up() {
    let mut session = Session::read(&whole()).unwrap();
    assert!(!session.returning && !session.held_by_quota);
    session.change(&json!({"returning": true}));
    assert!(session.returning);
    let notes = json!([{"kind": "mode", "name": "", "why": ""}, {"kind": "quota"}]);
    session.change(&json!({"returning": false, "returnNotes": notes}));
    assert!(!session.returning && session.held_by_quota);
    session.change(&json!({"returnNotes": [{"kind": "model"}]}));
    assert!(!session.held_by_quota && !session.goes_on_later);
    session.change(&json!({"goesOnLater": true}));
    assert!(session.goes_on_later);
}
