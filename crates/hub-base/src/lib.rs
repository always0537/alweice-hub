//! What every part of the core uses and that seldom changes. It knows no part of the core: what a
//! part has to say (its paths' rules, its tools) it hands in.

pub mod auth;
pub mod body;
pub mod bus;
pub mod caller;
pub mod clock;
pub mod config;
mod db;
pub mod error;
pub mod guard;
pub mod hooks;
pub mod ids;
pub mod lock;
pub mod log;
pub mod once;
mod part;
pub mod paths;
pub mod sign_in_watch;
pub mod still_working;
pub mod store;
#[cfg(feature = "testing")]
pub mod testing;
pub mod tool;
pub mod web;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

pub use auth::AuthState;
pub use config::CoreConfig;
pub use db::Db;
pub use hooks::BaseHooks;
pub use part::{Part, PartEnv};

/// The API version `GET /api/auth/state` reports. Goes up by one when the API changes in a way
/// older web apps cannot follow.
pub const API_VERSION: u32 = 2;

/// 32 random bytes, base64url without padding.
pub fn random_secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}
