//! The rules of this core's paths ([`PathRules`]): what the request checks, the body limit and
//! the forwarding to other machines look up.

use std::sync::LazyLock;

use hub_base::paths::{Forward, Limit, PathMatch, PathRule, PathRules, Upload};

use crate::agent_mcp::MCP_PATH;
use crate::attachments::api::{POLICY as PICTURE_POLICY, UPLOAD_PATH as PICTURE_UPLOAD_PATH};
use crate::files::edit::EDIT_PATH;
use crate::files::transfer::{FILE_PATH, PART_PATH};
use crate::files::upload::UPLOAD_PATH;
use crate::files::view::TEXT_PATH;
use crate::messages::requests::REQUESTS_PATH;
use crate::server::MESSAGE_BODY_LIMIT;
use crate::sessions_api::SESSIONS_PATH;

use PathMatch::{Exact, Prefix, PrefixSuffix, Segments, SegmentsThenAny};

#[cfg(test)]
mod tests;

pub(crate) fn path_rules() -> &'static PathRules {
    static RULES: LazyLock<PathRules> = LazyLock::new(|| PathRules::new(all()));
    &RULES
}

fn all() -> Vec<PathRule> {
    let mut rules = Vec::new();
    rules.extend(limits());
    rules.extend(uploads());
    rules.extend(refused());
    rules.extend(browser_only());
    rules.extend(policies());
    rules
}

fn limits() -> [PathRule; 4] {
    let limit = |path, forwarded| PathRule {
        limit: Some(Limit {
            bytes: MESSAGE_BODY_LIMIT,
            forwarded,
        }),
        ..PathRule::new(path)
    };
    [
        limit(Exact(MCP_PATH), false),
        limit(PrefixSuffix(SESSIONS_PATH, "/mail"), false),
        // The answer may be the whole list of sessions.
        limit(Prefix(REQUESTS_PATH), false),
        limit(Segments(&["api", "agents", "*", "prompt"]), true),
    ]
}

fn uploads() -> [PathRule; 6] {
    let upload = |path, upload| PathRule {
        upload,
        ..PathRule::new(Exact(path))
    };
    [
        upload(UPLOAD_PATH, Upload::LocalAndForwarded),
        upload(EDIT_PATH, Upload::LocalAndForwarded),
        upload(PICTURE_UPLOAD_PATH, Upload::LocalAndForwarded),
        // The token the text is for is this core's only.
        upload(TEXT_PATH, Upload::Local),
        // Sent straight to the machine over its data link, never forwarded.
        upload(PART_PATH, Upload::Local),
        upload(FILE_PATH, Upload::Local),
    ]
}

/// The paths of this core alone. This core relays the `events`; only it updates a remote, with
/// the remote token (`hub/update`, PRD-35); the browser's sign-in, lock, devices and pushes are
/// this core's; a file tab's link (`files/link`) is encrypted with this core's key, whatever
/// machine it names; an html preview's token is this core's, checked by this core when the preview
/// reads, and the text handed in for it is kept with it; the queue of `transfers` is only this
/// core's (PRD-39 I11); `launches` says which sessions are this core's; only a Hub says which
/// session a mail is from, never a page; `hub-requests` holds what an agent there asked this Hub,
/// and the answer.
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
        Exact("/api/files/link"),
        Prefix("/api/files/link/"),
        Exact("/api/files/view-token"),
        Prefix("/api/files/view-token/"),
        Exact("/api/files/view-text"),
        Prefix("/api/files/view-text/"),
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
    .map(|path| forwarded(path, Forward::Refused))
    .to_vec()
}

fn browser_only() -> Vec<PathRule> {
    [
        Exact("/api/files"),
        Prefix("/api/files/"),
        Exact("/api/plugins"),
        Prefix("/api/plugins/"),
        Exact("/api/agents/sign-ins"),
        Exact("/api/agents/prompts"),
        Segments(&["api", "agents", "*", "sign-in"]),
        Segments(&["api", "agents", "*", "prompt"]),
        Segments(&["api", "agents", "*", "sign-in", "code"]),
        Segments(&["api", "quotas", "*", "allow-extra"]),
    ]
    .map(|path| forwarded(path, Forward::BrowserOnly))
    .to_vec()
}

fn forwarded(path: PathMatch, forward: Forward) -> PathRule {
    PathRule {
        forward,
        ..PathRule::new(path)
    }
}

/// What this core puts on its own content of that kind (PRD-60), and so on another machine's.
fn policies() -> [PathRule; 3] {
    [
        PathRule {
            policy: Some(crate::pictures::api::policy),
            ..PathRule::new(Segments(&["api", "pictures", "*", "view"]))
        },
        PathRule {
            policy: Some(crate::files::content::policy),
            ..PathRule::new(Exact("/api/files/raw"))
        },
        PathRule {
            policy: Some(|_| PICTURE_POLICY),
            ..PathRule::new(Segments(&["api", "attachments", "*"]))
        },
    ]
}
