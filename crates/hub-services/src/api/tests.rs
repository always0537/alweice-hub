use hub_base::testing::{
    JSON, PASSWORD, assert_error, browser, origin, sign_in, wait_until, with_token,
};

use super::*;
use crate::app::EnteredApp;
use crate::service::jira;
use crate::status::ServiceState;
use crate::testing::one_service::{OneService, app_with_secret, own_app};
use crate::testing::state_of;

fn read(slot: &Slot, body: Value) -> Result<EnteredApp, String> {
    read_app(Ok(Bytes::from(body.to_string())), slot).map_err(|refused| {
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        refused.message
    })
}

#[test]
fn what_is_read_of_an_app() {
    let slot = Slot::new(app_with_secret(jira()), Default::default());
    let app = |client_secret: Option<&str>| {
        Ok(EnteredApp {
            client_id: "12.34".to_string(),
            client_secret: client_secret.map(|secret| Secret(secret.to_string())),
        })
    };
    let refused = |message: &str| Err(message.to_string());
    let both = |secret: Value| json!({ "clientId": " 12.34", "clientSecret": secret });
    assert_eq!(read(&slot, both(json!(" me "))), app(Some("me")));
    assert_eq!(read(&slot, json!({ "clientId": "12.34" })), app(None));
    for secret in [json!(12), Value::Null] {
        let message = "\"clientSecret\" must be a string.";
        assert_eq!(read(&slot, both(secret)), refused(message));
    }
    let message = "The client secret must be 1 to 200 letters, digits or symbols, without spaces.";
    assert_eq!(read(&slot, both(json!(""))), refused(message));

    let slot = Slot::new(own_app(jira()), Default::default());
    let message = "Jira has no client secret here.";
    assert_eq!(read(&slot, both(json!("me"))), refused(message));
    assert_eq!(read(&slot, json!({ "clientId": "12.34" })), app(None));
}

#[test]
fn a_missing_secret_is_asked_for() {
    let one = OneService::with_app_secret();
    let r = now_set(&one.services(), &one.slot(), Err(NotSet::NoClientSecret));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let body = one
        .core
        .rt
        .block_on(axum::body::to_bytes(r.into_body(), 1024));
    let body = String::from_utf8(body.unwrap().to_vec()).unwrap();
    assert!(body.contains("\"Enter the client secret too.\""), "{body}");
}

#[test]
fn the_issuer_is_read_as_it_came() {
    let read = |body: Value| {
        let read = read_callback(Ok(Bytes::from(body.to_string())));
        read.map(|read| read.issuer).map_err(|e| e.message)
    };
    let issuer = "https://a.example/b/";
    let code = json!({ "state": "s", "code": "c", "iss": issuer });
    assert_eq!(read(code), Ok(Some(issuer.to_string())));
    let error = json!({ "state": "s", "error": "access_denied", "iss": issuer });
    assert_eq!(read(error), Ok(Some(issuer.to_string())));
    assert_eq!(read(json!({ "state": "s", "code": "c" })), Ok(None));
    let refused = Err("\"iss\" must be a string.".to_string());
    assert_eq!(
        read(json!({ "state": "s", "code": "c", "iss": 1 })),
        refused
    );
}

fn body_of(r: Response) -> Value {
    let body = axum::body::to_bytes(r.into_body(), 1024 * 1024);
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    let body = runtime.unwrap().block_on(body);
    serde_json::from_slice(&body.unwrap()).unwrap()
}

fn refused(r: Response) -> (u16, String) {
    let status = r.status().as_u16();
    let message = body_of(r)["error"]["message"].take();
    (status, message.as_str().unwrap().to_string())
}

fn signed_in() -> Option<Extension<Auth>> {
    let id_hash = "browser".to_string();
    Some(Extension(Auth::Cookie { id_hash }))
}

fn sent(body: Value) -> Result<Bytes, BytesRejection> {
    Ok(Bytes::from(body.to_string()))
}

#[test]
fn a_client_id_is_only_for_a_service_that_needs_one() {
    let not_found = (404, "Not found.".to_string());
    let put = |one: &OneService, id: &str| {
        let (state, id) = (State(one.core.state().clone()), Path(id.to_string()));
        let body = sent(json!({ "clientId": "12.34" }));
        one.core.rt.block_on(set_app(state, signed_in(), id, body))
    };
    let one = OneService::with_own_app();
    assert_eq!(refused(put(&one, "nope")), not_found);
    let r = put(&one, &one.slot().id);
    assert_eq!(r.status(), StatusCode::OK);
    let shown = body_of(r);
    assert_eq!(shown, serde_json::to_value(one.slot().view()).unwrap());
    assert_eq!(shown["app"]["clientId"], "12.34");

    let one = OneService::jira();
    assert_eq!(refused(put(&one, &one.slot().id)), not_found);
    assert_eq!(one.kept_app(), None);

    let r = now_set(&one.services(), &one.slot(), Err(NotSet::Connected));
    assert_eq!(refused(r), (409, "Disconnect Jira first.".to_string()));
}

#[test]
fn a_client_id_is_text() {
    let slot = Slot::new(own_app(jira()), Default::default());
    let message = "\"clientId\" must be a string.".to_string();
    assert_eq!(read(&slot, json!({})), Err(message));
}

#[test]
fn a_callback_brings_a_code_or_an_error() {
    let refused = read_callback(sent(json!({ "state": "s" }))).err().unwrap();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.message, "\"code\" must be a string.");
    let body = json!({ "state": "s", "error": "x", "errorDescription": "Why." });
    let read = read_callback(sent(body)).ok().unwrap().returned;
    assert!(matches!(
        read,
        Returned::Error { code, description } if code == "x" && description.as_deref() == Some("Why.")
    ));
}

#[test]
fn what_is_read_of_settings() {
    let read = |body: Value| read_settings(sent(body)).map_err(|refused| refused.message);
    let set = BTreeMap::from([
        ("a".to_string(), Setting::Off),
        ("b".to_string(), Setting::Ask),
        ("c".to_string(), Setting::Allow),
    ]);
    let body = json!({ "set": { "a": "off", "b": "ask", "c": "allow" } });
    assert_eq!(read(body), Ok(set));

    let setting = "Each setting must be \"off\", \"ask\" or \"allow\".";
    let object = "\"set\" must be an object.";
    for (body, message) in [
        (json!({ "set": { "a": "never" } }), setting),
        (json!({ "set": { "a": null } }), setting),
        (json!({ "set": { "a": "off", "b": 1 } }), setting),
        (json!({ "set": ["a"] }), object),
        (json!({}), object),
        (json!([]), "The body must be a JSON object."),
    ] {
        assert_eq!(read(body), Err(message.to_string()));
    }
}

#[test]
fn what_is_read_of_a_switch() {
    let read = |body: Value| read_switch(sent(body)).map_err(|refused| refused.message);
    let longest = "字".repeat(4096);
    let too_long = format!("{longest}x");
    let agent = json!({ "machine": "local", "agent": "a2", "on": false });
    let project = json!({ "machine": "local", "project": "p", "kind": "codex", "on": false });
    let but = |body: &Value, field: &str, value: Option<Value>| {
        let mut body = body.clone();
        match value {
            Some(value) => body[field] = value,
            None => drop(body.as_object_mut().unwrap().remove(field)),
        }
        body
    };
    let here = |switch| Ok(("local".to_string(), switch));
    let of_agent = |agent: &str, on| {
        let agent = agent.to_string();
        here(Switch::Agent { agent, on })
    };
    assert_eq!(read(agent.clone()), of_agent("a2", false));
    let long = but(&agent, "agent", Some(json!(longest)));
    assert_eq!(read(long), of_agent(&longest, false));
    for (value, on) in [
        (json!(true), Some(true)),
        (json!(false), Some(false)),
        (json!(null), None),
    ] {
        let (project_name, kind) = ("p".to_string(), "codex".to_string());
        let expected = here(Switch::Project {
            project: project_name,
            kind,
            on,
        });
        assert_eq!(read(but(&project, "on", Some(value))), expected);
    }

    let either = "Give either \"agent\", or \"project\" and \"kind\".";
    let bool_only = "\"on\" must be true or false.";
    let bool_or_null = "\"on\" must be true, false or null.";
    let length = |key: &str| format!("\"{key}\" must have 1 to 4096 characters.");
    let string = |key: &str| format!("\"{key}\" must be a string.");
    let text = |text: &str| Some(json!(text));
    let mut cases = vec![
        (json!([]), "The body must be a JSON object.".to_string()),
        (but(&agent, "project", text("p")), either.to_string()),
        (but(&agent, "kind", text("codex")), either.to_string()),
        (but(&agent, "agent", None), either.to_string()),
        (but(&project, "agent", text("a2")), either.to_string()),
        (but(&project, "project", None), string("project")),
        (but(&project, "kind", None), string("kind")),
        (but(&agent, "machine", None), string("machine")),
    ];
    for on in [None, Some(json!(null)), Some(json!("no")), Some(json!(0))] {
        cases.push((but(&agent, "on", on), bool_only.to_string()));
    }
    for on in [None, Some(json!("no")), Some(json!(0))] {
        cases.push((but(&project, "on", on), bool_or_null.to_string()));
    }
    for (body, keys) in [
        (&agent, &["machine", "agent"][..]),
        (&project, &["machine", "project", "kind"]),
    ] {
        for key in keys {
            cases.push((but(body, key, Some(json!(1))), string(key)));
            for id in ["", &too_long] {
                cases.push((but(body, key, text(id)), length(key)));
            }
        }
    }
    for (body, message) in cases {
        assert_eq!(read(body), Err(message));
    }
}

#[test]
fn only_what_is_there_can_be_changed() {
    let one = OneService::jira();
    let not_found = (404, "Not found.".to_string());
    let asked = || {
        let id = Path("nope".to_string());
        (State(one.core.state().clone()), signed_in(), id)
    };
    let (state, auth, id) = asked();
    let set = set_tools(state, auth, id, sent(json!({ "set": {} })));
    assert_eq!(refused(one.core.rt.block_on(set)), not_found);
    let (state, auth, id) = asked();
    let body = json!({ "machine": "local", "agent": "a1", "on": false });
    let set = set_switch(state, auth, id, sent(body));
    assert_eq!(refused(one.core.rt.block_on(set)), not_found);

    let no_tool = Err(NotSet::NoTool("nope".to_string()));
    let r = now_set(&one.services(), &one.slot(), no_tool);
    let message = "Jira has no tool \"nope\".".to_string();
    assert_eq!(refused(r), (400, message));
}

#[test]
fn only_a_browser_signed_in_here_turns_switches() {
    let one = OneService::jira();
    let core = &one.core;
    core.set_password(PASSWORD);
    let cookie = sign_in(core);
    let path = format!("/api/services/accounts/{}/switches", one.slot().id);
    let path = path.as_str();
    let off = json!({ "machine": "local", "agent": "a1", "on": false }).to_string();
    let off = Some(off.as_str());

    let r = core.req("PUT", path, &[("Origin", &origin(core)), JSON], off);
    assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    let r = with_token(core, "PUT", path, off);
    let message = "This is only for a signed-in browser.";
    assert_error(&r, 403, "BROWSER_ONLY", message);
    let r = browser(core, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let r = browser(core, &cookie, "PUT", path, off);
    assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    assert_eq!(one.count("service_agents"), 0);

    let cookie = sign_in(core);
    let r = browser(core, &cookie, "PUT", path, off);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(one.count("service_agents"), 1);
}

#[test]
fn each_request_is_for_one_account() {
    let mut one = OneService::with_app_secret();
    let second = one.add_account("jira", "second").id.clone();
    let core = &one.core;
    core.set_password(PASSWORD);
    let cookie = sign_in(core);
    let ask = |method: &str, rest: &str, body: Value| {
        let path = format!("/api/services/accounts/{second}/{rest}");
        let r = browser(core, &cookie, method, &path, Some(&body.to_string()));
        assert!(r.status < 300, "{}", r.body);
        r
    };
    let views = || serde_json::to_value(one.services().views()).unwrap();
    let first = views()[0]["accounts"][0].clone();
    let only_the_second_is_now = |answer: Value| {
        let accounts = views()[0]["accounts"].take();
        assert_eq!(accounts, json!([first, answer]));
        answer
    };

    let app = json!({ "clientId": "12.34", "clientSecret": "me" });
    let shown = only_the_second_is_now(ask("PUT", "app", app).json());
    assert_eq!(shown["app"]["clientId"], "12.34");
    let turn = json!({ "machine": "local", "agent": "a1", "on": true });
    let shown = only_the_second_is_now(ask("PUT", "switches", turn).json());
    let switches = json!({ "local": { "agents": { "a1": true }, "projects": {} } });
    assert_eq!(shown["switches"], switches);

    let url = ask("POST", "connect", json!({})).json()["url"].take();
    let url = url.as_str().unwrap();
    let back = json!({ "state": state_of(url), "code": one.fake.authorize(url) }).to_string();
    let r = browser(core, &cookie, "POST", CALLBACK_PATH, Some(&back));
    assert_eq!(r.json(), json!({ "service": "jira", "account": second }));
    let services = one.services();
    wait_until("the tools", || services.status()[1].listed_at.is_some());
    let set = json!({ "set": { "getJiraIssue": "off" } });
    let shown = only_the_second_is_now(ask("PUT", "tools", set).json());
    assert_eq!(shown["tools"][2]["setting"], "off");

    assert_eq!(ask("DELETE", "sign-in", json!({})).status, 204);
    let states = services.status().into_iter().map(|status| status.state);
    assert_eq!(states.collect::<Vec<_>>(), [ServiceState::Off; 2]);

    for (method, rest) in [
        ("PUT", "tools"),
        ("PUT", "switches"),
        ("PUT", "app"),
        ("POST", "connect"),
        ("DELETE", "sign-in"),
    ] {
        for place in ["accounts/nope", "jira"] {
            let path = format!("/api/services/{place}/{rest}");
            let r = browser(core, &cookie, method, &path, Some("{}"));
            assert_eq!(r.status, 404, "{method} {path}");
        }
    }
}

#[test]
fn adding_renaming_and_removing_an_account() {
    let one = OneService::jira();
    let core = &one.core;
    core.set_password(PASSWORD);
    let cookie = sign_in(core);
    let ask = |method: &str, path: &str, body: Value| {
        let r = browser(core, &cookie, method, path, Some(&body.to_string()));
        let body = match r.status {
            204 => Value::Null,
            _ => r.json(),
        };
        (r.status, body)
    };
    let refused = |answer: (u16, Value)| {
        let text = |key: &str| answer.1["error"][key].as_str().unwrap().to_string();
        (answer.0, text("code"), text("message"))
    };
    let conflict = |message: &str| (409, "CONFLICT".to_string(), message.to_string());
    let new = |name: &str| json!({ "service": "jira", "name": name, "about": "For work" });

    let (status, added) = ask("POST", ACCOUNTS_PATH, new("work"));
    assert_eq!((status, &added["name"]), (201, &json!("work")));
    let shown = serde_json::to_value(one.services().views()).unwrap();
    assert_eq!(shown[0]["accounts"][1], added);
    let same = refused(ask("POST", ACCOUNTS_PATH, new("Work")));
    assert_eq!(same, conflict("Another account of Jira has this name."));
    let (status, _) = ask("POST", ACCOUNTS_PATH, new("my work"));
    assert_eq!(status, 400);
    let of_none = json!({ "service": "nope", "name": "a", "about": "" });
    assert_eq!(ask("POST", ACCOUNTS_PATH, of_none).0, 404);

    let path = |id: &str| format!("{ACCOUNTS_PATH}/{id}");
    let work = path(added["id"].as_str().unwrap());
    let (status, renamed) = ask("PUT", &work, json!({ "name": "WORK", "about": "" }));
    let expected = (200, &json!("WORK"), &added["id"]);
    assert_eq!((status, &renamed["name"], &renamed["id"]), expected);
    let taken = refused(ask("PUT", &work, json!({ "name": "main", "about": "" })));
    assert_eq!(taken, conflict("Another account of Jira has this name."));
    let (status, _) = ask("PUT", &path("nope"), json!({ "name": "a", "about": "" }));
    assert_eq!(status, 404);

    one.sign_in_slot(&one.services().slots()[1], &one.fake);
    let connected = refused(ask("DELETE", &work, json!({})));
    assert_eq!(connected, conflict("Disconnect WORK first."));
    let first = path(&one.slot().id);
    assert_eq!(ask("DELETE", &first, json!({})).0, 204);
    assert_eq!(ask("DELETE", &first, json!({})).0, 204);
    assert_eq!(ask("DELETE", &path("nope"), json!({})).0, 204);
    one.sign_out();
    let last = refused(ask("DELETE", &work, json!({})));
    assert_eq!(last, conflict("Jira needs at least one account."));
}
