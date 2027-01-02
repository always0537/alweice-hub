use hub_base::paths::PathMatch::{Exact, Prefix, PrefixSuffix, SegmentsThenAny};
use hub_base::paths::{Forward, Limit, MESSAGE_BODY_LIMIT, PathRule};

use crate::messages::requests::REQUESTS_PATH;
use crate::service_tools::{CHANGES_PATH, LISTS_PATH};

const LIST_BODY_LIMIT: usize = 16 * 1024 * 1024;

pub fn rules() -> Vec<PathRule> {
    let mut rules = limits().to_vec();
    rules.extend(refused());
    rules
}

fn limits() -> [PathRule; 3] {
    let limit = |path, bytes| PathRule {
        limit: Some(Limit {
            bytes,
            forwarded: false,
        }),
        ..PathRule::new(path)
    };
    [
        limit(PrefixSuffix("/api/sessions", "/mail"), MESSAGE_BODY_LIMIT),
        limit(Prefix(REQUESTS_PATH), MESSAGE_BODY_LIMIT),
        limit(Prefix(LISTS_PATH), LIST_BODY_LIMIT),
    ]
}

fn refused() -> impl Iterator<Item = PathRule> {
    [
        Exact("/api/events"),
        Prefix("/api/events/"),
        Exact("/api/hub/stop"),
        Prefix("/api/hub/stop/"),
        Exact("/api/hub/update"),
        Prefix("/api/hub/update/"),
        Prefix("/api/update/"),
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
        SegmentsThenAny(&["api", "machines", "*", "script"]),
    ]
    .into_iter()
    .map(|path| PathRule {
        forward: Forward::Refused,
        ..PathRule::new(path)
    })
}
