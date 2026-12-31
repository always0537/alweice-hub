#![cfg(feature = "testing")]

use std::sync::Arc;

use hub_base::paths::PathRules;
use hub_base::testing::{JSON, PASSWORD, PartCore, assert_error, browser, sign_in};
use hub_pulls::testing::{FakeCalls, ONE};
use hub_pulls::{Deps, Hooks, PullsState};

const ROUTES: [(&str, &str); 5] = [
    ("GET", "/api/pulls"),
    ("POST", "/api/pulls/refresh"),
    ("GET", "/api/pulls/details?key=one:acme/web-app:1"),
    ("POST", "/api/pulls/merge"),
    ("POST", "/api/pulls/approve"),
];

fn start(calls: &FakeCalls) -> PartCore<PullsState, Hooks> {
    let hooks = Hooks {
        hosts: Some(vec![&ONE]),
    };
    let calls = calls.clone();
    PartCore::start(
        PathRules::new(hub_pulls::rules()),
        [hub_base::store::MIGRATIONS, hub_pulls::MIGRATIONS].concat(),
        hooks,
        move |env, hooks| {
            let env = env.clone();
            let calls = Arc::new(calls.clone());
            Box::pin(async move { hub_pulls::assemble(&env, Deps { calls }, hooks).await })
        },
    )
}

#[test]
fn only_a_browser_signed_in_here() {
    let calls = FakeCalls::default();
    calls.set_sign_in("one", Some(1));
    let core = start(&calls);
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    let body = Some("{\"maxAge\":0}");
    let bearer = core.bearer();
    let token = [("Authorization", bearer.as_str()), JSON];
    for (method, path) in ROUTES {
        let r = core.req(method, path, &[JSON], body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        for via in [&[][..], &[("x-alweice-via", "browser")]] {
            let r = core.req(method, path, &[&token, via].concat(), body);
            let message = "This is only for a signed-in browser.";
            assert_error(&r, 403, "BROWSER_ONLY", message);
        }
    }
    let r = browser(&core, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path) in ROUTES {
        let r = browser(&core, &cookie, method, path, body);
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    }
    assert!(calls.asked().is_empty());
}
