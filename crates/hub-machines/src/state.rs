use std::sync::{Arc, Mutex, PoisonError};

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::paths::PathRules;
use hub_base::{AuthState, BaseHooks, CoreConfig, Db};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use crate::Hooks;
use crate::machines::Machines;
use crate::machines::add::Jobs;
use crate::machines::datalink::DataLinks;
use crate::machines::probes::Probes;
use crate::machines::relay::Relay;
use crate::messages::{Messages, Received, SessionInbox};
use crate::push::notifier::{self, FromRemote};
use crate::push::{Notice, Push, SessionNotes};
use crate::relays::Relays;
use crate::self_update::SelfUpdate;
use crate::service_tools::{ServiceCalls, ServiceTools};
use crate::update_api::{self, Plan, Updates};

/// What the routes of this part work with; its clones share everything.
#[derive(Clone)]
pub struct MachinesState {
    pub(crate) config: CoreConfig,
    pub(crate) db: Db,
    pub(crate) log: Log,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) auth: AuthState,
    pub bus: Arc<Bus>,
    /// Turns true when the server stops; the event sockets then close (they outlive the HTTP
    /// connection they came from, so the graceful shutdown does not end them).
    pub(crate) closing: watch::Receiver<bool>,
    /// Set to true by `POST /api/hub/stop`; the core then stops as on Ctrl+C.
    pub(crate) stop_requested: Arc<watch::Sender<bool>>,
    /// The rules of every part's paths.
    pub(crate) rules: PathRules,
    pub(crate) hooks: Hooks,
    pub(crate) base_hooks: BaseHooks,
    /// The mails other Hubs handed in lately (PRD-57).
    pub(crate) received: Arc<Received>,
    /// The messages between sessions, and what other Hubs are asked for them.
    pub messages: Arc<Messages>,
    /// The tools of the services for the sessions of one Hub on another's machine (PRD-72).
    pub services: Arc<ServiceTools>,
    /// How many event sockets are open (or being opened); stopping waits for none.
    pub(crate) sockets: watch::Sender<usize>,
    /// How many of those are a browser's (signed in with a cookie, not the CLI's token); the
    /// quota service reads the agents' quotas while there is one.
    pub(crate) browsers: watch::Sender<usize>,
    /// The event sockets of other Hubs relaying this core (`relay=1` with the token,
    /// DESIGN-34 I2): how many, and whether this core pushes its own notices.
    pub(crate) relays: Relays,
    /// Web Push (PRD-25): the subscriptions, the VAPID key, sending.
    pub push: Arc<Push>,
    /// The notices of this Hub's sessions on the remote machines, and of those machines' plugins,
    /// until [`MachinesState::set_notes`] takes them.
    pub(crate) remote_notices: Arc<Mutex<Option<UnboundedReceiver<FromRemote>>>>,
    /// The remote machines (PRD-33) and their connections.
    pub machines: Arc<Machines>,
    /// The file transfers' way to the machines (PRD-39).
    pub datalinks: DataLinks,
    /// The events of the connected machines (PRD-33), for the event sockets.
    pub(crate) relay: Relay,
    /// The host key checks waiting for the user (PRD-33); empty at start.
    pub(crate) probes: Arc<Probes>,
    /// The jobs adding (or redeploying) a machine that are under way (PRD-33).
    pub(crate) add_jobs: Arc<Jobs>,
    /// This machine's own update (PRD-35).
    pub(crate) self_update: Arc<SelfUpdate>,
    /// The update batch the browser asked for (PRD-35).
    pub(crate) updates: Arc<Updates>,
    /// The batch the core before this one left.
    pub(crate) plan: Option<Plan>,
}

impl MachinesState {
    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }

    /// Gives the messages the sessions of this machine; only the first call counts. Until then an
    /// agent is told that the core is shutting down.
    pub fn set_inbox(&self, inbox: Arc<dyn SessionInbox>) {
        self.messages.set_inbox(inbox);
    }

    /// Gives this Hub's sessions on the other machines its services, and tells those machines of
    /// their changes. Call it once, before [`MachinesState::connect`].
    pub fn set_service_calls(&self, calls: Arc<dyn ServiceCalls>) {
        let (services, machines) = (self.services.clone(), (*self.machines).clone());
        let changed = calls.changed();
        services.set_calls(calls);
        tokio::spawn(services.tell_changes(machines, changed, self.closing.clone()));
    }

    /// Starts pushing the `notices` of the sessions `notes` knows, which it holds weakly, those of
    /// this Hub's sessions on the machines, and what `plugins` (DESIGN-67 I3) and the machines have
    /// to tell of their plugins; only the first call counts.
    pub fn set_notes(
        &self,
        notes: &Arc<dyn SessionNotes>,
        notices: UnboundedReceiver<Notice>,
        plugins: UnboundedReceiver<Value>,
    ) {
        let mut remote = self
            .remote_notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(remote) = remote.take() else {
            return;
        };
        let inputs = notifier::Inputs {
            remote,
            plugins,
            machines: (*self.machines).clone(),
            bus: Arc::downgrade(&self.bus),
        };
        notifier::spawn(notes, self.push.clone(), notices, inputs);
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

    /// The events of the connected machines, for tests.
    pub fn relay(&self) -> Relay {
        self.relay.clone()
    }

    /// Ends the relays and the machines' forwards (the core is stopping).
    pub async fn shutdown_links(&self) {
        self.relay.shutdown();
        self.machines.shutdown().await;
    }
}
