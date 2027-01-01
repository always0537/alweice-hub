use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::paths::PathRules;
use hub_base::stop::StopRequest;
use hub_base::{AuthState, BaseHooks, CoreConfig, Db};
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::Hooks;
use crate::machines::add::Jobs;
use crate::machines::datalink::DataLinks;
use crate::machines::probes::Probes;
use crate::machines::relay::Relay;
use crate::machines::{Machines, ScriptVariables};
use crate::messages::{Asker, Messages, OwnerTools, Received, SessionInbox, Sight};
use crate::push::notifier::{self, FromRemote};
use crate::push::{Notice, NoticeGate, Push, SessionNotes, SessionNotice};
use crate::relays::Relays;
use crate::self_update::{SelfUpdate, SessionsForUpdate};
use crate::service_tools::{ServiceCalls, ServiceTools};
use crate::update_api::{self, Plan, Updates};

#[derive(Clone)]
pub struct MachinesState {
    pub hub_id: String,
    pub(crate) config: CoreConfig,
    pub(crate) db: Db,
    pub(crate) log: Log,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) auth: AuthState,
    pub bus: Arc<Bus>,
    /// The event sockets outlive the HTTP connection they came from, so the graceful shutdown
    /// does not end them.
    pub(crate) closing: watch::Receiver<bool>,
    pub(crate) stop_requested: Arc<watch::Sender<Option<StopRequest>>>,
    pub(crate) rules: PathRules,
    pub(crate) hooks: Hooks,
    pub(crate) base_hooks: BaseHooks,
    pub(crate) received: Arc<Received>,
    pub messages: Arc<Messages>,
    pub services: Arc<ServiceTools>,
    pub(crate) sockets: watch::Sender<usize>,
    pub(crate) browsers: watch::Sender<usize>,
    pub(crate) relays: Relays,
    pub push: Arc<Push>,
    pub(crate) remote_notices: Arc<Mutex<Option<UnboundedReceiver<FromRemote>>>>,
    pub(crate) on_behalf: Arc<OnceLock<UnboundedSender<SessionNotice>>>,
    pub(crate) notice_gate: Arc<OnceLock<Arc<dyn NoticeGate>>>,
    pub machines: Arc<Machines>,
    pub(crate) script_variables: Arc<OnceLock<Arc<dyn ScriptVariables>>>,
    pub datalinks: DataLinks,
    pub(crate) relay: Relay,
    pub(crate) probes: Arc<Probes>,
    pub(crate) add_jobs: Arc<Jobs>,
    pub(crate) self_update: Arc<SelfUpdate>,
    pub(crate) updates: Arc<Updates>,
    pub(crate) plan: Option<Plan>,
}

impl MachinesState {
    /// Logged: `context` and `err` must not hold secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }

    pub fn set_inbox(&self, inbox: Arc<dyn SessionInbox>) {
        self.messages.set_inbox(inbox);
    }

    pub fn set_sight(&self, sight: Arc<dyn Sight>) {
        self.messages.set_sight(sight);
    }

    pub fn set_owner_tools(&self, tools: Arc<dyn OwnerTools>) {
        self.messages.set_owner_tools(tools);
    }

    pub fn set_sessions_for_update(&self, sessions: Arc<dyn SessionsForUpdate>) {
        self.self_update.set_sessions(sessions);
    }

    pub fn is_updating(&self) -> bool {
        self.self_update.is_followed()
    }

    pub fn hub_stops(&self) {
        self.self_update.hub_stops();
    }

    pub fn asker(&self) -> Asker {
        Asker::new((*self.machines).clone(), self.services.clone())
    }

    pub fn set_service_calls(&self, calls: Arc<dyn ServiceCalls>) {
        let (services, machines) = (self.services.clone(), (*self.machines).clone());
        let changed = calls.changed();
        services.set_calls(calls);
        tokio::spawn(services.tell_changes(machines, changed, self.closing.clone()));
    }

    pub fn set_notice_gate(&self, gate: Arc<dyn NoticeGate>) {
        let _ = self.notice_gate.set(gate);
    }

    pub fn notify_on_behalf(&self, notice: SessionNotice) {
        if let Some(sender) = self.on_behalf.get() {
            let _ = sender.send(notice);
        }
    }

    pub fn set_notes(
        &self,
        notes: &Arc<dyn SessionNotes>,
        notices: UnboundedReceiver<Notice>,
        plugins: UnboundedReceiver<Value>,
        schedules: UnboundedReceiver<Value>,
    ) {
        let mut remote = self
            .remote_notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(remote) = remote.take() else {
            return;
        };
        let (sender, on_behalf) = unbounded_channel();
        let _ = self.on_behalf.set(sender);
        let inputs = notifier::Inputs {
            remote,
            plugins,
            schedules,
            on_behalf,
            gate: self.notice_gate.get().cloned(),
            machines: (*self.machines).clone(),
            bus: Arc::downgrade(&self.bus),
        };
        notifier::spawn(notes, self.push.clone(), notices, inputs);
    }

    pub fn set_script_variables(&self, variables: Arc<dyn ScriptVariables>) {
        let _ = self.script_variables.set(variables);
    }

    pub fn connect(&self) {
        self.machines.connect_all();
        let every = self.hooks.reconnect_every();
        self.machines.keep_reconnecting(every, self.closing.clone());
    }

    pub fn follow(&self) {
        update_api::follow_local(self.clone());
        if let Some(plan) = &self.plan {
            update_api::carry_on(self.clone(), plan.clone());
        }
        let self_update = self.self_update.clone();
        tokio::spawn(async move { self_update.take_over().await });
    }

    #[cfg(feature = "test-hooks")]
    pub fn relays(&self) -> usize {
        *self.relays.count().borrow()
    }

    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        *self.browsers.borrow()
    }

    pub fn relay(&self) -> Relay {
        self.relay.clone()
    }

    pub async fn shutdown_links(&self) {
        self.relay.shutdown();
        self.machines.shutdown().await;
    }
}

#[cfg(test)]
pub(crate) mod tests;
