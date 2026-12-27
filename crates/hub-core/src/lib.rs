//! The core: HTTP server, request checks, sign-in, the database, the web files and the
//! connections to remote machines.

pub mod agent_mcp;
pub mod agents;
mod attachments;
pub mod auth;
mod body;
pub mod clock;
pub mod config;
mod devices;
pub mod dirs;
pub mod error;
pub mod events;
mod files;
mod folders;
pub mod guard;
pub mod hub;
mod ids;
mod launches;
mod lock;
pub mod log;
pub mod machines;
mod messages;
mod passkey;
mod pictures;
pub mod plugins;
mod prompts;
mod push;
#[cfg(feature = "test-hooks")]
pub use push::testing as push_testing;
mod quotas;
mod relays;
pub mod self_update;
pub mod server;
pub mod sessions;
pub mod sessions_api;
mod sign_ins;
pub mod startup;
pub mod store;
mod transfers;
mod update_api;
mod web;
mod webauthn;

/// The API version `GET /api/auth/state` reports. Goes up by one when the API changes in a way
/// older web apps cannot follow.
pub const API_VERSION: u32 = 2;
