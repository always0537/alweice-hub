//! `/api/agent-kinds` and `/api/agents*` over real HTTP, with the CLI's token, a temporary home
//! folder and a PATH that holds only the fake CLIs a test puts there.

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::quota::write_email;
use common::{JSON, Resp, TestCore, files_under};
use hub_platform::testing::{write_failing_cli, write_fake_cli};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PASSWORD: &str = "pw-Kq7!zR2w";

/// A core with a password, `~/.claude` and `~/.claude-person` folders, and a `claude` CLI.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    fs::create_dir(c.home().join(".claude")).unwrap();
    fs::create_dir(c.home().join(".claude-person")).unwrap();
    write_fake_cli(&c.bin(), "claude", "2.1.337 (Claude Code)").unwrap();
    c
}

fn get(c: &TestCore, path: &str) -> Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

fn send(c: &TestCore, method: &str, path: &str, body: &str) -> Resp {
    c.req(
        method,
        path,
        &[("Authorization", &c.bearer()), JSON],
        Some(body),
    )
}

fn add(c: &TestCore, kind: &str, dir: Option<&str>, name: &str) -> Resp {
    let body = json!({ "kind": kind, "dir": dir, "name": name }).to_string();
    send(c, "POST", "/api/agents", &body)
}

fn added(c: &TestCore, kind: &str, dir: Option<&str>, name: &str) -> Value {
    let r = add(c, kind, dir, name);
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn names(c: &TestCore) -> Vec<String> {
    let r = get(c, "/api/agents");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_string())
        .collect()
}

fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
    assert_eq!(r.json()["error"]["message"], message, "{}", r.body);
}

fn path_text(p: &Path) -> String {
    p.display().to_string()
}

#[test]
fn kinds() {
    let c = core();
    let r = get(&c, "/api/agent-kinds");
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        json!({"kinds": [
            {"kind": "claude", "kindName": "Claude Code", "customDir": true},
            {"kind": "agy", "kindName": "Antigravity CLI", "customDir": false},
            {"kind": "codex", "kindName": "Codex", "customDir": true},
        ]})
    );
}

#[test]
fn every_agent_route_needs_sign_in() {
    let c = core();
    for (method, path) in [
        ("GET", "/api/agent-kinds"),
        ("GET", "/api/agents"),
        ("GET", "/api/agents/scan"),
        ("POST", "/api/agents"),
        ("PATCH", "/api/agents/x"),
        ("DELETE", "/api/agents/x"),
        ("PUT", "/api/agents/default"),
        ("GET", "/api/agents/x/account"),
    ] {
        let headers: &[(&str, &str)] = if method == "GET" { &[] } else { &[JSON] };
        let body = (method != "GET").then_some("{}");
        let r = c.req(method, path, headers, body);
        assert_eq!(r.status, 401, "{method} {path}");
        assert_eq!(r.code(), "UNAUTHORIZED");
    }
}

#[test]
fn add_then_list() {
    let c = core();
    let a = added(&c, "claude", None, " work ");
    let default = c.home().join(".claude");
    assert_eq!(a["name"], "work");
    assert_eq!(a["kind"], "claude");
    assert_eq!(a["kindName"], "Claude Code");
    assert_eq!(a["isDefaultDir"], true);
    assert_eq!(a["dirPath"], path_text(&default));
    assert_eq!(a["status"], "not_signed_in");
    assert_eq!(a["hint"], "Run claude in a terminal to sign in");
    assert_eq!(a["id"].as_str().unwrap().len(), 26);

    let b = added(&c, "claude", Some("~/.claude-person/"), "Person");
    let person = c.home().join(".claude-person");
    assert_eq!(b["isDefaultDir"], false);
    assert_eq!(b["dirPath"], path_text(&person));
    assert_eq!(
        b["hint"],
        format!(
            "Run claude with CLAUDE_CONFIG_DIR={} to sign in",
            path_text(&person)
        )
    );

    let r = get(&c, "/api/agents");
    let agents = r.json()["agents"].as_array().unwrap().clone();
    assert_eq!(agents, [b, a]);
}

#[test]
fn bad_bodies_are_400() {
    let c = core();
    for body in [
        "not json",
        "[]",
        r#"{"dir": null, "name": "x"}"#,
        r#"{"kind": 1, "dir": null, "name": "x"}"#,
        r#"{"kind": "claude", "dir": null}"#,
        r#"{"kind": "claude", "name": "x"}"#,
        r#"{"kind": "claude", "dir": 3, "name": "x"}"#,
    ] {
        let r = send(&c, "POST", "/api/agents", body);
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(r.code(), "BAD_REQUEST", "{body}");
    }
    let r = send(&c, "PATCH", "/api/agents/x", r#"{"name": 1}"#);
    assert_eq!(r.code(), "BAD_REQUEST");
}

#[test]
fn add_errors() {
    let c = core();
    assert_error(
        &add(&c, "grok", None, "x"),
        400,
        "UNKNOWN_KIND",
        "Unknown agent type \"grok\".",
    );
    assert_error(
        &add(&c, "claude", None, &"x".repeat(41)),
        400,
        "INVALID_NAME",
        "Name must be 1–40 characters.",
    );
    assert_error(
        &add(&c, "claude", None, "   "),
        400,
        "INVALID_NAME",
        "Name must be 1–40 characters.",
    );
    assert_error(
        &add(&c, "claude", Some("relative/dir"), "x"),
        400,
        "DIR_NOT_ABSOLUTE",
        "Use a full path (or one starting with ~).",
    );
    assert_error(
        &add(&c, "agy", Some("~/elsewhere"), "x"),
        400,
        "DIR_NOT_SUPPORTED",
        "Antigravity CLI only supports its default folder.",
    );
    let missing = c.home().join(".claude-missing");
    assert_error(
        &add(&c, "claude", Some(&path_text(&missing)), "x"),
        400,
        "DIR_NOT_FOUND",
        &format!("Folder not found: {}", path_text(&missing)),
    );
    added(&c, "claude", None, "Work");
    assert_error(
        &add(&c, "claude", None, "other"),
        409,
        "DUPLICATE_DIR",
        &format!(
            "{} is already registered as \"Work\".",
            path_text(&c.home().join(".claude"))
        ),
    );
    // Picking ~/.claude from the candidates is the same folder.
    assert_eq!(
        add(&c, "claude", Some("~/.claude"), "other").code(),
        "DUPLICATE_DIR"
    );
    assert_error(
        &add(&c, "claude", Some("~/.claude-person"), "work"),
        409,
        "DUPLICATE_NAME",
        "An agent named \"work\" already exists.",
    );
    assert_eq!(names(&c), ["Work"]);
}

#[test]
fn a_default_folder_need_not_exist() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    for (kind, folder) in [
        ("claude", ".claude"),
        ("agy", ".gemini"),
        ("codex", ".codex"),
    ] {
        write_failing_cli(&c.bin(), kind, "Error: not signed in", 1).unwrap();
        let a = added(&c, kind, None, kind);
        assert_eq!(a["status"], "not_signed_in", "{kind}");
        assert_eq!(a["isDefaultDir"], true, "{kind}");
        let folder = c.home().join(folder);
        assert_eq!(a["dirPath"], path_text(&folder));
        assert!(!folder.exists(), "{kind}");
    }
}

#[test]
fn adding_the_same_folder_twice_at_once_saves_one() {
    let c = core();
    let port = c.port;
    let bearer = c.bearer();
    let results: Vec<u16> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..2)
            .map(|i| {
                let bearer = &bearer;
                s.spawn(move || {
                    let body = json!({ "kind": "claude", "dir": null, "name": format!("n{i}") })
                        .to_string();
                    common::req(
                        port,
                        "POST",
                        "/api/agents",
                        &[("Authorization", bearer), JSON],
                        Some(&body),
                    )
                    .status
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut sorted = results.clone();
    sorted.sort();
    assert_eq!(sorted, [201, 409], "{results:?}");
    assert_eq!(names(&c).len(), 1);
}

#[test]
fn agents_survive_a_restart() {
    let mut c = core();
    added(&c, "claude", None, "work");
    added(&c, "claude", Some("~/.claude-person"), "person");
    c.restart();
    assert_eq!(names(&c), ["person", "work"]);
}

#[test]
fn rename() {
    let c = core();
    let a = added(&c, "claude", None, "work");
    added(&c, "claude", Some("~/.claude-person"), "person");
    let path = format!("/api/agents/{}", a["id"].as_str().unwrap());
    let r = send(&c, "PATCH", &path, r#"{"name": " Job "}"#);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["name"], "Job");
    assert_eq!(r.json()["id"], a["id"]);
    assert_error(
        &send(&c, "PATCH", &path, r#"{"name": "PERSON"}"#),
        409,
        "DUPLICATE_NAME",
        "An agent named \"PERSON\" already exists.",
    );
    assert_error(
        &send(&c, "PATCH", &path, r#"{"name": ""}"#),
        400,
        "INVALID_NAME",
        "Name must be 1–40 characters.",
    );
    assert_error(
        &send(&c, "PATCH", "/api/agents/nope", r#"{"name": "x"}"#),
        404,
        "NOT_FOUND",
        "Agent not found.",
    );
    assert_eq!(names(&c), ["Job", "person"]);
}

fn hashes(dir: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = files_under(dir)
        .into_iter()
        .map(|p| {
            let digest = Sha256::digest(fs::read(&p).unwrap());
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            (path_text(&p), hex)
        })
        .collect();
    out.sort();
    out
}

#[test]
fn remove_touches_nothing_in_the_folder() {
    let c = core();
    let person = c.home().join(".claude-person");
    fs::write(person.join(".credentials.json"), "{}").unwrap();
    fs::write(person.join(".claude.json"), r#"{"oauthAccount": {}}"#).unwrap();
    fs::create_dir(person.join("projects")).unwrap();
    fs::write(person.join("projects").join("a.jsonl"), "line\n").unwrap();
    let a = added(&c, "claude", Some(&path_text(&person)), "person");
    assert_eq!(a["status"], "ok");
    assert_eq!(a["hint"], Value::Null);
    let before = hashes(&person);
    assert_eq!(before.len(), 3);

    let path = format!("/api/agents/{}", a["id"].as_str().unwrap());
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.body, "");
    assert_eq!(hashes(&person), before);
    assert!(names(&c).is_empty());
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_error(&r, 404, "NOT_FOUND", "Agent not found.");
}

#[test]
fn broken_agents_stay_listed_and_can_be_renamed_and_removed() {
    let c = core();
    let a = added(&c, "claude", Some("~/.claude-person"), "person");
    let person = c.home().join(".claude-person");
    fs::remove_dir(&person).unwrap();
    let r = get(&c, "/api/agents");
    let listed = &r.json()["agents"][0];
    assert_eq!(listed["status"], "dir_missing");
    assert_eq!(
        listed["hint"],
        format!(
            "{} no longer exists. Restore it, or remove this agent.",
            path_text(&person)
        )
    );
    // Fixed, then listed again: back to its real state.
    fs::create_dir(&person).unwrap();
    fs::write(person.join(".credentials.json"), "").unwrap();
    assert_eq!(get(&c, "/api/agents").json()["agents"][0]["status"], "ok");

    for entry in fs::read_dir(c.bin()).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let r = get(&c, "/api/agents");
    let listed = &r.json()["agents"][0];
    assert_eq!(listed["status"], "cli_not_found");
    assert_eq!(
        listed["hint"],
        "claude not found on PATH. Install it, then refresh."
    );
    let path = format!("/api/agents/{}", a["id"].as_str().unwrap());
    let r = send(&c, "PATCH", &path, r#"{"name": "renamed"}"#);
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["status"], "cli_not_found");
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_eq!(r.status, 204);
}

#[test]
fn scan_shows_known_clis_and_candidates_only() {
    let c = core();
    write_fake_cli(&c.bin(), "grok", "1.0.0").unwrap();
    fs::write(c.home().join(".claude-file"), "").unwrap();
    let r = get(&c, "/api/agents/scan");
    assert_eq!(r.status, 200, "{}", r.body);
    let body = r.json();
    let clis = body["clis"].as_array().unwrap();
    assert_eq!(clis.len(), 1, "{body}");
    assert_eq!(clis[0]["kind"], "claude");
    assert_eq!(clis[0]["kindName"], "Claude Code");
    assert_eq!(clis[0]["version"], "2.1.337");
    assert!(
        Path::new(clis[0]["path"].as_str().unwrap()).starts_with(c.bin()),
        "{body}"
    );
    assert_eq!(
        body["candidates"],
        json!([
            {"kind": "claude", "dir": null, "label": "~/.claude (default)"},
            {"kind": "claude", "dir": path_text(&c.home().join(".claude-person")),
             "label": "~/.claude-person"},
        ])
    );
    // Nothing was registered by scanning.
    assert!(names(&c).is_empty());
}

#[test]
fn listing_writes_nothing_to_the_log_then_or_while_idle() {
    let c = core();
    added(&c, "claude", None, "work");
    let log = c.data_dir().join("logs").join("core.log");
    let before = fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(get(&c, "/api/agents").status, 200);
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(fs::read_to_string(&log).unwrap_or_default(), before);
}

#[test]
fn without_a_home_folder_only_the_agent_routes_fail() {
    let mut c = core();
    c.no_home = true;
    c.restart();
    for path in ["/api/agents", "/api/agents/scan", "/api/agents/x/account"] {
        let r = get(&c, path);
        assert_eq!(r.status, 500, "{path}");
        assert_eq!(r.code(), "INTERNAL");
    }
    assert_eq!(add(&c, "claude", None, "x").status, 500);
    assert_eq!(get(&c, "/api/agent-kinds").status, 200);
    assert_eq!(c.get("/api/auth/state").status, 200);
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(log.contains("Cannot find the home folder."), "{log}");
}

fn default_id(c: &TestCore) -> Value {
    let r = get(c, "/api/agents");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["defaultAgentId"].clone()
}

#[test]
fn default_agent_is_set_cleared_and_survives_a_restart() {
    let mut c = core();
    let a = added(&c, "claude", None, "work");
    let b = added(&c, "claude", Some("~/.claude-person"), "person");
    assert_eq!(default_id(&c), Value::Null);

    let set = |c: &TestCore, id: &Value| {
        send(
            c,
            "PUT",
            "/api/agents/default",
            &json!({ "id": id }).to_string(),
        )
    };
    let r = set(&c, &a["id"]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "defaultAgentId": a["id"] }));
    assert_eq!(default_id(&c), a["id"]);
    // Another one takes its place.
    assert_eq!(set(&c, &b["id"]).status, 200);
    assert_eq!(default_id(&c), b["id"]);
    c.restart();
    assert_eq!(default_id(&c), b["id"]);

    assert_eq!(set(&c, &Value::Null).status, 200);
    assert_eq!(default_id(&c), Value::Null);

    assert_error(
        &set(&c, &json!("nope")),
        404,
        "NOT_FOUND",
        "Agent not found.",
    );
    assert_eq!(default_id(&c), Value::Null);
    for body in ["{}", r#"{"id": 3}"#, "[]", "x"] {
        let r = send(&c, "PUT", "/api/agents/default", body);
        assert_eq!(r.status, 400, "{body}: {}", r.body);
    }
}

#[test]
fn removing_the_default_agent_leaves_no_default() {
    let c = core();
    let a = added(&c, "claude", None, "work");
    let body = json!({ "id": a["id"] }).to_string();
    assert_eq!(send(&c, "PUT", "/api/agents/default", &body).status, 200);
    let path = format!("/api/agents/{}", a["id"].as_str().unwrap());
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(default_id(&c), Value::Null);
}

fn account_of(c: &TestCore, agent: &Value) -> Resp {
    get(
        c,
        &format!("/api/agents/{}/account", agent["id"].as_str().unwrap()),
    )
}

/// Two Claude agents, the default folder's signed in as `a@example.com` and
/// `~/.claude-person`'s as `b@example.com`.
fn two_accounts(c: &TestCore) -> (Value, Value) {
    write_email(&c.home().join(".claude.json"), "a@example.com");
    write_email(
        &c.home().join(".claude-person").join(".claude.json"),
        "b@example.com",
    );
    (
        added(c, "claude", None, "work"),
        added(c, "claude", Some("~/.claude-person"), "person"),
    )
}

#[test]
fn account_email_per_agent() {
    let c = core();
    let (work, person) = two_accounts(&c);
    for (agent, email) in [(&work, "a@example.com"), (&person, "b@example.com")] {
        let r = account_of(&c, agent);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json(), json!({ "email": email }));
    }
}

#[test]
fn account_email_is_read_on_each_request() {
    let c = core();
    let state = c.home().join(".claude.json");
    write_email(&state, "a@example.com");
    let a = added(&c, "claude", None, "work");
    assert_eq!(
        account_of(&c, &a).json(),
        json!({ "email": "a@example.com" })
    );
    write_email(&state, "c@example.com");
    assert_eq!(
        account_of(&c, &a).json(),
        json!({ "email": "c@example.com" })
    );
    fs::write(&state, r#"{"numStartups":3}"#).unwrap();
    let r = account_of(&c, &a);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "email": null }));
}

#[test]
fn account_email_of_a_broken_file_is_null() {
    let c = core();
    fs::write(c.home().join(".claude.json"), r#"{"oauthAccount": {"#).unwrap();
    let a = added(&c, "claude", None, "work");
    let r = account_of(&c, &a);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "email": null }));
}

#[test]
fn account_email_errors() {
    let c = core();
    assert_error(
        &get(&c, "/api/agents/nope/account"),
        404,
        "NOT_FOUND",
        "Agent not found.",
    );
    c.db()
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key) \
             VALUES ('gone1', 'gone', NULL, '', 'old', 'old')",
            [],
        )
        .unwrap();
    let r = get(&c, "/api/agents/gone1/account");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "email": null }));
}

#[test]
fn account_email_is_not_logged() {
    let c = core();
    let (work, person) = two_accounts(&c);
    assert_eq!(
        account_of(&c, &work).json(),
        json!({ "email": "a@example.com" })
    );
    assert_eq!(
        account_of(&c, &person).json(),
        json!({ "email": "b@example.com" })
    );
    fs::write(c.home().join(".claude.json"), r#"{"oauthAccount": {"#).unwrap();
    assert_eq!(account_of(&c, &work).json(), json!({ "email": null }));
    for file in files_under(&c.data_dir().join("logs")) {
        let text = String::from_utf8_lossy(&fs::read(&file).unwrap()).into_owned();
        for email in ["a@example.com", "b@example.com"] {
            assert!(!text.contains(email), "{} has {email}", file.display());
        }
    }
}
