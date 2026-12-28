//! The core: HTTP server, request checks, sign-in, the database, the web files and the
//! connections to remote machines.

mod adapters;
pub mod auth;
mod devices;
pub mod events;
pub mod guard;
pub mod hub;
mod launches;
mod lock;
pub mod machines;
mod mail_api;
mod messages;
mod passkey;
mod push;
#[cfg(feature = "test-hooks")]
pub use push::testing as push_testing;
mod quotas;
mod relays;
mod rules;
pub mod self_update;
pub mod server;
pub mod startup;
pub mod store;
mod transfers;
mod update_api;
mod web;
mod webauthn;

pub use hub_agents as agents;
pub(crate) use hub_base::body;
pub use hub_base::{API_VERSION, clock, config, error, log};
pub(crate) use hub_files as files;
pub use hub_files::dirs;
pub(crate) use hub_folders as folders;
pub use hub_plugins as plugins;
pub use hub_sessions::{agent_mcp, sessions, sessions_api};
pub(crate) use hub_sessions::{attachments, pictures, sign_ins};
