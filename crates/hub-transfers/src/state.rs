use std::path::PathBuf;
use std::sync::{Arc, Weak};

use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::{Db, PartEnv};
use hub_files::FilesState;
use hub_machines::machines::Machines;
use hub_machines::machines::datalink::DataLinks;

use crate::queue::{Publish, Transfers};
use crate::run::Runner;
use crate::run::sides::TransferSides;
use crate::wait::{MachineProbe, Waiter};
use crate::{Deps, Hooks, TransferId};

/// What the routes and the engine work with.
pub struct TransfersInner {
    pub(crate) home: Option<PathBuf>,
    pub(crate) db: Db,
    pub(crate) log: Log,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) files: FilesState,
    pub(crate) machines: Machines,
    pub(crate) datalinks: DataLinks,
    /// The queue, with the engine that runs the transfers and both ends of each.
    pub transfers: Transfers,
}

impl TransfersInner {
    /// The engine reaches this machine through the state it is part of, so it is made with it.
    pub fn new(env: &PartEnv, deps: Deps, hooks: &Hooks) -> Arc<TransfersInner> {
        Arc::new_cyclic(|weak: &Weak<TransfersInner>| {
            let probe = Arc::new(MachineProbe {
                datalinks: deps.datalinks.clone(),
                machines: deps.machines.clone(),
            });
            // Called while a transfer waits, so it only hands the change to the queue.
            let state = weak.clone();
            let on_change = Arc::new(move |t: &TransferId| {
                if let Some(state) = state.upgrade() {
                    state.transfers.changed(t);
                }
            });
            let state = weak.clone();
            let on_stuck = Arc::new(move |t: &TransferId| {
                if let Some(state) = state.upgrade() {
                    state.transfers.stuck(t);
                }
            });
            let waiter = Waiter::new(env.db.clone(), probe, on_change, on_stuck);
            let sides = Arc::new(TransferSides::new(weak.clone(), waiter));
            let runner = Runner::new(env.db.clone(), sides.clone(), env.clock.clone())
                .with_item_delay(hooks.transfer_item_delay());
            // Weak: the bus must not outlive the server for this.
            let bus = Arc::downgrade(&env.bus);
            let publish: Publish = Arc::new(move |kind: &str, data: serde_json::Value| {
                if let Some(bus) = bus.upgrade() {
                    bus.publish(kind, None, data);
                }
            });
            let transfers = Transfers::new(
                env.db.clone(),
                sides,
                runner,
                env.clock.clone(),
                env.log.clone(),
                publish,
            );
            TransfersInner {
                home: env.config.home.clone(),
                db: env.db.clone(),
                log: env.log.clone(),
                clock: env.clock.clone(),
                files: deps.files,
                machines: deps.machines,
                datalinks: deps.datalinks,
                transfers,
            }
        })
    }

    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }
}
