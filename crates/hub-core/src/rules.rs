//! The rules of this core's paths ([`PathRules`]): what the request checks, the body limit and
//! the forwarding to other machines look up.

use std::sync::LazyLock;

use hub_base::paths::{Forward, Limit, PathMatch, PathRule, PathRules};

use crate::messages::requests::REQUESTS_PATH;
use crate::server::MESSAGE_BODY_LIMIT;
use crate::sessions_api::SESSIONS_PATH;

use PathMatch::{Exact, Prefix, PrefixSuffix, SegmentsThenAny};

#[cfg(test)]
mod tests;

pub(crate) fn path_rules() -> &'static PathRules {
    static RULES: LazyLock<PathRules> = LazyLock::new(|| PathRules::new(all()));
    &RULES
}

fn all() -> Vec<PathRule> {
    let mut rules = hub_files::rules();
    rules.extend(hub_agents::rules());
    rules.extend(hub_plugins::rules());
    rules.extend(hub_sessions::rules());
    rules.extend(limits());
    rules.extend(refused());
    rules
}

fn limits() -> [PathRule; 2] {
    let limit = |path| PathRule {
        limit: Some(Limit {
            bytes: MESSAGE_BODY_LIMIT,
            forwarded: false,
        }),
        ..PathRule::new(path)
    };
    [
        limit(PrefixSuffix(SESSIONS_PATH, "/mail")),
        // The answer may be the whole list of sessions.
        limit(Prefix(REQUESTS_PATH)),
    ]
}

/// The paths of this core alone. This core relays the `events`; only it updates a remote, with the
/// remote token (`hub/update`, PRD-35); the browser's sign-in, lock, devices and pushes are this
/// core's; the queue of `transfers` is only this core's (PRD-39 I11); `launches` says which
/// sessions are this core's; only a Hub says which session a mail is from, never a page;
/// `hub-requests` holds what an agent there asked this Hub, and the answer.
fn refused() -> Vec<PathRule> {
    [
        Exact("/api/events"),
        Prefix("/api/events/"),
        Exact("/api/hub/stop"),
        Prefix("/api/hub/stop/"),
        Exact("/api/hub/update"),
        Prefix("/api/hub/update/"),
        Exact("/api/auth"),
        Prefix("/api/auth/"),
        Exact("/api/activity"),
        Prefix("/api/activity/"),
        Exact("/api/lock"),
        Prefix("/api/lock/"),
        Exact("/api/passkey"),
        Prefix("/api/passkey/"),
        Exact("/api/push"),
        Prefix("/api/push/"),
        Exact("/api/transfers"),
        Prefix("/api/transfers/"),
        Exact("/api/launches"),
        Prefix("/api/launches/"),
        Exact("/api/hub-requests"),
        Prefix("/api/hub-requests/"),
        Prefix("/api/unlock"),
        Prefix("/api/devices"),
        SegmentsThenAny(&["api", "sessions", "*", "mail"]),
    ]
    .map(|path| PathRule {
        forward: Forward::Refused,
        ..PathRule::new(path)
    })
    .to_vec()
}
