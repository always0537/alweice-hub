//! The core: HTTP server, request checks, sign-in, the database, the web files and the
//! connections to remote machines.

mod adapters;
pub mod auth;
#[cfg(test)]
mod forward;
pub mod guard;
mod lock;
mod passkey;
#[cfg(test)]
mod quotas;
mod rules;
pub mod server;
pub mod startup;
pub mod store;
mod web;
mod webauthn;

pub use hub_agents as agents;
pub(crate) use hub_base::body;
pub use hub_base::{API_VERSION, clock, config, error, log};
pub(crate) use hub_files as files;
pub use hub_files::dirs;
#[cfg(feature = "test-hooks")]
pub use hub_machines::push::testing as push_testing;
pub use hub_machines::{events, hub, machines, self_update};
pub(crate) use hub_machines::{messages, push};
pub use hub_plugins as plugins;
pub(crate) use hub_sessions::sign_ins;
pub use hub_sessions::{agent_mcp, sessions, sessions_api};
pub(crate) use hub_transfers as transfers;
