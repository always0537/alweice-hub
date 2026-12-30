//! Whose a running session is (PRD-57): this Hub's own, or another Hub's that started it or took
//! it over through the API. The other Hub is known only by the launch it was given then: whoever
//! shows it may talk to the session. It is kept in memory only, as long as the session runs.
//!
//! This divides the work between Hubs. It is no security boundary: a program that can read this
//! machine's token file can take any session over.

use super::live::Entry;
use super::{SessionError, Sessions};
use crate::agent_mcp::new_key;
use hub_base::auth::same_secret;

pub use hub_base::caller::{Caller, LAUNCH_HEADER, Launch};

/// What `owner` says of a session of this Hub's own.
pub(super) const OWN: &str = "self";

#[derive(Debug, Clone)]
pub(super) enum Owner {
    Here,
    Elsewhere {
        launch: Launch,
        /// The number of the list of tools it gave as it started the session.
        tools: Option<String>,
    },
}

/// The owner `caller` makes of a session it starts or takes over.
pub(super) fn new_owner(caller: &Caller) -> Owner {
    match caller {
        Caller::Here => Owner::Here,
        Caller::Elsewhere { tools, .. } => Owner::Elsewhere {
            launch: Launch::from_header(&new_key()),
            tools: tools.clone(),
        },
    }
}

impl Owner {
    pub(super) fn is(&self, caller: &Caller) -> bool {
        match (self, caller) {
            (Owner::Here, Caller::Here) => true,
            (
                Owner::Elsewhere { launch, .. },
                Caller::Elsewhere {
                    launch: Some(shown),
                    ..
                },
            ) => same_secret(launch.as_str(), shown.as_str()),
            _ => false,
        }
    }

    /// `owner` in the session's view.
    pub(super) fn label(&self) -> String {
        match self {
            Owner::Here => OWN.to_string(),
            Owner::Elsewhere { launch, .. } => launch.label(),
        }
    }

    /// The launch to give to the caller that became this owner.
    pub(super) fn launch(&self) -> Option<Launch> {
        match self {
            Owner::Here => None,
            Owner::Elsewhere { launch, .. } => Some(launch.clone()),
        }
    }

    /// The number of the list of tools the session gets, when another Hub gave one.
    pub(super) fn tools(&self) -> Option<&str> {
        match self {
            Owner::Here => None,
            Owner::Elsewhere { tools, .. } => tools.as_deref(),
        }
    }
}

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
