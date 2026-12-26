//! Whose a running session is (PRD-57): this Hub's own, or another Hub's that started it or took
//! it over through the API. The other Hub is known only by the launch it was given then: whoever
//! shows it may talk to the session. It is kept in memory only, as long as the session runs.
//!
//! This divides the work between Hubs. It is no security boundary: a program that can read this
//! machine's token file can take any session over.

use std::fmt;

use super::live::Entry;
use super::{SessionError, Sessions};
use crate::agent_mcp::new_key;
use crate::auth::{same_secret, sha256_hex};

/// A launch on its way: `<session id>:<launch>` in the answer that gives it, `<launch>` alone in
/// the requests that show it.
pub(crate) const LAUNCH_HEADER: &str = "x-alweice-launch";

/// What `owner` says of a session of this Hub's own.
pub(super) const OWN: &str = "self";

/// The secret one start or take-over gives the Hub that asked for it.
#[derive(Clone)]
pub(crate) struct Launch(String);

impl Launch {
    pub(crate) fn from_header(value: &str) -> Launch {
        Launch(value.to_string())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// What others may see of it: its SHA-256.
    pub(crate) fn label(&self) -> String {
        sha256_hex(&self.0)
    }
}

/// By hand: a launch must never reach a log.
impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// Who asks something of a session.
#[derive(Debug, Clone)]
pub(crate) enum Caller {
    /// This Hub's own web app.
    Here,
    /// Whoever holds the token (another Hub, or a program), with the launch it shows.
    Elsewhere(Option<Launch>),
}

impl Caller {
    /// The owner this caller makes of a session it starts or takes over.
    pub(super) fn new_owner(&self) -> Owner {
        match self {
            Caller::Here => Owner::Here,
            Caller::Elsewhere(_) => Owner::Elsewhere(Launch(new_key())),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum Owner {
    Here,
    Elsewhere(Launch),
}

impl Owner {
    pub(super) fn is(&self, caller: &Caller) -> bool {
        match (self, caller) {
            (Owner::Here, Caller::Here) => true,
            (Owner::Elsewhere(launch), Caller::Elsewhere(Some(shown))) => {
                same_secret(launch.as_str(), shown.as_str())
            }
            _ => false,
        }
    }

    /// `owner` in the session's view.
    pub(super) fn label(&self) -> String {
        match self {
            Owner::Here => OWN.to_string(),
            Owner::Elsewhere(launch) => launch.label(),
        }
    }

    /// The launch to give to the caller that became this owner.
    pub(super) fn launch(&self) -> Option<Launch> {
        match self {
            Owner::Here => None,
            Owner::Elsewhere(launch) => Some(launch.clone()),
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
    pub(crate) async fn owner_elsewhere(&self, id: &str) -> Option<String> {
        match self.settle(id).await?.owner {
            Owner::Here => None,
            Owner::Elsewhere(launch) => Some(launch.label()),
        }
    }

    /// Whether session `id` runs (or starts) and is `caller`'s. Unlike [`Sessions::may_talk`], one
    /// that does not run is nobody's.
    pub(crate) fn is_owner(&self, id: &str, caller: &Caller) -> bool {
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
