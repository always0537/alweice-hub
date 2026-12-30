pub use hub_base::testing::*;

use hub_agents::{AgentsState, Deps, Hooks};
use hub_base::paths::PathRules;

pub mod quota {
    use std::fs;
    use std::path::Path;

    use serde_json::json;

    pub fn write_email(file: &Path, email: &str) {
        fs::write(
            file,
            json!({ "oauthAccount": { "emailAddress": email } }).to_string(),
        )
        .unwrap();
    }
}

pub type TestCore = PartCore<AgentsState, Hooks>;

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
