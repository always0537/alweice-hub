use serde_json::json;

use super::*;
use crate::fake::{view, with};
use crate::session::Member;

const M: &str = "m1";

fn session(view: &Value) -> Session {
    Session::read(view).unwrap()
}

fn lead(session: &str) -> Value {
    json!({"session": session, "hub": "01HUB", "title": "Ship", "machine": "PC"})
}

fn list(seq: u64, views: &[Value]) -> Listing {
    Listing {
        sessions: views.iter().map(session).collect(),
        seq,
        run: "r1".to_string(),
    }
}

fn event(seq: u64, kind: &str, session: &str, data: Value) -> Event {
    Event {
        seq,
        kind: kind.to_string(),
        session: Some(session.to_string()),
        data,
        is_new: true,
    }
}

fn state(seq: u64, session: &str, turn_running: bool) -> Event {
    let data = json!({"state": "running", "turnRunning": turn_running, "background": []});
    event(seq, "session.state", session, data)
}

fn at(session: &str) -> Place {
    Place::new(M, session)
}

struct Fixture(LiveSessions);

impl Fixture {
    fn holding(seq: u64, views: &[Value]) -> Fixture {
        let fixture = Fixture(LiveSessions::default());
        fixture.0.set_online(M, true);
        fixture.read(seq, views);
        fixture
    }

    fn read(&self, seq: u64, views: &[Value]) {
        let begun = self.0.begin_read(M);
        self.finish(begun, seq, views);
    }

    fn finish(&self, begun: u64, seq: u64, views: &[Value]) {
        self.0
            .finish_read(M, begun, list(seq, views), Quotas::default());
    }

    fn hear(&self, event: Event) {
        self.0.event(M, &event);
    }

    fn get(&self, id: &str) -> Session {
        self.0.get(&at(id)).expect("a session").session
    }

    fn ids(&self) -> Vec<String> {
        let all = self.0.all().into_iter();
        all.map(|seen| seen.place.session).collect()
    }

    fn works(&self, id: &str) -> bool {
        self.0.get(&at(id)).expect("a session").is_working
    }

    fn lead_of(&self, id: &str) -> Option<String> {
        self.get(id).lead.map(|lead| lead.session)
    }
}

#[test]
fn events_change_what_is_known() {
    let live = Fixture::holding(5, &[view("S1")]);
    live.hear(event(6, "session.added", "S2", view("S2")));
    assert_eq!(live.ids(), ["S1", "S2"]);
    let renamed = with("S1", json!({"title": "new"}));
    live.hear(event(7, "session.updated", "S1", renamed));
    assert_eq!(live.get("S1").title, "new");
    live.hear(event(8, "session.patch", "S1", json!({"lead": lead("L")})));
    assert_eq!(live.lead_of("S1").as_deref(), Some("L"));
    assert_eq!(live.get("S1").title, "new");
    live.hear(state(9, "S1", true));
    assert!(live.get("S1").turn_running && live.works("S1"));
    live.hear(event(10, "session.removed", "S2", json!({})));
    assert_eq!(live.ids(), ["S1"]);
    live.hear(event(11, "session.patch", "S9", json!({"title": "nobody"})));
    assert_eq!(live.ids(), ["S1"]);

    let paused = |paused: Value| json!({"agentId": "A1", "quota": null, "paused": paused});
    let until = json!({"until": 9, "spending": false});
    let quota = |seq, data| Event {
        session: None,
        ..event(seq, QUOTA, "", data)
    };
    live.hear(quota(12, paused(until)));
    assert_eq!(live.0.paused(M, "A1").map(|pause| pause.until), Some(9));
    live.hear(quota(13, json!({"agentId": "A1", "quota": null})));
    assert_eq!(live.0.paused(M, "A1"), None);
}

#[test]
fn an_event_the_list_has_already_is_left_out() {
    let live = Fixture::holding(5, &[view("S1")]);
    live.hear(event(5, "session.patch", "S1", json!({"title": "old"})));
    assert_eq!(live.get("S1").title, "S1");
}

#[test]
fn what_comes_while_a_list_is_read_is_newer_than_the_list() {
    let live = Fixture::holding(5, &[view("S1"), view("S2")]);
    let begun = live.0.begin_read(M);
    live.hear(event(6, "session.patch", "S1", json!({"title": "older"})));
    live.hear(event(8, "session.patch", "S1", json!({"title": "newest"})));
    live.hear(event(9, "session.removed", "S2", json!({})));
    assert_eq!(live.get("S1").title, "newest");
    let listed = with("S1", json!({"title": "listed"}));
    live.finish(begun, 7, &[listed, view("S2")]);
    assert_eq!(live.get("S1").title, "newest");
    assert_eq!(live.ids(), ["S1"]);
}

#[test]
fn a_list_given_up_changes_nothing() {
    let live = Fixture::holding(5, &[view("S1")]);
    let old = live.0.begin_read(M);
    live.read(9, &[view("S2")]);
    live.finish(old, 6, &[view("S1")]);
    assert_eq!(live.ids(), ["S2"]);
}

#[test]
fn a_machine_away_keeps_its_sessions() {
    let live = Fixture::holding(5, &[view("S1")]);
    live.0.set_online(M, false);
    let seen = live.0.get(&at("S1")).unwrap();
    assert!(!seen.is_online);
    assert!(!live.0.is_whole(M));
    live.0.set_online(M, true);
    live.read(2, &[view("S2")]);
    assert_eq!(live.ids(), ["S2"]);
    live.0.forget(M);
    assert_eq!(live.ids(), Vec::<String>::new());
}

#[test]
fn the_events_of_another_run_count_from_the_start() {
    let live = Fixture::holding(50, &[view("S1")]);
    live.0.runs_as(M, "r1");
    live.hear(event(
        2,
        "session.patch",
        "S1",
        json!({"title": "same run"}),
    ));
    assert_eq!(live.get("S1").title, "S1");
    live.0.runs_as(M, "r2");
    live.hear(event(2, "session.patch", "S1", json!({"title": "new run"})));
    assert_eq!(live.get("S1").title, "new run");
}

#[test]
fn a_seed_is_only_for_a_machine_not_read_yet() {
    let live = LiveSessions::default();
    live.seed(M, list(50, &[view("S1")]));
    let seen = live.get(&at("S1")).unwrap();
    assert!(!seen.is_online && !live.is_whole(M));
    live.set_online(M, true);
    let begun = live.begin_read(M);
    live.finish_read(M, begun, list(1, &[view("S2")]), Quotas::default());
    live.seed(M, list(50, &[view("S1")]));
    assert!(live.get(&at("S1")).is_none());
}

#[test]
fn what_was_done_is_not_undone_by_what_was_said_before() {
    let live = Fixture::holding(5, &[view("S1"), view("S2")]);
    let reading = live.0.begin_read(M);
    let moved = with("S1", json!({"lead": lead("L")}));
    live.0.acted_on(M, session(&moved));
    live.0
        .opened(M, session(&with("W", json!({"lead": lead("L")}))));
    live.0.removed(&at("S2"));
    let done = |live: &Fixture| {
        assert_eq!(live.ids(), ["S1", "W"]);
        assert_eq!(live.lead_of("S1").as_deref(), Some("L"));
    };
    done(&live);
    live.hear(event(6, "session.patch", "S1", json!({"lead": null})));
    live.hear(event(7, "session.updated", "S2", view("S2")));
    done(&live);
    live.finish(reading, 7, &[view("S1"), view("S2")]);
    done(&live);

    let begun = live.0.begin_read(M);
    live.hear(event(11, "session.patch", "S1", json!({"lead": lead("N")})));
    done(&live);
    live.finish(begun, 10, &[moved, view("W")]);
    assert_eq!(live.lead_of("S1").as_deref(), Some("N"));
    assert_eq!(live.ids(), ["S1", "W"]);
    live.hear(event(12, "session.patch", "W", json!({"lead": lead("N")})));
    assert_eq!(live.lead_of("W").as_deref(), Some("N"));
}

#[test]
fn a_report_that_was_read_stays_read() {
    let report = |no, read| json!({"report": {"no": no, "read": read}});
    let live = Fixture::holding(5, &[with("W", report(3, 2))]);
    live.0.report_read(&at("W"), 3);
    let read = |live: &Fixture| {
        let report = live.get("W").report.unwrap();
        (report.no, report.read)
    };
    assert_eq!(read(&live), (3, 3));
    live.hear(event(6, "session.patch", "W", report(3, 2)));
    assert_eq!(read(&live), (3, 3));
    live.hear(event(7, "session.patch", "W", report(4, 2)));
    assert_eq!(read(&live), (4, 3));
}

#[test]
fn a_result_is_from_before_when_the_lead_came_back_after_it() {
    let report = |no| json!({"report": {"no": no, "read": 0}});
    let live = Fixture::holding(5, &[view("L"), with("W", report(1))]);
    let is_from_before = |live: &Fixture, no| live.0.is_from_before(&at("L"), &at("W"), no);
    assert!(!is_from_before(&live, 1));
    live.hear(event(6, "session.state", "L", json!({"state": "ended"})));
    live.hear(event(7, "session.patch", "W", report(2)));
    assert!(!is_from_before(&live, 2));
    live.hear(state(8, "L", false));
    assert!(is_from_before(&live, 2));
    assert!(!is_from_before(&live, 3));
    live.hear(state(9, "L", true));
    live.read(10, &[view("L"), with("W", report(2))]);
    assert!(is_from_before(&live, 2));
    live.hear(event(11, "session.patch", "W", report(3)));
    assert!(!is_from_before(&live, 3));
}

#[test]
fn a_new_worker_works_until_it_has_stopped() {
    let live = Fixture::holding(5, &[]);
    live.0.opened(M, session(&view("W")));
    assert!(live.works("W"));
    live.read(6, &[view("W")]);
    assert!(live.works("W"));
    live.hear(state(7, "W", true));
    live.hear(state(8, "W", false));
    assert!(!live.works("W"));

    live.0.opened(M, session(&view("V")));
    let stopped = with("V", json!({"report": {"no": 1, "read": 0}}));
    live.read(9, &[stopped]);
    assert!(!live.works("V"));
}

fn working(no: i64) -> Fixture {
    let report = json!({"turnRunning": true, "report": {"no": no, "read": no}});
    Fixture::holding(5, &[with("W", report)])
}

#[test]
fn a_worker_told_to_stop_does_not_work_from_then_on() {
    let live = working(2);
    live.0.told_to_stop(&at("W"));
    assert!(!live.works("W"));
    live.hear(state(6, "W", true));
    assert!(!live.works("W"));
    live.hear(state(7, "W", false));
    let read = json!({"report": {"no": 3, "read": 3}});
    live.hear(event(8, "session.patch", "W", read));
    assert!(!live.works("W"));
    live.hear(state(9, "W", true));
    assert!(live.works("W"));
}

#[test]
fn a_stop_that_failed_or_came_too_late_is_forgotten() {
    let live = working(2);
    live.0.told_to_stop(&at("W"));
    live.0.did_not_stop(&at("W"));
    assert!(live.works("W"));

    live.0.told_to_stop(&at("W"));
    let unread = json!({"report": {"no": 3, "read": 2}});
    live.hear(event(6, "session.patch", "W", unread));
    assert!(live.works("W"));
}

#[test]
fn work_in_the_background_counts_but_a_schedule_does_not() {
    let live = Fixture::holding(5, &[view("W")]);
    let background = |seq, kind: &str| {
        let data = json!({"state": "running", "turnRunning": false,
                          "background": [{"id": "b", "kind": kind}]});
        event(seq, "session.state", "W", data)
    };
    live.hear(background(6, "shell"));
    assert!(live.works("W"));
    live.hear(background(7, "scheduled"));
    assert!(!live.works("W"));
}

#[test]
fn only_what_teams_look_at_changes_the_teams() {
    let live = Fixture::holding(5, &[view("S1")]);
    let changes = |live: &Fixture| *live.0.team_changes().borrow();
    let before = changes(&live);
    live.hear(event(6, "session.patch", "S1", json!({"title": "new"})));
    live.hear(state(7, "S1", true));
    assert_eq!(changes(&live), before);
    let member: Member = serde_json::from_value(lead("L")).unwrap();
    live.hear(event(8, "session.patch", "S1", json!({"lead": member})));
    assert_eq!(changes(&live), before + 1);
    live.hear(event(9, "session.patch", "S1", json!({"asks": []})));
    assert_eq!(changes(&live), before + 1);
}

#[test]
fn a_new_name_of_an_agent_is_the_name_in_all_its_sessions() {
    let of_other = with("S3", json!({"agentId": "A2", "agentName": "Other"}));
    let live = Fixture::holding(5, &[view("S1"), view("S2"), of_other]);
    let names = |live: &Fixture| ["S1", "S2", "S3"].map(|id| live.get(id).agent_name);
    let renamed = |seq, name: &str| Event {
        session: None,
        ..event(seq, RENAMED, "", json!({"id": "A1", "name": name}))
    };
    live.hear(renamed(5, "Old"));
    assert_eq!(names(&live), ["Work", "Work", "Other"]);
    live.hear(renamed(6, "Office"));
    assert_eq!(names(&live), ["Office", "Office", "Other"]);
    let begun_before = view("S1");
    live.hear(event(7, "session.updated", "S1", begun_before));
    assert_eq!(names(&live), ["Office", "Office", "Other"]);
}

#[test]
fn a_machine_that_does_not_tell_of_a_rename_shows_it_in_a_view() {
    let live = Fixture::holding(5, &[view("S1"), view("S2")]);
    let updated = with("S1", json!({"agentName": "Home"}));
    live.hear(event(6, "session.updated", "S1", updated));
    assert_eq!(live.get("S1").agent_name, "Home");
    assert_eq!(live.get("S2").agent_name, "Home");
}
