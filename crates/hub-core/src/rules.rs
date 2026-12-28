//! The rules of this core's paths ([`PathRules`]): what the request checks, the body limit and
//! the forwarding to other machines look up.

use std::sync::LazyLock;

use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule, PathRules};

use crate::machines;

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
    rules.extend(machines::paths::rules());
    rules.extend(refused());
    rules
}

/// The paths of this core alone that no part above has: the browser's sign-in and lock are this
/// core's, and so is the queue of `transfers` (PRD-39 I11).
fn refused() -> Vec<PathRule> {
    [
        Exact("/api/auth"),
        Prefix("/api/auth/"),
        Exact("/api/activity"),
        Prefix("/api/activity/"),
        Exact("/api/lock"),
        Prefix("/api/lock/"),
        Exact("/api/passkey"),
        Prefix("/api/passkey/"),
        Exact("/api/transfers"),
        Prefix("/api/transfers/"),
        Prefix("/api/unlock"),
    ]
    .map(|path| PathRule {
        forward: Forward::Refused,
        ..PathRule::new(path)
    })
    .to_vec()
}
