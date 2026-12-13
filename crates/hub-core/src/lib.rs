//! The core: HTTP server, request checks, sign-in, the database and the web files.

pub mod agent_mcp;
pub mod agents;
pub mod auth;
mod body;
pub mod clock;
pub mod config;
mod devices;
pub mod dirs;
pub mod error;
pub mod events;
mod folders;
pub mod guard;
pub mod hub;
mod ids;
mod lock;
pub mod log;
mod passkey;
mod pictures;
mod quotas;
pub mod server;
pub mod sessions;
pub mod sessions_api;
pub mod startup;
pub mod store;
mod web;
#[allow(dead_code, reason = "used by the passkey routes, added next")]
mod webauthn;

/// The API version `GET /api/auth/state` reports. Goes up by one when the API changes in a way
/// older web apps cannot follow.
pub const API_VERSION: u32 = 1;
