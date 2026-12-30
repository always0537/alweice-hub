use std::ops::Deref;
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

#[derive(Clone)]
pub struct TransfersState(Arc<TransfersInner>);

pub struct TransfersInner {
    pub(crate) home: Option<PathBuf>,
    pub(crate) db: Db,
    pub(crate) log: Log,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) files: FilesState,
    pub(crate) machines: Machines,
    pub(crate) datalinks: DataLinks,
    pub(crate) transfers: Transfers,
}

impl Deref for TransfersState {
    type Target = TransfersInner;

    fn deref(&self) -> &TransfersInner {
        &self.0
    }
}

impl TransfersState {
    pub(crate) fn new(env: &PartEnv, deps: Deps, hooks: &Hooks) -> TransfersState {
        TransfersState(Arc::new_cyclic(|weak: &Weak<TransfersInner>| {
            let probe = Arc::new(MachineProbe {
                datalinks: deps.datalinks.clone(),
                machines: deps.machines.clone(),
            });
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
        }))
    }

    pub async fn start_up(&self) {
        self.transfers.start_up().await;
        self.transfers.start_cleanup();
    }

    #[cfg(feature = "test-hooks")]
    pub fn machines(&self) -> Machines {
        self.machines.clone()
    }

    #[cfg(feature = "test-hooks")]
    pub fn downgrade(&self) -> Weak<TransfersInner> {
        Arc::downgrade(&self.0)
    }

    #[cfg(feature = "test-hooks")]
    pub fn upgrade(weak: &Weak<TransfersInner>) -> Option<TransfersState> {
        weak.upgrade().map(TransfersState)
    }

    #[cfg(feature = "test-hooks")]
    pub async fn run_transfer(
        &self,
        op: &str,
        from: &str,
        paths: Vec<String>,
        to: &str,
        dest: &str,
        no_trash: Option<&str>,
    ) -> String {
        crate::testing::run(self, op, from, paths, to, dest, no_trash).await
    }

    #[cfg(feature = "test-hooks")]
    pub async fn transfer_write(
        &self,
        m: &str,
        id: &str,
        dest: &str,
        offset: u64,
        len: u64,
        body: Vec<u8>,
    ) -> String {
        crate::testing::write(self, m, id, dest, offset, len, body).await
    }

    #[cfg(feature = "test-hooks")]
    pub fn replace_waiter_for_test(&self, waiter: Waiter) {
        self.transfers.replace_waiter_for_test(waiter);
    }

    #[cfg(feature = "test-hooks")]
    pub async fn notify_stuck_for_test(&self, id: &str) {
        self.transfers.notify_stuck(&id.to_string()).await;
    }

    /// Logged: `context` and `err` must not hold secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }
}
