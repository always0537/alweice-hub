//! Whose a running session is (PRD-57): this Hub's own, or another Hub's that started it or took
//! it over through the API. The other Hub is known only by the launch it was given then: whoever
//! shows it may talk to the session. It is kept in memory only, as long as the session runs.
//!
//! This divides the work between Hubs. It is no security boundary: a program that can read this
//! machine's token file can take any session over.

use hub_base::caller::Owner;

use super::live::Entry;
use super::{SessionError, Sessions};

pub use hub_base::caller::{Caller, LAUNCH_HEADER, Launch};

impl Sessions {
    /// `owner` in the view of session `id` now; `None` when it does not run.
    pub(super) fn owner_label(&self, id: &str) -> Option<String> {
        match self.live().entries.get(id)? {
            Entry::Running(handle) => Some(handle.owner.label()),
            Entry::Starting { owner, .. } => Some(owner.label()),
        }
    }

    /// `owner` in the view of session `id`, once any start of it is over, when another Hub owns it.
    pub async fn owner_elsewhere(&self, id: &str) -> Option<String> {
        match self.settle(id).await?.owner {
            Owner::Here => None,
            Owner::Elsewhere { launch, .. } => Some(launch.label()),
        }
    }

    /// Whether session `id` runs (or starts) and is `caller`'s. Unlike [`Sessions::may_talk`], one
    /// that does not run is nobody's.
    pub fn is_owner(&self, id: &str, caller: &Caller) -> bool {
        match self.live().entries.get(id) {
            Some(Entry::Running(handle)) => handle.owner.is(caller),
            Some(Entry::Starting { owner, .. }) => owner.is(caller),
            None => false,
        }
    }

    /// Whether `caller` may talk to session `id`, once any start of it is over. One that does not
    /// run is not refused here: whatever is asked of it says so itself.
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
