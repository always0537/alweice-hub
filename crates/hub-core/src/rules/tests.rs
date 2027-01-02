use axum::http::{HeaderMap, Method};
use hub_base::paths::Forward::{Allowed, BrowserOnly, Refused};

use super::path_rules;
use crate::guard::{UPLOAD_HEADER, is_upload_request};
use crate::server::body_limit_of;

const HOST: &str = "127.0.0.1:7801";

const K64: usize = 65_536;
const M1: usize = 1_048_576;
const M16: usize = 16_777_216;

const PICTURE_PAGE: &str = "sandbox allow-scripts; \
     default-src https: data: blob: 'unsafe-inline' 'unsafe-eval'; \
     script-src https: data: blob: 'unsafe-inline' 'unsafe-eval' \
     http://127.0.0.1:7801/picture-lib/ https://127.0.0.1:7801/picture-lib/; \
     connect-src https: wss: data: blob:; object-src 'none'; form-action 'none'; \
     base-uri 'none'; frame-ancestors http://127.0.0.1:7801 https://127.0.0.1:7801";
const RAW_FILE: &str = "sandbox; default-src 'none'; img-src http://127.0.0.1:7801 \
     https://127.0.0.1:7801 data:; style-src 'unsafe-inline'";
const PICTURE: &str = "sandbox; default-src 'none'";

#[test]
fn path_rules_match_the_rules_before_hub_base() {
    let table = [
        ("/mcp", (M1, K64), (false, false), Allowed, None),
        (
            "/api/sessions/s1/mail",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/sessions/x/y/mail",
            (M1, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/sessions/mail",
            (M1, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/sessionsx/mail",
            (M1, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/sessions/s1/mail/x",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/sessions//mail",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/sessions/s1/team",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/sessions/s1/team/lead",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/team-sessions",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/session-runs",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        ("/api/teams/move", (K64, K64), (false, false), Refused, None),
        (
            "/api/machines/x/script",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/sessions/s1/teams",
            (K64, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/hub-requests",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/hub-requests/r1",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/service-tools",
            (M16, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/service-tools/t1",
            (M16, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/service-changes",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/service-changes/x",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/hub-requestsx",
            (M1, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/agents/a1/prompt",
            (M1, M1),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/agents//prompt",
            (M1, M1),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/agents/a1/prompt/x",
            (K64, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/files/upload",
            (K64, K64),
            (true, true),
            BrowserOnly,
            None,
        ),
        (
            "/api/files/edit",
            (K64, K64),
            (true, true),
            BrowserOnly,
            None,
        ),
        ("/api/attachments", (K64, K64), (true, true), Allowed, None),
        (
            "/api/files/view-text",
            (K64, K64),
            (true, false),
            Refused,
            None,
        ),
        (
            "/api/files/transfer/part",
            (K64, K64),
            (true, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/files/transfer/file",
            (K64, K64),
            (true, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/files/upload/plan",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        ("/api/events", (K64, K64), (false, false), Refused, None),
        ("/api/events/x", (K64, K64), (false, false), Refused, None),
        ("/api/eventsx", (K64, K64), (false, false), Allowed, None),
        ("/api/hub/stop", (K64, K64), (false, false), Refused, None),
        ("/api/hub/stop/x", (K64, K64), (false, false), Refused, None),
        ("/api/hub/update", (K64, K64), (false, false), Refused, None),
        (
            "/api/hub/update/x",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        ("/api/update/now", (K64, K64), (false, false), Refused, None),
        ("/api/pulls", (K64, K64), (false, false), Refused, None),
        (
            "/api/pulls/merge",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        ("/api/pullsx", (K64, K64), (false, false), Allowed, None),
        ("/api/schedules", (K64, K64), (false, false), Refused, None),
        (
            "/api/schedules/x/run",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/schedule-scripts",
            (M1, K64),
            (false, false),
            Refused,
            None,
        ),
        ("/api/auth", (K64, K64), (false, false), Refused, None),
        ("/api/auth/state", (K64, K64), (false, false), Refused, None),
        ("/api/activity", (K64, K64), (false, false), Refused, None),
        ("/api/activity/x", (K64, K64), (false, false), Refused, None),
        ("/api/lock", (K64, K64), (false, false), Refused, None),
        ("/api/lock/x", (K64, K64), (false, false), Refused, None),
        ("/api/lockers", (K64, K64), (false, false), Allowed, None),
        ("/api/passkey", (K64, K64), (false, false), Refused, None),
        ("/api/passkey/x", (K64, K64), (false, false), Refused, None),
        ("/api/push", (K64, K64), (false, false), Refused, None),
        ("/api/push/x", (K64, K64), (false, false), Refused, None),
        ("/api/files/link", (K64, K64), (false, false), Refused, None),
        (
            "/api/files/link/x",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/files/view-token",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/files/view-token/x",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        (
            "/api/files/view-text/x",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        ("/api/transfers", (K64, K64), (false, false), Refused, None),
        (
            "/api/transfers/t1/cancel",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        ("/api/launches", (K64, K64), (false, false), Refused, None),
        ("/api/launches/x", (K64, K64), (false, false), Refused, None),
        ("/api/unlock", (K64, K64), (false, false), Refused, None),
        (
            "/api/unlock/passkey",
            (K64, K64),
            (false, false),
            Refused,
            None,
        ),
        ("/api/unlockx", (K64, K64), (false, false), Refused, None),
        ("/api/devices", (K64, K64), (false, false), Refused, None),
        ("/api/devices/d1", (K64, K64), (false, false), Refused, None),
        ("/api/devicesx", (K64, K64), (false, false), Refused, None),
        ("/api/files", (K64, K64), (false, false), BrowserOnly, None),
        (
            "/api/files/list",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        ("/api/filesx", (K64, K64), (false, false), Allowed, None),
        (
            "/api/plugins",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/plugins/a/b",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        ("/api/git", (K64, K64), (false, false), BrowserOnly, None),
        (
            "/api/git/changes",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        ("/api/gitx", (K64, K64), (false, false), Allowed, None),
        (
            "/api/agents/sign-ins",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/agents/sign-ins/x",
            (K64, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/agents/prompts",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/variables",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/variables/value",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/variables/remove",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/variables/x",
            (K64, K64),
            (false, false),
            Allowed,
            None,
        ),
        ("/api/variablesx", (K64, K64), (false, false), Allowed, None),
        (
            "/api/agents/a1/sign-in",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/agents/a1/sign-in/code",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/agents/a1/sign-in/x",
            (K64, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/quotas/a1/allow-extra",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/terminals",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/terminals/t1/start",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        ("/api/terminalsx", (K64, K64), (false, false), Allowed, None),
        (
            "/api/pictures/p1/view",
            (K64, K64),
            (false, false),
            Allowed,
            Some(PICTURE_PAGE),
        ),
        (
            "/api/pictures/p1/view/x",
            (K64, K64),
            (false, false),
            Allowed,
            None,
        ),
        (
            "/api/files/raw",
            (K64, K64),
            (false, false),
            BrowserOnly,
            Some(RAW_FILE),
        ),
        (
            "/api/files/raw/x",
            (K64, K64),
            (false, false),
            BrowserOnly,
            None,
        ),
        (
            "/api/attachments/a1.png",
            (K64, K64),
            (false, false),
            Allowed,
            Some(PICTURE),
        ),
        (
            "/api/attachments/a1.png/x",
            (K64, K64),
            (false, false),
            Allowed,
            None,
        ),
        ("/api/sessions", (K64, K64), (false, false), Allowed, None),
        ("/api/x", (K64, K64), (false, false), Allowed, None),
    ];
    let rules = path_rules();
    let mut marked = HeaderMap::new();
    marked.insert(UPLOAD_HEADER, "1".parse().unwrap());
    for (path, limit, upload, forward, policy) in table {
        assert_eq!(
            (rules.limit_of(path, false), rules.limit_of(path, true)),
            limit,
            "{path}"
        );
        assert_eq!(
            (rules.is_upload(path, false), rules.is_upload(path, true)),
            upload,
            "{path}"
        );
        assert_eq!(rules.forward_of(path), forward, "{path}");
        let given = rules.policy_of(path, HOST);
        assert_eq!(
            given.as_ref().map(|p| p.to_str().unwrap()),
            policy,
            "{path}"
        );

        let there = format!("/api/machines/m1{path}");
        assert_eq!(
            (body_limit_of(path), body_limit_of(&there)),
            limit,
            "{path}"
        );
        assert_eq!(
            (
                is_upload_request(&Method::PUT, path, &marked),
                is_upload_request(&Method::PUT, &there, &marked)
            ),
            upload,
            "{path}"
        );
    }
}

#[test]
fn only_picture_pages_take_a_view_pass() {
    let rules = path_rules();
    let takes = |path: &str| {
        (
            rules.takes_view_pass(path),
            rules.takes_view_pass(&format!("/api/machines/m1{path}")),
        )
    };
    assert_eq!(takes("/api/pictures/p1/view"), (true, true));
    for path in [
        "/api/pictures/p1",
        "/api/pictures/p1/view/",
        "/api/pictures/p1/view/x",
        "/api/files/raw",
        "/api/attachments/x.png",
        "/api/sessions",
        "/api/events",
        "/api/view-pass",
        "/api/machines/m2/api/pictures/p1/view",
    ] {
        let here = path.starts_with("/api/machines/");
        assert_eq!(takes(path), (here, false), "{path}");
    }
    assert!(!rules.takes_view_pass("/api/machines//api/pictures/p1/view"));
}
