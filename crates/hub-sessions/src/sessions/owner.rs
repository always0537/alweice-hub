use hub_base::caller::Owner;

use super::live::Entry;
use super::{SessionError, Sessions};

pub use hub_base::caller::{Caller, LAUNCH_HEADER, Launch};

impl Sessions {
    pub(super) fn owner_label(&self, id: &str) -> Option<String> {
        match self.live().entries.get(id)? {
            Entry::Running(handle) => Some(handle.owner.label()),
            Entry::Starting { owner, .. } => Some(owner.label()),
        }
    }

    pub async fn owner_elsewhere(&self, id: &str) -> Option<String> {
        match self.settle(id).await?.owner {
            Owner::Here => None,
            Owner::Elsewhere { launch, .. } => Some(launch.label()),
        }
    }

    pub fn is_owner(&self, id: &str, caller: &Caller) -> bool {
        match self.live().entries.get(id) {
            Some(Entry::Running(handle)) => handle.owner.is(caller),
            Some(Entry::Starting { owner, .. }) => owner.is(caller),
            None => false,
        }
    }

    pub(crate) async fn may_talk(&self, id: &str, caller: &Caller) -> Result<(), SessionError> {
        match self.settle(id).await {
            Some(handle) if !handle.owner.is(caller) => Err(if handle.ending {
                SessionError::SessionEnded
            } else {
                SessionError::StartedElsewhere
            }),
            _ => Ok(()),
        }
    }
}
