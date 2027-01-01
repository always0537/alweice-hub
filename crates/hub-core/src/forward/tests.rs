use axum::http::HeaderValue;
use hub_base::testing::{App, JSON, PASSWORD, part_env};
use hub_base::{BaseHooks, Db};
use hub_machines::testing::remote::{Answer, serve};
use hub_machines::testing::rig::{route_to, test_row};

use super::OPAQUE;
use crate::auth::set_password;
use crate::rules::path_rules;
use crate::store;

fn is_forwarded(rest: &str) -> bool {
    super::is_forwarded(path_rules(), rest)
}

fn is_browser_only(rest: &str) -> bool {
    super::is_browser_only(path_rules(), rest)
}

fn policy_of(rest: &str, host: &str) -> HeaderValue {
    super::policy_of(path_rules(), rest, host)
}

#[test]
fn this_cores_own_routes_are_not_forwarded() {
    for rest in [
        "events",
        "hub/stop",
        "hub/update",
        "hub/update/x",
        "hub/update/now",
        "hub/update/cancel",
        "update/now",
        "update/cancel",
        "auth/state",
        "auth/login",
        "auth/logout",
        "auth",
        "activity",
        "lock",
        "unlock",
        "unlock/passkey",
        "devices",
        "devices/x",
        "passkey/x",
        "passkey",
        "push/x",
        "push",
        "x/../events",
        "./hub/stop",
        "files/link",
        "files/link/resolve",
        "files/view-token",
        "files/view-token/renew",
        "files/view-text",
        "transfers",
        "transfers/plan",
        "transfers/01JF/cancel",
        "launches",
        "hub-requests",
        "hub-requests/01J",
        "sessions/01J/mail",
        "sessions/01J/mail/",
        "sessions//mail",
        "view-pass",
    ] {
        assert!(!is_forwarded(rest), "{rest}");
    }
    for rest in [
        "hub",
        "sessions",
        "sessions/01J/messages",
        "sessions/mail",
        "sessions/mail/items",
        "sessions/01J/mails",
        "agents/A1/recent-folders",
        "agents",
        "dirs",
        "pictures/abc/view",
        "attachments",
        "attachments/abc.png",
        "machines",
        "eventsx",
        "lockers",
        "pushed",
        "hub/stopped",
        "hub/updates",
        "hub-requestsx",
        "authors",
        "files/list",
        "files/raw",
        "files/stat",
        "files/links",
        "files/view-tokens",
        "files/view-texts",
    ] {
        assert!(is_forwarded(rest), "{rest}");
    }
}

#[test]
fn sign_in_paths() {
    for (rest, raw) in [
        ("agents/sign-ins", "agents/sign-ins"),
        ("agents/x/sign-in", "agents/x/sign-in"),
        ("agents/x/sign-in/code", "agents/x/sign-in/code"),
        ("quotas/x/allow-extra", "quotas/x/allow-extra"),
        ("quotas/x/allow-extra", "quotas/x/allow%2Dextra"),
        ("agents/x/sign-in", "agents/x/sign%2Din"),
        ("agents/sign-ins", "%61gents/sign-ins"),
        ("agents/x/y/sign-in", "agents/x%2Fy/sign-in"),
        ("files/list", "f%69les/list"),
    ] {
        assert!(is_browser_only(rest) || is_browser_only(raw), "{raw}");
        assert!(is_forwarded(rest) && is_forwarded(raw), "{raw}");
    }
    for rest in [
        "agents",
        "agents/x",
        "agents/x/account",
        "agents/x/sign-in-other",
        "agents/sign-ins-other",
        "quotas",
        "sessions/x/sign-in",
        "filesystem",
    ] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

#[test]
fn prompt_paths() {
    for (rest, raw) in [
        ("agents/prompts", "agents/prompts"),
        ("agents/x/prompt", "agents/x/prompt"),
        ("agents/prompts", "agents/%70rompts"),
        ("agents/x/prompt", "%61gents/x/prompt"),
        ("agents/x/prompt", "agents/x%2Fprompt"),
        ("agents/x/y/prompt", "agents/x%2Fy/prompt"),
    ] {
        assert!(is_browser_only(rest) || is_browser_only(raw), "{raw}");
        assert!(is_forwarded(rest) && is_forwarded(raw), "{raw}");
    }
    for rest in ["agents", "agents/x", "agents/x/prompts", "agents/prompt"] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

#[test]
fn variable_paths() {
    for (rest, raw) in [
        ("variables", "variables"),
        ("variables/value", "variables/value"),
        ("variables/remove", "variables/remove"),
        ("variables", "%76ariables"),
        ("variables/value", "variables%2Fvalue"),
        ("variables/remove", "variables/%72emove"),
    ] {
        assert!(is_browser_only(rest) || is_browser_only(raw), "{raw}");
        assert!(is_forwarded(rest) && is_forwarded(raw), "{raw}");
    }
    for rest in ["variablesx", "variables/x"] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

#[test]
fn plugin_paths() {
    for (rest, raw) in [
        ("plugins", "plugins"),
        ("plugins/jobs", "plugins/jobs"),
        ("plugins/hub", "plugins/hub"),
        ("plugins/outside/x", "plugins/outside/x"),
        ("plugins/project", "plugins/project"),
        ("plugins/marketplaces", "plugins/marketplaces"),
        (
            "plugins/marketplaces/x/refresh",
            "plugins/marketplaces/x/refresh",
        ),
        (
            "plugins/installed/jira/agents/x",
            "plugins/installed/jira/agents/x",
        ),
        ("plugins", "%70lugins"),
        ("plugins/jobs", "plugins%2Fjobs"),
        ("plugins\u{0}/jobs", "plugins/jobs"),
    ] {
        assert!(is_browser_only(rest) || is_browser_only(raw), "{raw}");
        assert!(is_forwarded(rest) && is_forwarded(raw), "{raw}");
    }
    for rest in ["pluginsx", "plugin", "agents/plugins", "sessions/plugins"] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

#[test]
fn a_policy_is_the_one_this_core_gives_its_own() {
    let host = "hub.example";
    let policy = |rest: &str| policy_of(rest, host).to_str().unwrap().to_string();
    let picture = policy("pictures/0123456789abcdef0123456789abcdef/view");
    assert!(picture.starts_with("sandbox allow-scripts;"), "{picture}");
    assert!(
        picture.contains("frame-ancestors http://hub.example https://hub.example"),
        "{picture}"
    );
    assert!(
        picture.contains("connect-src https: wss: data: blob:"),
        "{picture}"
    );
    assert!(policy("files/raw").contains("img-src http://hub.example https://hub.example"));
    assert_eq!(policy("attachments/x.png"), "sandbox; default-src 'none'");
    for other in ["hub", "pictures/x", "pictures/x/view/y", "files/raw/x", "x"] {
        assert_eq!(policy(other), OPAQUE.to_str().unwrap(), "{other}");
    }
}

#[tokio::test]
async fn a_page_gives_no_run_to_another_machine() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(store::open(dir.path()).unwrap());
    set_password(&mut store::open(dir.path()).unwrap(), PASSWORD).unwrap();
    let (env, _) = part_env(dir.path(), None, db, BaseHooks::default());
    let deps = hub_machines::Deps {
        rules: path_rules().clone(),
        ..hub_machines::Deps::for_test(&env)
    };
    let part = hub_machines::assemble(&env, deps, hub_machines::Hooks::default());
    let part = part.await.unwrap();
    let app = App::new(part.router, &env.auth, path_rules().clone(), None);
    let cookie = app.sign_in().await;
    let remote = serve(|_, _| Answer::json(200, "{}")).await;
    let machines = &part.state.machines;
    let route = route_to(remote.port, &remote.token);
    machines.connect_for_test(test_row("b"), route).await;

    for (method, path) in [
        ("POST", "session-runs"),
        ("GET", "session-runs/01KE0000000000000000000001"),
        ("DELETE", "session-runs/01KE0000000000000000000001"),
    ] {
        let path = format!("/api/machines/b/api/{path}");
        let headers = [("Cookie", cookie.as_str()), JSON];
        let r = app.req(method, &path, &headers, "{}").await;
        assert_eq!((r.status, r.code().as_str()), (404, "NOT_FORWARDED"));
    }
    let asked = remote.seen().into_iter().map(|seen| seen.path);
    let of_runs: Vec<String> = asked.filter(|path| path.contains("session-runs")).collect();
    assert_eq!(of_runs, Vec::<String>::new());
    let r = app
        .as_browser("GET", "/api/machines/b/api/sessions/s1/items", &cookie)
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(remote.seen_at("/api/sessions/s1/items").len(), 1);
}
