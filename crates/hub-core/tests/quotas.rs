//! `GET /api/quotas` and `agent.quota` over real HTTP (DESIGN-17 I3, I5). Every agent's
//! sessions run on the script driver (`TestCore::session_script`); nothing here reads a real
//! quota: the only source is the windows a scripted turn brings.

#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;

#[test]
fn quotas_need_sign_in() {
    let c = core();
    let r = c.req("GET", "/api/quotas", &[], None);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");
    // The same body as any other `/api/*` read.
    let other = c.req("GET", "/api/sessions", &[], None);
    assert_eq!(r.body, other.body);

    let r = get(&c, "/api/quotas");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["quotas"], serde_json::json!([]));
    assert!(r.json()["seq"].is_u64(), "{}", r.body);
}
