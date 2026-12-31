#![cfg(feature = "test-hooks")]

mod common;

use common::machines::browser;
use common::plugins::{
    CHECK, INSTALLED, JOBS, LIST, MARKETPLACES, Repo, SKILL, VIA, add, assert_error,
    core_with_agents, install, jobs, own,
};
use common::{JSON, sign_in};
use hub_platform::dir_key;
use serde_json::json;

fn requests() -> Vec<(&'static str, &'static str, Option<&'static str>, u16)> {
    vec![
        ("GET", LIST, None, 200),
        ("GET", JOBS, None, 200),
        ("GET", "/api/plugins/outside/x", None, 404),
        (
            "PUT",
            "/api/plugins/project",
            Some(r#"{"project":"x","kind":"claude","plugin":"x","on":true}"#),
            404,
        ),
        ("POST", CHECK, Some("{}"), 202),
        ("POST", MARKETPLACES, Some(r#"{"url":"-x"}"#), 400),
        (
            "POST",
            "/api/plugins/marketplaces/x/refresh",
            Some("{}"),
            404,
        ),
        ("DELETE", "/api/plugins/marketplaces/x", None, 404),
        (
            "POST",
            INSTALLED,
            Some(r#"{"marketplace":"x","plugin":"x"}"#),
            404,
        ),
        (
            "PUT",
            "/api/plugins/installed/x/agents/x",
            Some(r#"{"on":true}"#),
            404,
        ),
        ("DELETE", "/api/plugins/installed/x", None, 404),
        ("POST", "/api/plugins/installed/x/update", Some("{}"), 404),
        (
            "POST",
            "/api/plugins/installed/x/agents/x/settle",
            Some("{}"),
            404,
        ),
        (
            "POST",
            "/api/plugins/move",
            Some(r#"{"marketplace":"x","plugin":"x","agents":[]}"#),
            404,
        ),
        (
            "POST",
            "/api/plugins/move",
            Some(r#"{"marketplace":"x","plugin":"x","agents":["x"],"project":"x"}"#),
            404,
        ),
        ("GET", "/api/plugins/sessions/x", None, 404),
        (
            "PUT",
            "/api/plugins/sessions/x/x",
            Some(r#"{"on":true}"#),
            404,
        ),
    ]
}

#[test]
fn only_an_unlocked_browser() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let market =
        json!({ "name": "qa-Zq81", "plugins": [{ "name": "jira-Zq81", "source": "./x" }] });
    add(&c, &cookie, &Repo::market(&c, "qa", &market, &[]).url());
    let bearer = c.bearer();
    let locked = sign_in(&c);
    let r = browser(&c, &locked, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body, status) in requests() {
        let send = |auth: &[(&str, &str)]| {
            let mut headers = auth.to_vec();
            headers.push(JSON);
            c.req(method, path, &headers, body)
        };
        let token = ("Authorization", bearer.as_str());
        for (auth, status, code) in [
            (vec![], 401, "UNAUTHORIZED"),
            (vec![VIA], 401, "UNAUTHORIZED"),
            (vec![token], 403, "BROWSER_ONLY"),
            (vec![token, ("X-Alweice-Via", "evil")], 403, "BROWSER_ONLY"),
            (vec![token, VIA, VIA], 403, "BROWSER_ONLY"),
            (vec![("Cookie", locked.as_str())], 423, "LOCKED"),
        ] {
            let r = send(&auth);
            assert_error(&r, status, code);
            assert!(!r.body.contains("Zq81"), "{}", r.body);
        }
        for auth in [vec![token, VIA], vec![("Cookie", cookie.as_str())]] {
            let r = send(&auth);
            assert_eq!(r.status, status, "{method} {path}: {}", r.body);
        }
    }

    let market = json!({ "name": "good", "plugins": [
        { "name": "good", "source": "./good" }, { "name": "there", "source": "./there" },
    ] });
    let files = [
        ("good/skills/a/SKILL.md", SKILL),
        ("there/skills/a/SKILL.md", "Another way"),
    ];
    let repo = Repo::market(&c, "good", &market, &files);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &id, "there", &[("skills/a/SKILL.md", SKILL)]);
    let switch = format!("{INSTALLED}/there/agents/{}", ids[0]);
    let settle = format!("{switch}/settle");
    let outside = format!("/api/plugins/outside/{}", ids[0]);
    let good = json!({ "marketplace": id, "plugin": "good" }).to_string();
    let insert = "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
                  VALUES ('s1', ?1, 'a1', ?2, 'x', 1)";
    let cwd = c.home().to_string_lossy().into_owned();
    c.db().execute(insert, [&ids[0], &cwd]).unwrap();
    fake.put("claude", own("good", Some("good"), "1.0.0", true));
    let to_move = json!({ "marketplace": id, "plugin": "good", "agents": ids }).to_string();
    let move_from_project = json!({ "marketplace": id, "plugin": "good", "agents": ids,
                                    "project": dir_key(&c.home()) });
    let move_from_project = move_from_project.to_string();
    let in_project = json!({ "project": dir_key(&c.home()), "kind": "claude",
                             "plugin": "there", "on": false });
    let in_project = in_project.to_string();
    let calls = fake.calls();
    let token = ("Authorization", bearer.as_str());
    for (method, path, body) in [
        (
            "POST",
            MARKETPLACES,
            Some(r#"{"url":"file:///no/such/repo"}"#),
        ),
        ("POST", INSTALLED, Some(good.as_str())),
        ("PUT", &switch, Some(r#"{"on":true}"#)),
        ("DELETE", "/api/plugins/installed/there", None),
        ("POST", "/api/plugins/installed/there/update", Some("{}")),
        ("POST", &settle, Some("{}")),
        ("POST", "/api/plugins/move", Some(&to_move)),
        ("POST", "/api/plugins/move", Some(&move_from_project)),
        ("GET", LIST, None),
        ("PUT", "/api/plugins/project", Some(in_project.as_str())),
        ("GET", &outside, None),
        ("GET", "/api/plugins/sessions/s1", None),
        (
            "PUT",
            "/api/plugins/sessions/s1/there",
            Some(r#"{"on":false}"#),
        ),
    ] {
        for auth in [vec![], vec![token], vec![("Cookie", locked.as_str())]] {
            let mut headers = auth;
            headers.push(JSON);
            let r = c.req(method, path, &headers, body);
            assert!([401, 403, 423].contains(&r.status), "{}", r.body);
            assert!(!r.body.contains("job"), "{}", r.body);
        }
    }
    assert!(jobs(&c, &cookie).is_empty());
    assert_eq!(fake.calls(), calls);
    let set = "SELECT count(*) FROM project_switches";
    let count = || -> i64 { c.db().query_row(set, [], |r| r.get(0)).unwrap() };
    assert_eq!(count(), 0);
    let body = Some(r#"{"on":false}"#);
    let r = browser(&c, &cookie, "PUT", "/api/plugins/sessions/s1/there", body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(count(), 1);
}
