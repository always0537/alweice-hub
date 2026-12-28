//! The engine's way to both ends of a transfer: this machine through its own functions, any
//! other through its data link, and the wait for one that cannot be used.

use std::sync::{Arc, RwLock, Weak};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::local::LocalSide;
use super::remote::RemoteSide;
use super::side::{BrokeOff, Side, SideError, Sides};
use crate::machines::MachineId;
use crate::machines::datalink::LOCAL;
use crate::server::AppState;
use crate::transfers::TransferId;
use crate::transfers::wait::{AFTER_BREAKS, Cancelled, Waiter};

pub(crate) struct TransferSides {
    /// Weak: the engine lives in the state; once it cannot be had the core is stopping.
    state: Weak<AppState>,
    waiter: RwLock<Arc<Waiter>>,
}

impl TransferSides {
    pub(crate) fn new(state: Weak<AppState>, waiter: Waiter) -> TransferSides {
        TransferSides {
            state,
            waiter: RwLock::new(Arc::new(waiter)),
        }
    }

    /// The waits from now on go through `waiter` (a test's, with fake machines).
    #[cfg(feature = "test-hooks")]
    pub(crate) fn replace_waiter_for_test(&self, waiter: Waiter) {
        *self.waiter.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(waiter);
    }

    fn local(&self) -> Arc<dyn Side> {
        Arc::new(LocalSide::new(self.state.clone()))
    }
}

#[async_trait]
impl Sides for TransferSides {
    async fn side(&self, m: &MachineId) -> Result<Arc<dyn Side>, SideError> {
        if m == LOCAL {
            return Ok(self.local());
        }
        let state = self.state.upgrade().ok_or_else(SideError::offline)?;
        let client = state.machines_part.datalinks.client(m).await?;
        Ok(Arc::new(RemoteSide::new(client)))
    }

    async fn first_try_over(&self, m: &MachineId) {
        // The state is not held meanwhile, so the core can stop.
        let machines = self
            .state
            .upgrade()
            .map(|s| s.machines_part.machines.clone());
        if let Some(machines) = machines {
            machines.first_try_over(m).await;
        }
    }

    async fn wait(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
        broke: Option<BrokeOff>,
    ) -> Result<Arc<dyn Side>, Cancelled> {
        if m == LOCAL {
            // This machine is never waited for; a file of its own that keeps breaking off
            // waits as one of another's would (detail 19).
            if broke.is_some() {
                tokio::select! {
                    _ = cancel.cancelled() => return Err(Cancelled),
                    _ = tokio::time::sleep(AFTER_BREAKS) => {}
                }
            }
            return Ok(self.local());
        }
        let waiter = self
            .waiter
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let client = match broke {
            None => waiter.until_usable(t, m, cancel).await?,
            Some(b) => {
                waiter
                    .until_usable_after_breaks(t, m, cancel, b.since)
                    .await?
            }
        };
        Ok(Arc::new(RemoteSide::new(client)))
    }

    #[cfg(feature = "test-hooks")]
    fn replace_waiter_for_test(&self, waiter: Waiter) {
        TransferSides::replace_waiter_for_test(self, waiter);
    }
}
