use hub_base::paths::PathMatch::{Exact, Prefix, PrefixSuffix, SegmentsThenAny};
use hub_base::paths::{Forward, Limit, MESSAGE_BODY_LIMIT, PathRule};

use crate::messages::requests::REQUESTS_PATH;
use crate::service_tools::{CHANGES_PATH, LISTS_PATH};

/// The rules of the paths of the machines and of what goes with them.
pub fn rules() -> Vec<PathRule> {
    let mut rules = limits().to_vec();
    rules.extend(refused());
    rules
}

fn limits() -> [PathRule; 3] {
    let limit = |path| PathRule {
        limit: Some(Limit {
            bytes: MESSAGE_BODY_LIMIT,
            forwarded: false,
        }),
        ..PathRule::new(path)
    };
    [
        limit(PrefixSuffix("/api/sessions", "/mail")),
        // The answer may be the whole list of sessions.
        limit(Prefix(REQUESTS_PATH)),
        // The tools of every service.
        limit(Prefix(LISTS_PATH)),
    ]
}

/// The paths of this core alone. This core relays the `events`; only it updates a remote, with the
/// remote token (`hub/update`, PRD-35); the browser's devices and pushes are this core's;
/// `launches` says which sessions are this core's; only a Hub says which session a mail is from,
/// never a page; `hub-requests` holds what an agent there asked this Hub, and the answer; each Hub
/// gives its own sessions their tools (`service-tools`) and says when they change
/// (`service-changes`).
fn refused() -> impl Iterator<Item = PathRule> {
    [
        Exact("/api/events"),
        Prefix("/api/events/"),
        Exact("/api/hub/stop"),
        Prefix("/api/hub/stop/"),
        Exact("/api/hub/update"),
        Prefix("/api/hub/update/"),
        Exact("/api/push"),
        Prefix("/api/push/"),
        Exact("/api/launches"),
        Prefix("/api/launches/"),
        Exact("/api/hub-requests"),
        Prefix("/api/hub-requests/"),
        Exact(LISTS_PATH),
        Prefix("/api/service-tools/"),
        Exact(CHANGES_PATH),
        Prefix("/api/service-changes/"),
        Prefix("/api/devices"),
        SegmentsThenAny(&["api", "sessions", "*", "mail"]),
    ]
    .into_iter()
    .map(|path| PathRule {
        forward: Forward::Refused,
        ..PathRule::new(path)
    })
}
