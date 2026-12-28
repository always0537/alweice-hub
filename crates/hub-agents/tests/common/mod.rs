//! A core with the agents part only, served in-process on a free port, and the helpers of
//! `hub_base::testing`. Every kind of agent is there; the other parts are not, so adding an agent
//! fills in no plugin and removing one leaves it in the list.

pub use hub_base::testing::*;

use hub_agents::{AgentsState, Deps, Hooks};
use hub_base::paths::PathRules;

/// Named as in `tests/common` of hub-core, so a test moved from there keeps its `use` lines.
pub mod quota {
    use std::fs;
    use std::path::Path;

    use serde_json::json;

    /// Writes a Claude Code state file (`.claude.json`) signed in as `email`.
    pub fn write_email(file: &Path, email: &str) {
        fs::write(
            file,
            json!({ "oauthAccount": { "emailAddress": email } }).to_string(),
        )
        .unwrap();
    }
}

pub type TestCore = PartCore<AgentsState, Hooks>;

/// No password is set.
pub fn start() -> TestCore {
    PartCore::start(
        PathRules::new(hub_agents::rules()),
        hub_agents::testing::migrations(),
        (),
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move {
                let deps = Deps {
                    kinds: hub_agent::Kinds::new(hub_agent::adapters::ALL),
                    ..Deps::for_test(&env)
                };
                hub_agents::assemble(&env, deps, hooks).await
            })
        },
    )
}
