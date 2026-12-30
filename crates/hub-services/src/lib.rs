//! The outside services the Hub signs in to for its agents (PRD-72): signing in and out, keeping
//! the sign-ins, reading what tools each service has, and calling one when the user's settings let
//! an agent. The Hub is the MCP client; the agents never see a sign-in. [`assemble`] makes the part.

mod api;
mod app;
mod client;
mod errors;
mod events;
mod hooks;
mod http;
mod lists;
mod mcp;
mod names;
mod oauth;
mod renewal;
mod secret;
mod service;
mod services;
mod settings;
mod sign_in;
mod status;
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};

pub use app::ServiceApp;
pub use errors::{Reason, ServiceError};
pub use hooks::Hooks;
pub use lists::ServiceTools;
pub use mcp::McpResult;
pub use service::{Lookup, Service};
pub use services::Services;
pub use settings::{NotSet, Setting};
pub use status::{ServiceState, ServiceStatus};

/// See `migrations/README.md`.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 31,
        sql: include_str!("../migrations/0031_services.sql"),
    },
    Migration {
        number: 33,
        sql: include_str!("../migrations/0033_service_switches.sql"),
    },
    Migration {
        number: 35,
        sql: include_str!("../migrations/0035_service_apps.sql"),
    },
];

/// The rules of this part's paths: each Hub has its own services.
pub fn rules() -> Vec<PathRule> {
    [Exact("/api/services"), Prefix("/api/services/")]
        .map(|path| PathRule {
            forward: Forward::Refused,
            ..PathRule::new(path)
        })
        .to_vec()
}

/// What this part needs of others: nothing.
pub struct Deps {}

/// What the routes keep.
#[derive(Clone)]
pub struct ServicesState {
    pub services: Services,
}

/// Makes the part and starts its background work.
pub async fn assemble(
    env: &PartEnv,
    _deps: Deps,
    hooks: Hooks,
) -> Result<Part<ServicesState>, String> {
    let state = ServicesState {
        services: Services::start(env, &hooks).await?,
    };
    let services = state.services.clone();
    tokio::spawn(services.clone().renew_daily());
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(move || Box::pin(async move { services.stop().await })),
    })
}

#[cfg(test)]
mod tests;
