//! The host key checks (probes) waiting for the user to accept the key they found, by id.
//! Checking a machine's new host key keeps one here; adding a machine (PRD33-S9) keeps its probe
//! here too between its steps. A probe older than [`PROBE_TTL_SECS`] is as good as gone.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use hub_ssh::{Probe, Resolved, Target};

use super::MachineId;
use crate::clock::Clock;

#[cfg(test)]
mod tests;

/// How long a probe may wait for the user: 10 minutes.
pub(crate) const PROBE_TTL_SECS: i64 = 600;

/// One probe as kept.
#[derive(Debug, Clone)]
pub(crate) struct Probed {
    pub probe: Probe,
    // Read by adding a machine (PRD33-S9), which comes later.
    #[allow(dead_code)]
    pub target: Target,
    /// Where the user's ssh config sends the target, when it was asked (adding a machine).
    #[allow(dead_code)]
    pub resolved: Option<Resolved>,
    /// The machine whose host key was checked again; `None` while adding one.
    pub machine: Option<MachineId>,
    /// Set by [`Probes::put`].
    created_at: i64,
}

impl Probed {
    pub(crate) fn new(
        probe: Probe,
        target: Target,
        resolved: Option<Resolved>,
        machine: Option<MachineId>,
    ) -> Probed {
        Probed {
            probe,
            target,
            resolved,
            machine,
            created_at: 0,
        }
    }
}

pub(crate) struct Probes {
    clock: Arc<dyn Clock>,
    entries: Mutex<HashMap<String, Probed>>,
}

impl Probes {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Probes {
        Probes {
            clock,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, Probed>> {
        self.entries.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn expired(&self, probed: &Probed, now: i64) -> bool {
        now - probed.created_at > PROBE_TTL_SECS
    }

    /// Keeps `probed`, made now; its new id (a ULID).
    pub(crate) fn put(&self, mut probed: Probed) -> String {
        let now = self.clock.now();
        probed.created_at = now;
        let id = ulid::Ulid::new().to_string();
        let mut entries = self.entries();
        // The expired ones are dropped here, so nobody has to sweep.
        entries.retain(|_, p| !self.expired(p, now));
        entries.insert(id.clone(), probed);
        id
    }

    /// Takes the probe `id` out; `None` when there is none or it has expired.
    pub(crate) fn take(&self, id: &str) -> Option<Probed> {
        let now = self.clock.now();
        let probed = self.entries().remove(id)?;
        (!self.expired(&probed, now)).then_some(probed)
    }

    /// Puts a probe taken out back under `id`, as old as it was.
    pub(crate) fn put_back(&self, id: String, probed: Probed) {
        self.entries().insert(id, probed);
    }
}
