//! A core whose agents send each other messages (PRD-57): its sessions, what each agent was given
//! to read, and the tools as an agent calls them.

use serde_json::{Value, json};

use super::live::{
    self, add_agent, call_names, calls, create_body, delay, live, turn_done, wait_until, work_text,
    write_script,
};
use super::machines::browser;
use super::{JSON, Resp, TestCore, sign_in};

const LONG_TURN: u64 = 1_000_000;

/// A core on the script driver, with a signed-in browser and an agent.
pub struct Hub {
    pub c: TestCore,
    pub cookie: String,
    pub agent: String,
}

/// A prompt with `long` in it starts a turn that does not end; any other ends at once.
pub fn hub() -> Hub {
    hub_with(|_| {})
}

pub fn hub_with(configure: impl FnOnce(&mut TestCore)) -> Hub {
    let c = live::core_with(configure);
    let cookie = sign_in(&c);
    let agent = add_agent(&c, None, "Work");
    let hub = Hub { c, cookie, agent };
    hub.script(json!({}), json!({}), &[]);
    hub
}

impl Hub {
    /// Writes the script: `start` and `rest` as of [`live`], every new session with an id of its
    /// own, and a history for the sessions of `resumable`.
    pub fn script(&self, mut start: Value, mut rest: Value, resumable: &[&Value]) {
        start["agentSessionId"] = Value::Null;
        if rest.get("prompts").is_none() {
            rest["prompts"] = json!([
                {"match": "long", "steps": [delay(LONG_TURN)]},
                {"steps": [turn_done()]},
            ]);
        }
        let mut script = live(start, rest);
        for session in resumable {
            script["history"][session["agentSessionId"].as_str().unwrap()] =
                json!({"items": [], "title": null, "updatedAt": null});
        }
        write_script(&self.c, script);
    }

    pub fn page(&self, method: &str, path: &str, body: &str) -> Resp {
        browser(&self.c, &self.cookie, method, path, Some(body))
    }

    /// Starts a session of the Hub's own.
    pub fn start(&self, text: &str) -> Value {
        self.start_in(&self.agent, &work_text(&self.c), text)
    }

    /// The same with another agent, or in another folder.
    pub fn start_in(&self, agent: &str, cwd: &str, text: &str) -> Value {
        let body = create_body(agent, cwd, text);
        let r = self.page("POST", "/api/sessions", &body);
        assert_eq!(r.status, 201, "{}", r.body);
        r.json()
    }

    pub fn post(&self, session: &Value, what: &str, body: &str) -> Resp {
        let path = format!("/api/sessions/{}/{what}", id(session));
        self.page("POST", &path, body)
    }

    pub fn listed(&self, session: &Value) -> Value {
        let mut all = live::list(&self.c).into_iter();
        all.find(|s| s["id"] == session["id"]).expect("in the list")
    }

    pub fn end(&self, session: &Value) {
        assert_eq!(self.post(session, "end", "{}").status, 202);
        wait_until("the session to end", || {
            self.listed(session)["state"] == "ended"
        });
    }

    /// Waits until a turn runs, or none.
    pub fn turn(&self, session: &Value, runs: bool) {
        wait_until("the turn", || self.listed(session)["turnRunning"] == runs);
    }

    /// The calls that gave the session's agent something to read: the call and its text.
    pub fn given(&self, session: &Value) -> Vec<(String, String)> {
        calls(&self.c)
            .iter()
            .filter(|call| call["agentSessionId"] == session["agentSessionId"])
            .filter(|call| call["call"] == "prompt" || call["call"] == "add_prompt")
            .map(|call| {
                let text = |key: &str| call[key].as_str().unwrap().to_string();
                (text("call"), text("text"))
            })
            .collect()
    }

    pub fn starts(&self) -> usize {
        call_names(&self.c).iter().filter(|c| *c == "start").count()
    }

    /// Starts a session with the token; it and its launch.
    pub fn start_launched(&self) -> (Value, String) {
        self.start_given(None)
    }

    /// The same, naming the list of the services' tools it gets.
    pub fn start_given(&self, list: Option<&str>) -> (Value, String) {
        let bearer = self.c.bearer();
        let mut headers = vec![("Authorization", bearer.as_str()), JSON];
        headers.extend(list.map(|list| ("X-Alweice-Services", list)));
        let body = create_body(&self.agent, &work_text(&self.c), "");
        let r = self.c.req("POST", "/api/sessions", &headers, Some(&body));
        assert_eq!(r.status, 201, "{}", r.body);
        let launch = launch_of(&r).expect("a launch");
        (r.json(), launch)
    }

    /// The key the session's agent was started with last.
    pub fn key(&self, session: &Value) -> String {
        let guide = format!("{}.md", id(session));
        let calls = calls(&self.c);
        let mut launches = calls.iter().rev().map(|call| &call["agentMcp"]);
        let of_session = |mcp: &&Value| {
            let file = mcp["guideFile"].as_str();
            file.is_some_and(|file| file.ends_with(&guide))
        };
        let launch = launches.find(of_session).expect("a start with a key");
        launch["key"].as_str().unwrap().to_string()
    }

    pub fn tools(&self, session: &Value) -> Vec<String> {
        let result = self.mcp(session, "tools/list", json!({}));
        let tools = result["tools"].as_array().unwrap().iter();
        tools
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect()
    }

    pub fn mcp(&self, session: &Value, method: &str, params: Value) -> Value {
        let auth = format!("Bearer {}", self.key(session));
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let headers = [("Authorization", auth.as_str()), JSON];
        let r = self
            .c
            .req("POST", "/mcp", &headers, Some(&body.to_string()));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["result"].take()
    }

    /// Calls a tool as the session's agent; its text, and whether it is an error.
    pub fn tool(&self, session: &Value, name: &str, args: Value) -> Result<String, String> {
        let params = json!({"name": name, "arguments": args});
        let result = self.mcp(session, "tools/call", params);
        let text = result["content"][0]["text"].as_str().unwrap().to_string();
        if result["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }

    pub fn send(&self, from: &Value, to: &Value, text: &str) -> Result<String, String> {
        let args = json!({"session": to["id"], "text": text});
        self.tool(from, "send_message", args)
    }
}

pub fn id(session: &Value) -> &str {
    session["id"].as_str().unwrap()
}

/// The launch an answer gives.
pub fn launch_of(r: &Resp) -> Option<String> {
    let (_, launch) = r.header("x-alweice-launch")?.split_once(':')?;
    Some(launch.to_string())
}

/// The status and error code of an answer.
pub fn code(r: &Resp) -> (u16, String) {
    (r.status, r.code())
}
