use std::sync::LazyLock;

use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule, PathRules};
use hub_base::view_pass::VIEW_PASS_PATH;

#[cfg(test)]
mod tests;

pub(crate) fn path_rules() -> &'static PathRules {
    static RULES: LazyLock<PathRules> = LazyLock::new(|| PathRules::new(all()));
    &RULES
}

fn all() -> Vec<PathRule> {
    let mut rules = hub_files::rules();
    rules.extend(hub_folders::rules());
    rules.extend(hub_agents::rules());
    rules.extend(hub_plugins::rules());
    rules.extend(hub_services::rules());
    rules.extend(hub_pulls::rules());
    rules.extend(hub_sessions::rules());
    rules.extend(hub_machines::rules());
    rules.extend(hub_teams::rules());
    rules.extend(hub_schedules::rules());
    rules.extend(hub_terminals::rules());
    rules.extend(hub_transfers::rules());
    rules.extend(refused());
    rules
}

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
        Prefix("/api/unlock"),
        Exact(VIEW_PASS_PATH),
    ]
    .map(|path| PathRule {
        forward: Forward::Refused,
        ..PathRule::new(path)
    })
    .to_vec()
}
