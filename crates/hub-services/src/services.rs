use std::sync::Arc;

use crate::service::Service;

/// The services and the sign-ins to them. Its clones share one state.
#[derive(Clone)]
pub struct Services(Arc<Inner>);

struct Inner {
    slots: Vec<Arc<Slot>>,
}

/// One service and what the Hub knows of it.
pub(crate) struct Slot {
    pub(crate) service: Service,
}

impl Services {
    pub(crate) fn new(services: Vec<Service>) -> Services {
        let slot = |service| Arc::new(Slot { service });
        Services(Arc::new(Inner {
            slots: services.into_iter().map(slot).collect(),
        }))
    }

    pub(crate) fn slot(&self, id: &str) -> Option<Arc<Slot>> {
        self.0.slots.iter().find(|s| s.service.id == id).cloned()
    }
}
