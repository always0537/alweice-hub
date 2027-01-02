use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hub_services::testing::{FakeService, first_account, tool};
use serde_json::{Value, json};

use super::live::{add_agent, items, wait_until};
use super::messages::{Hub, hub_with, id};
use super::plugins::{Repo, repo_key};
use super::{JSON, TestCore, sha256};

pub const HUB_TOOLS: [&str; 14] = [
    "render_html",
    "list_sessions",
    "send_message",
    "list_agents",
    "create_worker",
    "stop_worker",
    "end_worker",
    "answer_worker",
    "ask_user",
    "list_schedules",
    "create_schedule",
    "update_schedule",
    "delete_schedule",
    "control_schedule",
];

pub fn hub_with_jira(configure: impl FnOnce(&mut TestCore)) -> (Hub, FakeService) {
    let fake = FakeService::start();
    fake.set_tools(["read", "write"].map(tool).to_vec());
    let hub = hub_with(|c| {
        c.services = Some(vec![fake.service()]);
        configure(c);
    });
    fake.sign_in(&hub.c, &hub.cookie);
    (hub, fake)
}

pub fn path(hub: &Hub, rest: &str) -> String {
    let account = first_account(&hub.c, &hub.cookie, "jira");
    format!("/api/services/accounts/{account}/{rest}")
}

pub fn set(hub: &Hub, tool: &str, setting: &str) {
    let body = json!({ "set": { tool: setting } }).to_string();
    let r = hub.page("PUT", &path(hub, "tools"), &body);
    assert_eq!(r.status, 200, "{}", r.body);
}

pub fn switch(hub: &Hub, body: Value) {
    let r = hub.page("PUT", &path(hub, "switches"), &body.to_string());
    assert_eq!(r.status, 200, "{}", r.body);
}

pub fn other_claude(hub: &Hub) -> String {
    let dir = hub.c.home().join(".claude-other");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
    add_agent(&hub.c, dir.to_str(), "Other")
}

pub fn repo(hub: &Hub) -> (PathBuf, String) {
    let dir = Repo::new(&hub.c, "one", &[("a.txt", "a")]).dir;
    let key = repo_key(&dir);
    (dir, key)
}

pub fn service_tools(hub: &Hub, session: &Value) -> Vec<String> {
    let mut tools = hub.tools(session);
    let others = tools.split_off(HUB_TOOLS.len());
    assert_eq!(tools, HUB_TOOLS);
    others
}

pub fn tool_list() -> String {
    let tool = |name: &str| {
        json!({"service": "Jira", "name": name, "title": null, "description": "",
            "inputSchema": {"type": "object"}, "annotations": null})
    };
    let tools = ["jira_read", "jira_write"].map(tool);
    let account = json!({
        "service": "jira",
        "serviceName": "Jira",
        "account": {"id": "4f0c", "name": "main"},
        "about": "",
        "tools": tools,
        "switches": {"startsOn": true, "agents": {}, "projects": {}},
    });
    json!({"services": [account]}).to_string()
}

pub fn give(hub: &Hub, list: &str) -> String {
    let number = sha256(list);
    let bearer = hub.c.bearer();
    let headers = [("Authorization", bearer.as_str()), JSON];
    let path = format!("/api/service-tools/{number}");
    let r = hub.c.req("PUT", &path, &headers, Some(list));
    assert_eq!(r.status, 204, "{}", r.body);
    number
}

pub struct Call {
    pub socket: TcpStream,
    answer: JoinHandle<Result<String, String>>,
}

impl Call {
    pub fn start(hub: &Hub, session: &Value, tool: &str) -> Call {
        let params = json!({"name": tool, "arguments": {"key": "A-1"}});
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
        let body = body.to_string();
        let port = hub.c.port;
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\n\
             Content-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            hub.key(session),
            body.len()
        );
        let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
        socket.write_all(request.as_bytes()).unwrap();
        let mut reading = socket.try_clone().unwrap();
        let wait = Some(Duration::from_secs(20));
        reading.set_read_timeout(wait).unwrap();
        let answer = thread::spawn(move || {
            let mut text = String::new();
            let _ = reading.read_to_string(&mut text);
            let (_, body) = text.split_once("\r\n\r\n").ok_or("no answer")?;
            let body: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
            let result = &body["result"];
            let text = result["content"][0]["text"].as_str().unwrap().to_string();
            if result["isError"] == true {
                Err(text)
            } else {
                Ok(text)
            }
        });
        Call { socket, answer }
    }

    pub fn outcome(self) -> Result<String, String> {
        self.answer.join().unwrap()
    }
}

pub fn questions(hub: &Hub, session: &Value) -> Vec<(String, String)> {
    let view = items(&hub.c, id(session));
    let text = |value: &Value| value.as_str().unwrap().to_string();
    let pending = view["pending"].as_array().unwrap().iter();
    pending
        .map(|r| (text(&r["requestId"]), text(&r["title"])))
        .collect()
}

pub fn asked(hub: &Hub, session: &Value, count: usize) -> String {
    wait_until("the question", || questions(hub, session).len() == count);
    questions(hub, session).pop().unwrap().0
}
