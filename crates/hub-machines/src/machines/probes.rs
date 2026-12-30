use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use hub_base::clock::Clock;
use hub_ssh::{Probe, Resolved, Target};

use super::MachineId;

#[cfg(test)]
mod tests;

pub(crate) const PROBE_TTL_SECS: i64 = 600;

#[derive(Debug, Clone)]
pub(crate) struct Probed {
    pub probe: Probe,
    #[allow(dead_code)]
    pub target: Target,
    pub resolved: Option<Resolved>,
    pub machine: Option<MachineId>,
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

    pub(crate) fn put(&self, mut probed: Probed) -> String {
        let now = self.clock.now();
        probed.created_at = now;
        let id = ulid::Ulid::new().to_string();
        let mut entries = self.entries();
        entries.retain(|_, p| !self.expired(p, now));
        entries.insert(id.clone(), probed);
        id
    }

    pub(crate) fn take(&self, id: &str) -> Option<Probed> {
        let now = self.clock.now();
        let probed = self.entries().remove(id)?;
        (!self.expired(&probed, now)).then_some(probed)
    }

    pub(crate) fn put_back(&self, id: String, probed: Probed) {
        self.entries().insert(id, probed);
    }
}
