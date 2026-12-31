use hub_base::paths::PathRules;
use hub_base::testing::{PASSWORD, PartCore, START, browser, sign_in, wait_until};
use hub_folders::Folders;
use hub_platform::pty::{FakePtyHost, Program};

use super::*;
use crate::terminals::tests::{Hub, elsewhere};
use crate::testing::migrations;
use crate::{Deps, Hooks, assemble};

fn read(body: Value) -> Result<Change, String> {
    let read = read_change(body.as_object().unwrap());
    read.map_err(|refused| {
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        refused.message
    })
}

#[test]
fn what_is_read_of_a_change() {
    let longest = "字".repeat(200);
    for (sent, name) in [(" dev ", "dev"), (&longest, &longest)] {
        let change = read(json!({ "name": sent }));
        assert!(matches!(change, Ok(Change::Name(read)) if read == *name));
    }
    for pinned in [true, false] {
        let change = read(json!({ "pinned": pinned }));
        assert!(matches!(change, Ok(Change::Pinned(read)) if read == pinned));
    }
    for name in ["  ".to_string(), "字".repeat(201)] {
        let refused = read(json!({ "name": name })).err().unwrap();
        assert_eq!(refused, "A name must be 1 to 200 characters.");
    }
    for body in [
        json!({}),
        json!({ "name": "x", "pinned": true }),
        json!({ "pinned": "yes" }),
        json!({ "shell": "cmd" }),
    ] {
        let refused = read(body).err().unwrap();
        let message = "Send either \"name\" or \"pinned\", which must be true or false.";
        assert_eq!(refused, message);
    }
}

#[test]
fn another_hub_is_given_its_launch() {
    let hub = Hub::new();
    let header = |made: (TerminalView, Option<Launch>)| {
        let r = launched(StatusCode::CREATED, made);
        assert_eq!(r.status(), StatusCode::CREATED);
        let header = r.headers().get("x-alweice-launch");
        header.map(|value| value.to_str().unwrap().to_string())
    };
    assert_eq!(header(hub.create_as(&Caller::Here).unwrap()), None);
    let made = hub.create_as(&elsewhere(None)).unwrap();
    let launch = made.1.as_ref().unwrap().as_str();
    let expected = format!("{}:{launch}", made.0.id);
    assert_eq!(header(made), Some(expected));
}

fn started(pty: &FakePtyHost) -> PartCore<TerminalsState, Hooks> {
    let pty = pty.clone();
    let rules = PathRules::new(crate::rules());
    PartCore::start(rules, migrations(), Hooks::default(), move |env, hooks| {
        let (env, pty) = (env.clone(), Arc::new(pty.clone()));
        Box::pin(async move {
            let folders = Folders::new(env.db.clone(), None, |_, _| {});
            assemble(&env, Deps { pty, folders }, hooks).await
        })
    })
}

#[test]
fn what_a_browser_asks_is_done() {
    let pty = FakePtyHost::default();
    let core = started(&pty);
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    let ask = |method: &str, path: &str, body: Value| {
        let r = browser(&core, &cookie, method, path, Some(&body.to_string()));
        (
            r.status,
            serde_json::from_str(&r.body).unwrap_or(Value::Null),
        )
    };
    let body = json!({ "shell": "cmd", "cwd": core.home() });
    let (status, made) = ask("POST", TERMINALS_PATH, body);
    assert_eq!((status, &made["state"]), (201, &json!("running")));
    let path = format!("{TERMINALS_PATH}/{}", made["id"].as_str().unwrap());

    let (status, changed) = ask("PATCH", &path, json!({ "name": "dev" }));
    assert_eq!((status, &changed["name"]), (200, &json!("dev")));
    let (status, changed) = ask("PATCH", &path, json!({ "pinned": true }));
    assert_eq!((status, &changed["pinnedAt"]), (200, &json!(START)));
    let (status, taken) = ask("POST", &format!("{path}/take-over"), json!({}));
    assert_eq!((status, &taken["owner"]), (200, &json!("self")));
    let start = || ask("POST", &format!("{path}/start"), json!({}));
    let (status, running) = start();
    let code = &running["error"]["code"];
    assert_eq!((status, code), (409, &json!("TERMINAL_RUNNING")));

    pty.opened()[0].exit();
    let terminals = &core.state().terminals;
    wait_until("the end", || !terminals.is_any_running());
    let (status, again) = start();
    assert_eq!((status, &again["state"]), (200, &json!("running")));

    let shell = &pty.opened()[1];
    let name = "node.exe".to_string();
    shell.set_programs(vec![Program { pid: 7, name }]);
    for query in ["", "?force=0", "?x=force=1"] {
        let (status, busy) = ask("DELETE", &format!("{path}{query}"), json!({}));
        let code = &busy["error"]["code"];
        assert_eq!((status, code), (409, &json!("TERMINAL_BUSY")));
    }
    assert_eq!(shell.ends(), 0);
    let removed = ask("DELETE", &format!("{path}?force=1"), json!({}));
    assert_eq!(removed, (204, Value::Null));
    assert_eq!(shell.ends(), 1);
}
