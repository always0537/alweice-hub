use axum::http::HeaderValue;

use super::OPAQUE;
use crate::rules::path_rules;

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
    // Decoded, as sent: either being one is enough.
    for (rest, raw) in [
        ("agents/sign-ins", "agents/sign-ins"),
        ("agents/x/sign-in", "agents/x/sign-in"),
        ("agents/x/sign-in/code", "agents/x/sign-in/code"),
        ("quotas/x/allow-extra", "quotas/x/allow-extra"),
        ("quotas/x/allow-extra", "quotas/x/allow%2Dextra"),
        ("agents/x/sign-in", "agents/x/sign%2Din"),
        ("agents/sign-ins", "%61gents/sign-ins"),
        // One segment as sent, two once decoded.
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
    // Decoded, as sent: either being one is enough.
    for (rest, raw) in [
        ("agents/prompts", "agents/prompts"),
        ("agents/x/prompt", "agents/x/prompt"),
        ("agents/prompts", "agents/%70rompts"),
        ("agents/x/prompt", "%61gents/x/prompt"),
        ("agents/x/prompt", "agents/x%2Fprompt"),
        // One segment as sent, two once decoded.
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
    // Decoded, as sent: either being one is enough.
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
    // Decoded, as sent: either being one is enough.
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
        // Something else once decoded.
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
    assert!(policy("files/raw").contains("img-src http://hub.example https://hub.example"));
    assert_eq!(policy("attachments/x.png"), "sandbox; default-src 'none'");
    for other in ["hub", "pictures/x", "pictures/x/view/y", "files/raw/x", "x"] {
        assert_eq!(policy(other), OPAQUE.to_str().unwrap(), "{other}");
    }
}
