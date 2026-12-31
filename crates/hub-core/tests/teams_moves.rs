#![cfg(feature = "test-hooks")]

mod common;

use common::live::wait_until;
use common::machines::with_token;
use common::messages::{Hub, hub_with, id};
use common::{JSON, origin};
use serde_json::{Value, json};

const BY_BROWSER: [&str; 4] = [
    "/api/teams/move",
    "/api/teams/end",
    "/api/teams/remove",
    "/api/teams/take-over",
];
const BY_TOKEN_TOO: &str = "/api/teams/remove-agent";

fn with_teams() -> Hub {
    hub_with(|c| c.teams = Some(true))
}

fn place(session: &Value) -> Value {
    json!({"machine": "local", "id": id(session)})
}

fn told(hub: &Hub, session: &Value, state: &str) -> usize {
    let state = format!("\"state\":\"{state}\"");
    let given = hub.given(session).into_iter();
    given.filter(|(_, text)| text.contains(&state)).count()
}

#[test]
fn a_session_moves_in_and_out() {
    let hub = with_teams();
    let (lead, worker) = (hub.start(""), hub.start("long"));
    hub.turn(&worker, true);
    let starts = hub.starts();
    for (to, team, state) in [(place(&lead), true, "joined"), (Value::Null, false, "left")] {
        let body = json!({"session": place(&worker), "to": to}).to_string();
        let r = hub.page("POST", "/api/teams/move", &body);
        assert_eq!((r.status, r.json()), (200, json!({"failed": []})));
        let expected = if team {
            lead["id"].clone()
        } else {
            Value::Null
        };
        let moved = hub.listed(&worker);
        assert_eq!(moved["lead"]["session"], expected);
        assert_eq!(moved["turnRunning"], true);
        assert_eq!(hub.listed(&lead)["team"].is_object(), team);
        wait_until("the lead to be told", || told(&hub, &lead, state) == 1);
    }
    assert_eq!(hub.starts(), starts);
    assert_eq!(hub.given(&worker).len(), 1, "no turn of its own began");
}

#[test]
fn who_may_change_teams() {
    let hub = with_teams();
    let page_origin = origin(&hub.c);
    let bearer = hub.c.bearer();
    for path in BY_BROWSER {
        let headers = [JSON, ("Origin", page_origin.as_str())];
        let r = hub.c.req("POST", path, &headers, Some("{}"));
        assert_eq!((r.status, r.code().as_str()), (401, "UNAUTHORIZED"));
        let r = with_token(&hub.c, "POST", path, Some("{}"));
        let refused = (r.status, r.code());
        assert_eq!(refused, (403, "BROWSER_ONLY".to_string()), "{path}");
        let r = hub.page("POST", path, "{}");
        assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"));
    }
    for (headers, status) in [
        (vec![JSON, ("Origin", page_origin.as_str())], 401),
        (vec![JSON, ("Authorization", bearer.as_str())], 400),
    ] {
        let r = hub.c.req("POST", BY_TOKEN_TOO, &headers, Some("{}"));
        assert_eq!(r.status, status, "{}", r.body);
    }
    assert_eq!(hub.page("POST", "/api/lock", "{}").status, 204);
    for path in BY_BROWSER.into_iter().chain([BY_TOKEN_TOO]) {
        let r = hub.page("POST", path, "{}");
        assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"), "{path}");
    }

    let off = common::messages::hub();
    for path in BY_BROWSER.into_iter().chain([BY_TOKEN_TOO]) {
        let r = off.page("POST", path, "{}");
        assert_eq!((r.status, r.code().as_str()), (404, "NOT_FOUND"), "{path}");
    }
}
