#![cfg(feature = "testing")]

mod common;

use common::*;
use serde_json::json;

#[test]
fn a_terminal_starts_in_the_folder() {
    let c = start();
    let work = c.work("work");
    let r = c.ask("POST", TERMINALS, new(&work.join(".")));
    assert_eq!(r.status, 201, "{}", r.body);
    let terminal = r.json();
    let expected = json!({
        "id": terminal["id"],
        "name": "PowerShell",
        "shell": "powershell",
        "cwd": work,
        "folder": terminal["folder"],
        "state": "running",
        "busy": false,
        "endReason": null,
        "owner": "self",
        "createdAt": START,
        "lastTypedAt": null,
        "pinnedAt": null,
    });
    assert_eq!(terminal, expected);
    let key = hub_platform::dir_key(&work);
    assert_eq!(terminal["folder"]["key"], json!(key));
    assert_eq!(c.find(id(&terminal))["name"], "PowerShell");

    let shell = c.shell(0);
    assert_eq!((shell.shell(), shell.cwd()), ("powershell".into(), work));
    assert_eq!(shell.sizes(), [(80, 24)]);
    let data_dir = c.data_dir().into_os_string();
    assert_eq!(
        shell.env(),
        [("ALWEICE_HUB_TERMINAL".to_string(), data_dir)]
    );
}

#[test]
fn only_browsers_use_terminals() {
    let c = start();
    let work = c.work("work");
    let bearer = c.bearer();
    let token = [("Authorization", bearer.as_str()), JSON];
    let via = [&token[..], &[("X-Alweice-Via", "browser")]].concat();
    let requests: Vec<_> = PATHS
        .iter()
        .map(|(method, path)| {
            let body = match *method {
                "GET" | "DELETE" => None,
                "PATCH" => Some(json!({ "name": "x" }).to_string()),
                _ if *path == TERMINALS => Some(new(&work).to_string()),
                _ => Some("{}".to_string()),
            };
            (*method, *path, body)
        })
        .collect();
    for (method, path, body) in &requests {
        let body = body.as_deref();
        let r = c.req(method, path, &[JSON], body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        let r = c.req(method, path, &token, body);
        let message = "This is only for a signed-in browser.";
        assert_error(&r, 403, "BROWSER_ONLY", message);
    }
    assert_eq!(c.pty.opened().len(), 0);
    for (method, path, body) in &requests {
        let r = c.req(method, path, &via, body.as_deref());
        let known = !path.contains("/nope");
        assert_eq!(known, r.status < 300, "{method} {path}: {}", r.body);
        assert!(known || r.code() == "TERMINAL_NOT_FOUND", "{}", r.body);
    }

    let r = c.ask("POST", "/api/lock", json!({}));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body) in &requests {
        let r = browser(&c, &c.cookie, method, path, body.as_deref());
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    }
}

const PATHS: &[(&str, &str)] = &[
    ("GET", TERMINALS),
    ("GET", "/api/terminals/options"),
    ("POST", TERMINALS),
    ("PATCH", "/api/terminals/nope"),
    ("DELETE", "/api/terminals/nope"),
    ("POST", "/api/terminals/nope/start"),
    ("POST", "/api/terminals/nope/take-over"),
];
