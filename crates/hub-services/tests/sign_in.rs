#![cfg(feature = "testing")]

mod common;

use common::*;
use serde_json::json;

fn routes(core: &TestCore) -> [(&'static str, String); 3] {
    let of_account = |rest: &str| format!("/api/services/accounts/{}/{rest}", account(core));
    [
        ("POST", of_account("connect")),
        ("POST", "/api/services/callback".to_string()),
        ("DELETE", of_account("sign-in")),
    ]
}

#[test]
fn only_a_browser_signed_in_here() {
    let (core, cookie, fake) = start_with_jira();
    let routes = routes(&core);
    for (method, path) in &routes {
        let r = core.req(method, path, &[JSON], Some("{}"));
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        let bearer = core.bearer();
        let headers = [("Authorization", bearer.as_str()), JSON];
        for via in [&[][..], &[("x-alweice-via", "browser")]] {
            let r = core.req(method, path, &[&headers, via].concat(), Some("{}"));
            let message = "This is only for a signed-in browser.";
            assert_error(&r, 403, "BROWSER_ONLY", message);
        }
    }
    let r = browser(&core, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path) in &routes {
        let r = browser(&core, &cookie, method, path, Some("{}"));
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    }
    assert!(fake.seen(Step::Probe).is_empty());
}

const OVER: &str = "This sign-in is over. Start it again.";

#[test]
fn signing_in_is_kept() {
    let (mut core, cookie, fake) = start_with_jira();
    let url = page(&core, &cookie);
    let r = come_back(&core, &cookie, &fake, &url);
    assert_eq!(
        (r.status, r.json()),
        (200, json!({ "service": "jira", "account": account(&core) }))
    );
    let form = &fake.seen(Step::Exchange)[0].body;
    assert_eq!(form["code_verifier"].as_str().unwrap().len(), 43);
    let back = format!("{}/services/callback", origin(&core));
    assert_eq!(form["redirect_uri"], back);
    assert_eq!(form["resource"], fake.service().url);

    core.restart_on_same_port();
    unlock(&core, &cookie);
    assert_eq!(kept_refresh_token(&core), Some(fake.newest_refresh_token()));
}

#[test]
fn a_sign_in_that_is_over() {
    let (mut core, cookie, fake) = start_with_jira();
    let over = |r: Resp| assert_error(&r, 409, "SIGN_IN_OVER", OVER);

    let url = page(&core, &cookie);
    let unknown = url.replace("state=", "state=x");
    over(come_back(&core, &cookie, &fake, &unknown));

    let other = sign_in(&core);
    over(come_back(&core, &other, &fake, &url));

    let newer = page(&core, &cookie);
    over(come_back(&core, &cookie, &fake, &url));

    core.clock.advance(15 * 60);
    unlock(&core, &cookie);
    over(come_back(&core, &cookie, &fake, &newer));

    let url = page(&core, &cookie);
    core.restart_on_same_port();
    unlock(&core, &cookie);
    over(come_back(&core, &cookie, &fake, &url));
    assert!(fake.seen(Step::Exchange).is_empty());

    let url = page(&core, &cookie);
    assert_eq!(come_back(&core, &cookie, &fake, &url).status, 200);
    over(come_back(&core, &cookie, &fake, &url));
    assert_eq!(fake.seen(Step::Exchange).len(), 1);
}
