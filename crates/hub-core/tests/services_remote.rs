#![cfg(feature = "test-hooks")]

//! The tools of the services one Hub is signed in to (PRD-72), for its sessions on other machines.
//! Hub A is signed in to a fake Jira and has the machine `b`, the core B in this process
//! (`connect_to`); B is signed in to nothing.

mod common;

use std::fs;

use common::live::{create_body, work_text};
use common::machines::{browser, connect_to};
use common::messages::{Hub, code, hub};
use common::services::service_tools;
use common::{JSON, Resp, TestCore, sha256};
use serde_json::{Value, json};

const SERVICES: &str = "x-alweice-services";

fn with_token(c: &TestCore, method: &str, path: &str, body: &str, list: Option<&str>) -> Resp {
    let bearer = c.bearer();
    let mut headers = vec![("Authorization", bearer.as_str()), JSON];
    headers.extend(list.map(|list| (SERVICES, list)));
    c.req(method, path, &headers, Some(body))
}

fn log(c: &TestCore) -> String {
    fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap_or_default()
}

/// A list with one tool, `jira_read`, which is on everywhere.
fn list() -> String {
    let tool = json!({"service": "Jira", "name": "jira_read", "title": null, "description": "",
        "inputSchema": {"type": "object"}, "annotations": null});
    let switches = json!({"off": [], "projects": {}});
    json!({"services": [{"tools": [tool], "switches": switches}]}).to_string()
}

fn list_path(number: &str) -> String {
    format!("/api/service-tools/{number}")
}

#[test]
fn taking_a_list() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "b", &b.c);
    let list = list();
    let path = list_path(&sha256(&list));
    let put = |path: &str, body: &str| with_token(&b.c, "PUT", path, body, None);
    let r = put(&path, &list);
    assert_eq!((r.status, r.body.as_str()), (204, ""));

    let bad = (400, "BAD_REQUEST".to_string());
    assert_eq!(code(&put(&path, &format!("{list} "))), bad);
    for other in [
        "",
        "[]",
        "{}",
        r#"{"services":[{}]}"#,
        r#"{"services":[{"tools":[]}]}"#,
    ] {
        assert_eq!(
            code(&put(&list_path(&sha256(other)), other)),
            bad,
            "{other}"
        );
    }
    let long = format!("{list}{}", " ".repeat(1024 * 1024));
    let too_large = (413, "PAYLOAD_TOO_LARGE".to_string());
    assert_eq!(code(&put(&list_path(&sha256(&long)), &long)), too_large);

    let r = browser(&b.c, &b.cookie, "PUT", &path, Some(&list));
    assert_eq!(code(&r), (403, "TOKEN_REQUIRED".to_string()));
    let there = format!("/api/machines/b{path}");
    let not_forwarded = (404, "NOT_FORWARDED".to_string());
    let r = browser(&a.c, &a.cookie, "PUT", &there, Some(&list));
    assert_eq!(code(&r), not_forwarded);
    let r = with_token(&a.c, "PUT", &there, &list, None);
    assert_eq!(code(&r), not_forwarded);
}

#[test]
fn a_launch_with_a_list() {
    let b = hub();
    let list = list();
    let number = sha256(&list);
    let r = with_token(&b.c, "PUT", &list_path(&number), &list, None);
    assert_eq!(r.status, 204, "{}", r.body);
    let given = |hub: &Hub, list: Option<&str>| {
        let body = create_body(&hub.agent, &work_text(&hub.c), "");
        let r = with_token(&hub.c, "POST", "/api/sessions", &body, list);
        assert_eq!(r.status, 201, "{}", r.body);
        let session: Value = r.json();
        service_tools(hub, &session)
    };
    let none: [&str; 0] = [];
    assert_eq!(given(&b, Some(&number)), ["jira_read"]);
    for without in [None, Some("x"), Some(&*number.to_uppercase())] {
        assert_eq!(given(&b, without), none);
    }
    assert!(!log(&b.c).contains("without the tools of the services"));
    let unknown = sha256("another list");
    assert_eq!(given(&b, Some(&unknown)), none);
    let line = format!("starts without the tools of the services: the list {unknown}");
    assert_eq!(log(&b.c).matches(&line).count(), 1);
}
