#![cfg(feature = "testing")]

mod common;

use common::*;
use serde_json::{Value, json};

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
fn what_a_shell_asks_the_screen_is_answered() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    shell.print(b"secret\x1b[6n");
    wait_until("the answer", || shell.written() == b"\x1b[1;7R");
    let screen = c.terminals().screen(id(&terminal)).unwrap();
    let shown = String::from_utf8(screen.lock().unwrap().snapshot()).unwrap();
    assert!(shown.contains("secret"), "{shown:?}");
    assert!(!c.log().contains("secret"), "{}", c.log());
}

#[test]
fn a_shell_that_takes_no_input_still_shows_its_output() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    shell.hold_writes(true);
    shell.print(b"\x1b[6n");
    shell.print(b"later");
    let screen = c.terminals().screen(id(&terminal)).unwrap();
    wait_until("the output", || {
        let shown = screen.lock().unwrap().snapshot();
        String::from_utf8(shown).unwrap().contains("later")
    });
    assert_eq!(shell.written(), b"");
}

#[test]
fn a_terminal_that_cannot_start_leaves_nothing() {
    let c = start();
    let work = c.work("work");
    for cwd in [json!(c.home().join("gone")), json!("work"), json!("")] {
        let body = json!({ "shell": "powershell", "cwd": cwd });
        let r = c.ask("POST", TERMINALS, body);
        assert_error(&r, 400, "FOLDER_NOT_FOUND", "That folder doesn't exist.");
    }
    let body = json!({ "shell": "powershell.exe -c x", "cwd": work });
    let r = c.ask("POST", TERMINALS, body);
    let message = "That shell isn't available on this machine.";
    assert_error(&r, 400, "SHELL_NOT_FOUND", message);
    c.pty.fail_open(Some("no room".to_string()));
    let r = c.ask("POST", TERMINALS, new(&work));
    let message = "Couldn't start the shell: no room";
    assert_error(&r, 422, "TERMINAL_START_FAILED", message);

    assert_eq!(c.list(), Vec::<Value>::new());
    let options = c.read("/api/terminals/options");
    assert_eq!(options["lastShell"], json!(null));
    assert_eq!(options["folders"], json!([]));
    assert!(c.log().contains("no room"), "{}", c.log());
}

#[test]
fn a_terminal_that_cannot_be_kept_is_ended() {
    let c = start();
    c.db().execute_batch("DROP TABLE terminals").unwrap();
    let r = c.ask("POST", TERMINALS, new(&c.work("work")));
    assert_eq!((r.status, r.code().as_str()), (500, "INTERNAL"));
    assert_eq!(c.shell(0).ends(), 1);
    assert_eq!(c.list(), Vec::<Value>::new());
}

#[test]
fn options_remember_the_last_shell_and_folders() {
    let c = start();
    let options = c.read("/api/terminals/options");
    let shells = json!([
        { "id": "powershell", "name": "PowerShell" },
        { "id": "cmd", "name": "cmd" },
    ]);
    let nothing = json!({ "shells": shells, "lastShell": null, "folders": [] });
    assert_eq!(options, nothing);

    let folders: Vec<_> = (0..31).map(|n| c.work(&n.to_string())).collect();
    for folder in &folders {
        c.create(folder);
    }
    let body = json!({ "shell": "cmd", "cwd": folders[7] });
    assert_eq!(c.ask("POST", TERMINALS, body).status, 201);

    let options = c.read("/api/terminals/options");
    assert_eq!(options["lastShell"], "cmd");
    let listed = options["folders"].as_array().unwrap();
    let paths: Vec<_> = listed.iter().map(|f| f["path"].clone()).collect();
    let others = (1..31).rev().filter(|n| *n != 7);
    let expected = [7].into_iter().chain(others);
    let expected: Vec<_> = expected.map(|n| json!(folders[n])).collect();
    assert_eq!(paths, expected);
    assert_eq!(listed[0]["used"], 32);
}

#[test]
fn a_terminal_is_renamed_and_pinned() {
    let c = start();
    let work = c.work("work");
    let own = c.create(&work);
    let r = from_a_hub(&c, "POST", TERMINALS, "", new(&work));
    assert_eq!(r.status, 201, "{}", r.body);
    let others = r.json();

    for terminal in [own, others] {
        let path = path_of(&terminal);
        let change = |body: Value| {
            let r = c.ask("PATCH", &path, body);
            assert_eq!(r.status, 200, "{}", r.body);
            let changed = r.json();
            assert_eq!(changed["owner"], terminal["owner"]);
            assert_eq!(c.find(id(&terminal)), changed);
            changed
        };
        let longest = "字".repeat(200);
        assert_eq!(change(json!({ "name": longest }))["name"], json!(longest));
        assert_eq!(change(json!({ "name": " dev " }))["name"], "dev");
        let pinned_at = change(json!({ "pinned": true }))["pinnedAt"].clone();
        assert!(pinned_at.is_i64());
        c.clock.advance(5);
        let again = change(json!({ "pinned": true }));
        assert_eq!(again["pinnedAt"], pinned_at);
        let unpinned = change(json!({ "pinned": false }));
        assert_eq!(unpinned["pinnedAt"], json!(null));

        for name in ["  ".to_string(), "字".repeat(201)] {
            let r = c.ask("PATCH", &path, json!({ "name": name }));
            let message = "A name must be 1 to 200 characters.";
            assert_error(&r, 400, "BAD_REQUEST", message);
        }
        for body in [
            json!({}),
            json!({ "name": "x", "pinned": true }),
            json!({ "pinned": "yes" }),
            json!({ "shell": "cmd" }),
        ] {
            let r = c.ask("PATCH", &path, body);
            assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"));
        }
        assert_eq!(c.find(id(&terminal)), unpinned);
    }
    let r = c.ask("PATCH", "/api/terminals/nope", json!({ "name": "x" }));
    let message = "That terminal no longer exists.";
    assert_error(&r, 404, "TERMINAL_NOT_FOUND", message);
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
