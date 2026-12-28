//! The other machines and what talks to them: adding and connecting machines over SSH and passing
//! requests on to them ([`machines`]), the event sockets and the relays ([`events`], [`relays`]),
//! the sessions started there ([`launches`]), the messages between sessions ([`messages`]), Web
//! Push ([`push`]), the updates of this Hub and the others ([`self_update`], [`update_api`]), what
//! this Hub says of itself ([`hub`]) and the browsers signed in to it ([`devices`]).

pub mod devices;
pub mod events;
mod hooks;
pub mod hub;
pub mod launches;
pub mod machines;
pub mod messages;
pub mod push;
pub mod relays;
pub mod self_update;
mod state;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod update_api;

use std::sync::Arc;

use axum::Router;
use hub_base::paths::PathRules;
use hub_base::store::Migration;
use tokio::sync::watch;

use self_update::Updater;

pub use hooks::Hooks;
pub use machines::paths::rules;
pub use state::MachinesState;

/// See `migrations/README.md`.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 11,
        sql: include_str!("../migrations/0011_push.sql"),
    },
    Migration {
        number: 14,
        sql: include_str!("../migrations/0014_machines.sql"),
    },
    Migration {
        number: 24,
        sql: include_str!("../migrations/0024_machine_trusted_build.sql"),
    },
    Migration {
        number: 25,
        sql: include_str!("../migrations/0025_started.sql"),
    },
];

/// What this part needs of others. What it needs of the sessions it gets once those are made.
pub struct Deps {
    /// The rules of every part's paths: which of them are passed on to another machine, and how.
    pub rules: PathRules,
    /// How the core updates its own install.
    pub updater: Arc<dyn Updater>,
    /// How many browsers have an event socket open, here or at a Hub relaying this one.
    pub browsers: watch::Sender<usize>,
}

/// The routes of this part.
pub fn routes() -> Router<MachinesState> {
    Router::new()
        .merge(hub::routes())
        .merge(messages::mail::routes())
        .merge(events::routes())
        .merge(devices::routes())
        .merge(push::api::routes())
        .merge(machines::api::routes())
        .merge(machines::forward::routes())
        .merge(launches::routes())
        .merge(messages::requests::routes())
        .merge(update_api::routes())
}
