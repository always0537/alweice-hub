use hub_live::caller::Owner;

use super::live::{Entry, Live};
use super::{SessionError, Sessions};

pub use hub_live::caller::{Caller, LAUNCH_HEADER, Launch};

impl Live {
    fn owner(&self, id: &str) -> Option<&Owner> {
        if let Some(returning) = self.returning.get(id) {
            return Some(&returning.owner);
        }
        Some(match self.entries.get(id)? {
            Entry::Running(handle) => &handle.owner,
            Entry::Starting { owner, .. } => owner,
        })
    }
}

impl Sessions {
    pub(super) fn owner_label(&self, id: &str) -> Option<String> {
        self.live().owner(id).map(Owner::label)
    }

    pub async fn owner_elsewhere(&self, id: &str) -> Option<String> {
        match self.settle(id).await?.owner {
            Owner::Here => None,
            Owner::Elsewhere { launch, .. } => Some(launch.label()),
        }
    }

    pub fn is_owner(&self, id: &str, caller: &Caller) -> bool {
        self.live().owner(id).is_some_and(|owner| owner.is(caller))
    }

    pub async fn may_talk(&self, id: &str, caller: &Caller) -> Result<(), SessionError> {
        let returning_for = {
            let live = self.live();
            let returning = live.returning.get(id);
            returning.map(|returning| returning.owner.is(caller))
        };
        match returning_for {
            Some(true) => return Ok(()),
            Some(false) => return Err(SessionError::StartedElsewhere),
            None => {}
        }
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

#[cfg(test)]
mod tests;
