use std::sync::Arc;

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::paths::PathRules;
use hub_base::{AuthState, BaseHooks, CoreConfig, Db};
use tokio::sync::watch;

use crate::Hooks;
use crate::machines::Machines;
use crate::machines::add::Jobs;
use crate::machines::datalink::DataLinks;
use crate::machines::probes::Probes;
use crate::machines::relay::Relay;
use crate::messages::{Messages, Received};
use crate::push::Push;
use crate::relays::Relays;
use crate::self_update::SelfUpdate;
use crate::update_api::{self, Plan, Updates};

/// What the routes of this part work with; its clones share everything.
#[derive(Clone)]
pub struct MachinesState {
    pub config: CoreConfig,
    pub db: Db,
    pub log: Log,
    pub clock: Arc<dyn Clock>,
    pub auth: AuthState,
    pub bus: Arc<Bus>,
    /// Turns true when the server stops; the event sockets then close (they outlive the HTTP
    /// connection they came from, so the graceful shutdown does not end them).
    pub closing: watch::Receiver<bool>,
    /// Set to true by `POST /api/hub/stop`; the core then stops as on Ctrl+C.
    pub stop_requested: Arc<watch::Sender<bool>>,
    /// The rules of every part's paths.
    pub rules: PathRules,
    pub hooks: Hooks,
    pub base_hooks: BaseHooks,
    /// The mails other Hubs handed in lately (PRD-57).
    pub received: Arc<Received>,
    /// The messages between sessions, and what other Hubs are asked for them.
    pub messages: Arc<Messages>,
    /// How many event sockets are open (or being opened); stopping waits for none.
    pub sockets: watch::Sender<usize>,
    /// How many of those are a browser's (signed in with a cookie, not the CLI's token); the
    /// quota service reads the agents' quotas while there is one.
    pub browsers: watch::Sender<usize>,
    /// The event sockets of other Hubs relaying this core (`relay=1` with the token,
    /// DESIGN-34 I2): how many, and whether this core pushes its own notices.
    pub relays: Relays,
    /// Web Push (PRD-25): the subscriptions, the VAPID key, sending.
    pub push: Arc<Push>,
    /// The remote machines (PRD-33) and their connections.
    pub machines: Arc<Machines>,
    /// The file transfers' way to the machines (PRD-39).
    pub datalinks: DataLinks,
    /// The events of the connected machines (PRD-33), for the event sockets.
    pub relay: Relay,
    /// The host key checks waiting for the user (PRD-33); empty at start.
    pub probes: Arc<Probes>,
    /// The jobs adding (or redeploying) a machine that are under way (PRD-33).
    pub add_jobs: Arc<Jobs>,
    /// This machine's own update (PRD-35).
    pub self_update: Arc<SelfUpdate>,
    /// The update batch the browser asked for (PRD-35).
    pub updates: Arc<Updates>,
    /// The batch the core before this one left.
    pub plan: Option<Plan>,
}

impl MachinesState {
    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }

    /// Connects every machine once. For after the routes are up; no machine waits for another.
    pub fn connect(&self) {
        self.machines.connect_all();
    }

    /// Follows this machine's update, carries on the batch the core before this one left, and
    /// takes over the result of its update. For after [`MachinesState::connect`].
    pub fn follow(&self) {
        // Before the takeover, which may find a result to say.
        update_api::follow_local(self.clone());
        if let Some(plan) = &self.plan {
            update_api::carry_on(self.clone(), plan.clone());
        }
        // In the background: only `GET /api/hub/update` waits for it.
        let self_update = self.self_update.clone();
        tokio::spawn(async move { self_update.take_over().await });
    }

    /// How many event sockets another Hub relays this core through now.
    #[cfg(feature = "test-hooks")]
    pub fn relays(&self) -> usize {
        *self.relays.count().borrow()
    }

    /// How many browsers count for the quota service now.
    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        *self.browsers.borrow()
    }

    /// Ends the relays and the machines' forwards (the core is stopping).
    pub async fn shutdown_links(&self) {
        self.relay.shutdown();
        self.machines.shutdown().await;
    }
}
