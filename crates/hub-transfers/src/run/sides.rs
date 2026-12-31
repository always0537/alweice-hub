use std::sync::{Arc, Weak};

use async_trait::async_trait;
use hub_machines::machines::MachineId;
use hub_machines::machines::datalink::LOCAL;
use tokio_util::sync::CancellationToken;

use super::local::LocalSide;
use super::remote::RemoteSide;
use super::side::{BrokeOff, Side, SideError, Sides};
use crate::TransferId;
use crate::state::TransfersInner;
use crate::wait::{AFTER_BREAKS, Cancelled, Waiter};

pub(crate) struct TransferSides {
    state: Weak<TransfersInner>,
    waiter: Waiter,
}

impl TransferSides {
    pub(crate) fn new(state: Weak<TransfersInner>, waiter: Waiter) -> TransferSides {
        TransferSides { state, waiter }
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
        let client = state.datalinks.client(m).await?;
        Ok(Arc::new(RemoteSide::new(client)))
    }

    async fn first_try_over(&self, m: &MachineId) {
        let machines = self.state.upgrade().map(|s| s.machines.clone());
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
            if broke.is_some() {
                tokio::select! {
                    _ = cancel.cancelled() => return Err(Cancelled),
                    _ = tokio::time::sleep(AFTER_BREAKS) => {}
                }
            }
            return Ok(self.local());
        }
        let client = match broke {
            None => self.waiter.until_usable(t, m, cancel).await?,
            Some(b) => {
                self.waiter
                    .until_usable_after_breaks(t, m, cancel, b.since)
                    .await?
            }
        };
        Ok(Arc::new(RemoteSide::new(client)))
    }
}
