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

/// Goes up by one when the web apps already open in browsers cannot follow a change of the API.
pub const API_VERSION: u32 = 2;

pub fn random_secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}
