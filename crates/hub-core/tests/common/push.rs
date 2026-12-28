//! Web Push seen from outside (`hub_machines::testing::push`), and sessions whose notices are
//! pushed.

pub use hub_machines::testing::push::*;
use serde_json::{Value, json};

use super::TestCore;
use super::live::{self, create, create_body, list, on_prompt, turn_done, work_text, write_script};

/// A script whose sessions each get a new agent id; prompts make turns with `steps`.
pub fn new_ids(steps: Value) -> Value {
    live::live(json!({"agentSessionId": null}), on_prompt(steps))
}

/// Starts a session from the web app (`cookie`), which makes it this core's own; its turn makes
/// `steps`. Its id.
pub fn page_session(c: &TestCore, cookie: &str, agent: &str, steps: Value) -> String {
    write_script(c, new_ids(steps));
    let body = create_body(agent, &work_text(c), "Fix login bug");
    let r = with_cookie(c, "POST", "/api/sessions", cookie, Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

/// [`page_session`] whose turn ends well.
pub fn page_done_session(c: &TestCore, cookie: &str, agent: &str) -> String {
    page_session(c, cookie, agent, json!([turn_done()]))
}

/// Starts a session with the token, which makes it another Hub's; its turn makes `steps`. Its id.
pub fn session(c: &TestCore, agent: &str, steps: Value) -> String {
    write_script(c, new_ids(steps));
    create(c, agent, "Fix login bug")["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// [`session`] whose turn ends well.
pub fn done_session(c: &TestCore, agent: &str) -> String {
    session(c, agent, json!([turn_done()]))
}

/// The title `GET /api/sessions` lists for session `id`.
pub fn listed_title(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))["title"]
        .clone()
}
